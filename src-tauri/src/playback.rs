use crate::error::{AppError, AppResult};
use crate::paths::which;
use crate::player::{selected_video, Player};
use crate::video_library::{self, Item, Roots};
use crate::video_stream::{Media, VideoStream};
use crate::worker::{self, Cancel, Outcome};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::http::{Request, Response, StatusCode};
use tauri::{
    ipc::Channel, AppHandle, Manager, Runtime, State, UriSchemeContext, UriSchemeResponder,
};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

#[path = "playback_mpv.rs"]
pub mod native;

const PREVIEW_FILE: &str = "preview.mp4";

struct Preview {
    id: String,
    stream: VideoStream,
    opening: Option<VideoStream>,
    directory: Option<Arc<tempfile::TempDir>>,
    archive: bool,
    track: usize,
}

struct Conversion {
    id: String,
    cancel: Cancel,
}

impl Drop for Conversion {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

// Keep the current source and any successful preview alive while switching tracks.
// A failed/cancelled conversion must not invalidate the last playable URL.
struct Session {
    native: Option<native::Native>,
    source: Option<VideoStream>,
    mkv: Option<Arc<tokio::sync::Mutex<tokio::fs::File>>>,
    pending: Option<Conversion>,
    preview: Option<Preview>,
    item: Option<Item>,
    captions_safe: bool,
    scan: Cancel,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.scan.cancel();
    }
}

// The visible player and queued conversions can own different sessions.
// Session URLs are opaque and change on every open, even for the same file.
#[derive(Default)]
pub struct Playback(Mutex<HashMap<String, Session>>);

impl Playback {
    pub(crate) fn pending_folder(&self, url: &str, path: &Path) -> Option<PathBuf> {
        let current = self.0.lock().unwrap();
        let item = current.get(url)?.item.as_ref()?;
        (item.requires_remux() && item.path == path).then(|| item.folder.clone())
    }

    fn resolve(&self, route: &str) -> Option<Arc<Media>> {
        self.0.lock().unwrap().values().find_map(|session| {
            session
                .source
                .as_ref()
                .and_then(|stream| stream.resolve(route))
                .or_else(|| session.preview.as_ref()?.stream.resolve(route))
        })
    }

    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    fn release(&self, id: &str) -> bool {
        let mut current = self.0.lock().unwrap();
        if let Some(session) = current.remove(id) {
            drop(current);
            drop(session);
            return true;
        }
        for session in current.values_mut() {
            if session.pending.as_ref().is_some_and(|job| job.id == id) {
                session.pending.take();
                return true;
            }
            if session
                .preview
                .as_ref()
                .is_some_and(|preview| preview.id == id)
            {
                if session.item.as_ref().is_some_and(Item::requires_remux) {
                    session.scan.cancel();
                    session.scan = Cancel::default();
                }
                let preview = session.preview.take();
                drop(current);
                drop(preview);
                return true;
            }
        }
        false
    }
}

#[tauri::command]
pub async fn open_video_source(
    app: AppHandle,
    playback: State<'_, Playback>,
    player: State<'_, Player>,
    path: PathBuf,
    library_id: Option<String>,
    resume_conversion: Option<bool>,
    on_import: Channel<Value>,
    import_id: Option<String>,
) -> AppResult<Value> {
    let paths = player.paths.clone();
    let mkv = library_id.is_none()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mkv"));
    if mkv {
        crate::maintenance::record(&paths.data, "mkv-open");
    }
    let background = app.clone();
    let guard = ImportGuard::start(import_id);
    let (item, duplicate, info) = tokio::task::spawn_blocking(move || {
        let roots = Roots::load(&paths)?;
        let legacy = if library_id.is_none() {
            selected_video(&background, &path)?;
            background.state::<Player>().transcript_cache(&path, Some(0)).ok()
        } else {
            None
        };
        let mut last = None;
        let mut report = |phase: &str, done: u64, total: u64| -> AppResult<()> {
            if guard.cancelled() {
                return Err(AppError::busy("已停止导入"));
            }
            let now = std::time::Instant::now();
            if done == total || last.is_none_or(|t| now.duration_since(t).as_millis() >= 200) {
                last = Some(now);
                let _ = on_import.send(json!({"phase":phase,"done":done,"total":total}));
            }
            Ok(())
        };
        let item = match library_id {
            Some(id) => roots.open(&id)?,
            None => {
                if resume_conversion != Some(true) {
                    if let Some(existing) =
                        roots.duplicate(&path, &mut |a, b| report("核对重复视频", a, b))?
                    {
                        let info = existing.info();
                        return Ok::<_, AppError>((existing, true, info));
                    }
                }
                roots.stage_reporting(&paths, &path, resume_conversion == Some(true), &mut |a, b| {
                    report("复制视频", a, b)
                })?
            }
        };
        if item.path != path || item.requires_remux() {
            if let Some(data) = legacy.and_then(|cache| cache.load().ok().flatten()) {
                let lang = data["requestedLanguage"].as_str().unwrap_or("auto");
                crate::transcript_cache::Cache::library(&item.folder, &item.path, 0)?
                    .snapshot(&data, lang)?;
            }
        }
        let info = item.info();
        Ok::<_, AppError>((item, false, info))
    })
    .await
    .map_err(|_| AppError::internal("视频入库中断，原片已保留"))??;
    app.asset_protocol_scope()
        .allow_file(&item.path)
        .map_err(|_| AppError::internal("无法授权读取视频库文件"))?;
    // Keep the opened file identity across publication. Neither a raw media
    // URL nor a loopback listener is needed for a Matroska session.
    let (url, source, file) = if item.requires_remux() {
        (format!("pending:{}", uuid::Uuid::new_v4()), None, None)
    } else if item
        .path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mkv"))
    {
        let handle = tokio::fs::File::open(&item.path).await?;
        let file = Arc::new(tokio::sync::Mutex::new(handle));
        (format!("mkv:{}", uuid::Uuid::new_v4()), None, Some(file))
    } else {
        let stream = VideoStream::open(item.path.clone()).await;
        (stream.url.clone(), Some(stream), None)
    };
    if mkv {
        crate::maintenance::record(&player.paths.data, "mkv-staged");
    }
    let result = json!({"url": url, "item": info, "duplicate":duplicate});
    playback.0.lock().unwrap().insert(
        url,
        Session {
            native: None,
            source,
            mkv: file,
            pending: None,
            preview: None,
            item: Some(item),
            captions_safe: false,
            scan: Cancel::default(),
        },
    );
    Ok(result)
}

// Search approved, playable public entries only. Never index paths or copy a
// transcript into a second persistent store that might survive a vault move.
#[tauri::command]
pub async fn search_video_text(player: State<'_, Player>, query: String) -> AppResult<Vec<Value>> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() || needle.len() > 512 {
        return Ok(vec![]);
    }
    static SEARCH: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _permit = SEARCH.acquire().await.map_err(|_| AppError::busy("搜索已停止"))?;
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || {
        let roots = Roots::load(&paths)?;
        let mut matches = Vec::new();
        for entry in roots.entries()? {
            let Some(id) = entry["id"].as_str() else { continue };
            let Ok(item) = roots.open(id) else { continue };
            let Ok(files) = std::fs::read_dir(&item.folder) else { continue };
            let mut found = 0;
            for file in files.flatten() {
                let name = file.file_name();
                let Some(name) = name.to_str().filter(|n| n.ends_with(".jsonl") && video_library::owned_sidecar(n)) else { continue };
                let Some((kind, suffix)) = name.split_once('-') else { continue };
                let Ok(track) = suffix.split('.').next().unwrap_or("").parse::<u32>() else { continue };
                let Ok(cache) = crate::transcript_cache::Cache::library(&item.folder, &item.path, track as usize) else { continue };
                let cache = if kind == "captions" { cache.caption(Some(track)) }
                    else if name.ends_with(".imported.jsonl") { cache.caption(None) } else { cache };
                let Ok(Some(data)) = cache.load() else { continue };
                for row in data["segments"].as_array().into_iter().flatten() {
                    let Some(time) = row["start"].as_f64().filter(|s| *s >= 0.) else { continue };
                    if let Some(line) = ["text", "zh", "en"].iter().filter_map(|k| row[*k].as_str())
                        .find(|line| line.to_lowercase().contains(&needle)) {
                        matches.push(json!({"id":id,"time":time,"line":line.chars().take(180).collect::<String>()}));
                        found += 1;
                        if matches.len() >= 100 { return Ok(matches); }
                        if found >= 8 { break; }
                    }
                }
                if found >= 8 { break; }
            }
        }
        Ok(matches)
    }).await.map_err(|_| AppError::internal("搜索字幕失败"))?
}

#[tauri::command]
pub async fn list_videos(player: State<'_, Player>, force: Option<bool>) -> AppResult<Vec<Value>> {
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || Roots::load(&paths)?.catalog(force.unwrap_or(false)))
        .await
        .map_err(|_| AppError::internal("读取视频库失败"))?
}

#[tauri::command]
pub fn reveal_video(app: AppHandle, player: State<'_, Player>, id: String) -> AppResult<()> {
    let item = Roots::load(&player.paths)?.open(&id)?;
    app.opener()
        .reveal_item_in_dir(&item.path)
        .map_err(|_| AppError::unavailable("无法打开文件所在位置"))
}

#[tauri::command]
pub async fn video_destination(player: State<'_, Player>) -> AppResult<Value> {
    let roots = Roots::load(&player.paths)?;
    let path = roots.destination();
    Ok(json!({"path":path,"custom":path != player.paths.videos()}))
}

#[tauri::command]
pub async fn select_video_destination(
    app: AppHandle,
    player: State<'_, Player>,
    reset: bool,
) -> AppResult<()> {
    let picked = if reset {
        None
    } else {
        let Some(folder) = app
            .dialog()
            .file()
            .set_title("选择视频库的上级目录")
            .blocking_pick_folder()
        else {
            return Ok(());
        };
        Some(
            folder
                .into_path()
                .map_err(|_| AppError::invalid("请选择本地目录"))?,
        )
    };
    if let Some(base) = &picked {
        let base = base.canonicalize()?;
        if crate::vault::location::current(&player.paths)
            .ok()
            .and_then(|root| root.canonicalize().ok())
            .is_some_and(|root| base.starts_with(root))
        {
            return Err(AppError::invalid("普通视频不能存入隐私库目录"));
        }
    }
    Roots::select(&player.paths, picked)
}

static IMPORTS: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
struct ImportGuard(Option<String>);
impl ImportGuard {
    fn start(id: Option<String>) -> Self {
        if let Some(key) = &id {
            IMPORTS.lock().unwrap().push((key.clone(), false));
        }
        Self(id)
    }
    fn cancelled(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|id| IMPORTS.lock().unwrap().iter().any(|(k, v)| k == id && *v))
    }
}
impl Drop for ImportGuard {
    fn drop(&mut self) {
        if let Some(id) = &self.0 {
            IMPORTS.lock().unwrap().retain(|(k, _)| k != id);
        }
    }
}
#[tauri::command]
pub fn cancel_import(id: String) -> bool {
    for (key, stop) in IMPORTS.lock().unwrap().iter_mut() {
        if key == &id {
            *stop = true;
            return true;
        }
    }
    false
}

#[tauri::command]
pub async fn select_video_folder(app: AppHandle, player: State<'_, Player>) -> AppResult<Vec<PathBuf>> {
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || {
        let Some(picked) = app
            .dialog()
            .file()
            .set_title("选择视频文件夹（包括子目录）")
            .blocking_pick_folder()
        else {
            return Ok(vec![]);
        };
        let base = picked
            .into_path()
            .map_err(|_| AppError::invalid("请选择本地目录"))?
            .canonicalize()?;
        let roots = Roots::load(&paths)?;
        let mut skip: Vec<_> = roots
            .directories()
            .iter()
            .filter_map(|p| p.canonicalize().ok())
            .collect();
        if let Ok(v) = crate::vault::location::current(&paths) {
            if let Ok(p) = v.canonicalize() {
                skip.push(p)
            }
        }
        let mut files = vec![];
        let mut dirs = vec![base.clone()];
        let mut seen = std::collections::HashSet::new();
        while let Some(dir) = dirs.pop() {
            let dir = dir.canonicalize()?;
            if !dir.starts_with(&base) || !seen.insert(dir.clone()) {
                continue;
            }
            if skip.iter().any(|p| dir.starts_with(p)) {
                continue;
            }
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let ty = entry.file_type()?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                if name.starts_with('.') || ty.is_symlink() {
                    continue;
                }
                if ty.is_dir() {
                    dirs.push(entry.path())
                } else if ty.is_file() && video_library::valid_name(name) {
                    app.asset_protocol_scope()
                        .allow_file(entry.path())
                        .map_err(|_| AppError::invalid("无法授权视频文件"))?;
                    files.push(entry.path())
                }
            }
        }
        files.sort();
        Ok(files)
    })
    .await
    .map_err(|_| AppError::internal("扫描目录中断"))?
}

#[tauri::command]
pub async fn manage_video(
    app: AppHandle,
    id: String,
    signature: String,
    change: Value,
) -> AppResult<()> {
    tokio::task::spawn_blocking(move || {
        let player = app.state::<Player>();
        let playback = app.state::<Playback>();
        let roots = Roots::load(&player.paths)?;
        let path = roots.record_path(&id)?;
        if change["action"] == "repair" {
            selected_video(&app, Path::new(change["path"].as_str().unwrap_or("")))?;
        }
        if playback.0.lock().unwrap().values().any(|session| {
            session
                .item
                .as_ref()
                .is_none_or(|item| item.folder.file_name() == Some(std::ffi::OsStr::new(&id)))
        }) || player.in_use(&path)
        {
            return Err(AppError::busy("视频正在使用，请先关闭视频并取消对应任务"));
        }
        roots.change(&id, &signature, &change)
    })
    .await
    .map_err(|_| AppError::internal("未能更新视频库"))?
}

// A worker may request only bounded ranges of an already-open session.
// It cannot supply a filesystem path or access the vault via the public server.
#[tauri::command]
pub async fn read_mkv(
    window: tauri::WebviewWindow,
    playback: State<'_, Playback>,
    vault: State<'_, crate::private_player::PrivatePlayer>,
    session: String,
    private: bool,
    start: u64,
    length: u64,
) -> AppResult<tauri::ipc::Response> {
    if window.label() != "main" || !(1..=1_048_576).contains(&length) {
        return Err(AppError::invalid("无效的视频分段"));
    }
    let end = start.checked_add(length - 1).ok_or_else(|| AppError::invalid("视频位置越界"))?;
    let bytes = if private {
        let vault = vault.inner().clone();
        let response = tokio::task::spawn_blocking(move || vault.mkv_range(&session, format!("bytes={start}-{end}")))
            .await.map_err(|_| AppError::internal("读取分段中断"))??;
        if response.status() != StatusCode::PARTIAL_CONTENT || response.body().len() as u64 != length {
            return Err(AppError::invalid("无法读取视频分段"));
        }
        response.into_body()
    } else {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let handle = playback.0.lock().unwrap().get(&session)
            .and_then(|s| s.mkv.clone())
            .ok_or_else(|| AppError::busy("视频已关闭"))?;
        let mut file = handle.lock().await;
        file.seek(std::io::SeekFrom::Start(start)).await?;
        let mut data = vec![0; length as usize];
        file.read_exact(&mut data).await?;
        data
    };
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub async fn commit_video(
    app: AppHandle,
    player: State<'_, Player>,
    playback: State<'_, Playback>,
    source_url: String,
    stream_url: String,
    duration: f64,
    direct_track: Option<usize>,
) -> AppResult<Value> {
    // Keep the preview alive during publication, but never serialize disk
    // writes (especially on external drives) with playback requests or cancellation.
    let (mut item, output, track, preserve) = {
        let mut current = playback.0.lock().unwrap();
        let session = current
            .get_mut(&source_url)
            .filter(|s| s.pending.is_none())
            .ok_or_else(|| AppError::busy("视频已切换"))?;
        let (output, track) = match &session.preview {
            Some(preview) if preview.stream.url == stream_url => (
                preview.directory.clone().filter(|_| preview.archive),
                preview.track,
            ),
            None if source_url == stream_url => {
                let track = direct_track.filter(|_| session.mkv.is_some() || session.native.is_some()).unwrap_or(0);
                (None, track)
            },
            _ => return Err(AppError::busy("视频版本已切换")),
        };
        let item = session.item.as_ref().ok_or_else(|| AppError::busy("正在保存视频"))?;
        if output.is_some() && player.in_use(&item.path) {
            return Err(AppError::busy("当前视频正在生成字幕，请结束该任务后再替换视频"));
        }
        (session.item.take().unwrap(), output, track, !session.captions_safe)
    };
    let (item, result) = tokio::task::spawn_blocking(move || {
        let path = output.as_ref().map(|d| d.path().join(PREVIEW_FILE));
        let result = if path.is_some() && preserve {
            item.commit_preserving_subtitles(path.as_deref(), track, duration)
        } else {
            item.commit(path.as_deref(), track, duration)
        };
        (item, result)
    })
    .await
    .map_err(|_| AppError::internal("视频入库中断"))?;
    let path = item.path.clone();
    if let Some(session) = playback.0.lock().unwrap().get_mut(&source_url) {
        if result.is_ok() && !item.path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mkv")) {
            session.mkv = None;
        }
        session.item = Some(item);
        if let Some(preview) = &mut session.preview {
            if preview.opening.take().is_some() {
                if let Some(dir) = &preview.directory {
                    let _ = std::fs::remove_file(dir.path().join("opening.mp4"));
                }
            }
        }
    }
    let info = result?;
    app.asset_protocol_scope()
        .allow_file(&path)
        .map_err(|_| AppError::internal("无法授权读取新视频"))?;
    Ok(info)
}

#[tauri::command]
pub fn save_video_position(player: State<'_, Player>, path: PathBuf, time: f64) -> AppResult<()> {
    let folder = Roots::load(&player.paths)?
        .folder(&path)
        .ok_or_else(|| AppError::invalid("视频未入库"))?;
    video_library::position(folder.parent().unwrap(), &path, time)
}

pub fn serve_preview<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let media = context
        .app_handle()
        .state::<Playback>()
        .resolve(request.uri().path());
    tauri::async_runtime::spawn(async move {
        responder.respond(match media {
            Some(media) => media.native_response(request).await,
            None => Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Vec::new())
                .unwrap(),
        });
    });
}

fn bundled_ffmpeg(engine: &Path) -> AppResult<PathBuf> {
    let name = engine.file_name().unwrap_or_default().to_string_lossy();
    let ffmpeg = if crate::maintenance::ENGINE_HASH.is_some() && name == crate::paths::exe("learning-engine") {
        std::env::current_exe()?.with_file_name(crate::paths::exe("ffmpeg"))
    } else {
        engine.with_file_name(name.replacen("learning-engine", "ffmpeg", 1))
    };
    Ok(ffmpeg)
}

#[tauri::command]
pub async fn video_frame(
    player: State<'_, Player>,
    playback: State<'_, Playback>,
    source_url: String,
    at: f64,
) -> AppResult<tauri::ipc::Response> {
    static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _slot = SLOT.try_acquire().map_err(|_| AppError::busy("正在截图"))?;
    if !at.is_finite() || at < 0. {
        return Err(AppError::invalid("截图时间无效"));
    }
    let path = playback
        .0
        .lock()
        .unwrap()
        .get(&source_url)
        .and_then(|s| s.item.as_ref())
        .map(|i| i.path.clone())
        .ok_or_else(|| AppError::invalid("只能截取当前普通视频"))?;
    let mut program = bundled_ffmpeg(&player.engine.program)?;
    if cfg!(debug_assertions) && !program.is_file() {
        program =
            which("ffmpeg", &["/opt/homebrew/bin".into(), "/usr/local/bin".into()]).unwrap_or(program)
    }
    let bytes = crate::video_poster::screenshot(&program, &path, at)
        .await
        .ok_or_else(|| AppError::unavailable("未能解码此帧，请稍微调整进度再试"))?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub async fn save_video_frame(app: AppHandle, request: tauri::ipc::Request<'_>) -> AppResult<bool> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(AppError::invalid("无效截图"));
    };
    if bytes.len() > 64 * 1024 * 1024 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(AppError::invalid("无效或过大的截图"));
    }
    let Some(file) = app
        .dialog()
        .file()
        .add_filter("PNG", &["png"])
        .set_file_name("DaoWave.png")
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = file
        .into_path()
        .map_err(|_| AppError::invalid("请选择本地路径"))?;
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        return Err(AppError::invalid("请使用 .png 后缀"));
    }
    crate::store::write_atomic(&path, bytes)?;
    Ok(true)
}

#[tauri::command]
pub async fn video_poster(player: State<'_, Player>, id: String) -> AppResult<Option<String>> {
    library_poster(&player, id).await
}

pub(crate) async fn library_poster(player: &Player, id: String) -> AppResult<Option<String>> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    // Keep concurrent WebViews from saturating the decoder or external disk.
    static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _permit = SLOT.acquire().await.map_err(|_| AppError::busy("封面读取已停止"))?;
    let paths = player.paths.clone();
    let engine = player.engine.program.clone();
    let (item, program) = tokio::task::spawn_blocking(move || -> AppResult<_> {
        let item = Roots::load(&paths)?.open(&id)?;
        let mut program = bundled_ffmpeg(&engine)?;
        if cfg!(debug_assertions) && !program.is_file() {
            program = which("ffmpeg", &["/opt/homebrew/bin".into(), "/usr/local/bin".into()])
                .unwrap_or(program);
        }
        Ok((item, program))
    }).await.map_err(|_| AppError::internal("无法读取封面"))??;
    Ok(crate::video_poster::extract(&program, &item.path, item.duration()).await
        .map(|jpeg| format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg))))
}

fn playback_command(engine: &Path) -> AppResult<(PathBuf, Vec<String>)> {
    let ffmpeg = bundled_ffmpeg(engine)?;
    if engine.is_file() && ffmpeg.is_file() {
        return Ok((
            engine.to_owned(),
            vec![
                "--portable".into(),
                "--ffmpeg".into(),
                ffmpeg.display().to_string(),
            ],
        ));
    }
    if cfg!(debug_assertions) {
        let tool = |name: &str| {
            which(name, &["/opt/homebrew/bin".into(), "/usr/local/bin".into()]).ok_or_else(|| {
                AppError::unavailable(format!("开发版缺少 {name}，请使用完整桌面版"))
            })
        };
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../worker/pipeline.py");
        return Ok((
            tool(if cfg!(windows) { "python" } else { "python3" })?,
            vec![
                script.display().to_string(),
                "--ffmpeg".into(),
                tool("ffmpeg")?.display().to_string(),
                "--ffprobe".into(),
                tool("ffprobe")?.display().to_string(),
            ],
        ));
    }
    Err(AppError::unavailable(
        "请在「设置 → 组件与诊断」安装兼容播放引擎，或安装完整版",
    ))
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VideoAudioTrack {
    pub index: usize,
    pub label: String,
    #[serde(default)]
    pub start_seconds: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoDetails {
    tracks: Vec<VideoAudioTrack>,
    chapters: Vec<Chapter>,
    codec: String,
    frame_rate: String,
    bit_rate: String,
    #[serde(default)]
    pixel_format: String,
    #[serde(default)]
    dynamic_range: String,
}

#[derive(Deserialize, Serialize)]
struct Chapter {
    title: String,
    start: f64,
    end: f64,
}

const CAPTIONS_LIMIT: u64 = 32 * 1024 * 1024;

// Keep the text tracks alongside the video. A compatibility MP4 may contain
// none of the original container's subtitles. Never trust a path from JS here.
#[tauri::command]
pub async fn embedded_subtitles(
    player: State<'_, Player>,
    playback: State<'_, Playback>,
    source_url: String,
) -> AppResult<Value> {
    let (path, file, signature, cancel) = {
        let current = playback.0.lock().unwrap();
        let session = current
            .get(&source_url)
            .ok_or_else(|| AppError::busy("视频已关闭"))?;
        let item = session
            .item
            .as_ref()
            .ok_or_else(|| AppError::busy("视频已关闭"))?;
        (
            item.path.clone(),
            item.folder.join("embedded.json"),
            item.caption_signature()?,
            session.scan.clone(),
        )
    };
    let empty = file.with_file_name("embedded-empty.json");
    let cached = match crate::store::read_json_file(&file, CAPTIONS_LIMIT)? {
        Some(data) => Some(data),
        None => crate::store::read_json_file(&empty, 1024)?,
    };
    let data = if let Some(data) =
        cached.filter(|v| v["signature"] == signature && v["tracks"].is_array())
    {
        data
    } else {
        let (program, mut args) = playback_command(&player.engine.program)?;
        // Use the same process group / Job Object as transcoding. A discarded
        // session must stop both the probe and its ffmpeg child.
        let directory = tempfile::tempdir()?;
        args.extend([
            "--embedded-captions".into(),
            "--directory".into(),
            directory.path().display().to_string(),
            "--input".into(),
            path.display().to_string(),
        ]);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(300),
            worker::run(&program, &args, &cancel, |_| {}),
        )
        .await
        .map_err(|_| AppError::unavailable("提取内封字幕超时"))??;
        if matches!(result, Outcome::Cancelled) {
            return Err(AppError::busy("视频已关闭"));
        }
        let mut data =
            crate::store::read_json_file(&directory.path().join("tracks.json"), CAPTIONS_LIMIT)?
                .ok_or_else(|| AppError::invalid("没有找到内封字幕清单，请更新本地引擎"))?;
        if !data["tracks"].is_array() || !data["skipped"].is_u64() {
            return Err(AppError::invalid("无法读取内封字幕清单"));
        }
        data["signature"] = json!(signature);
        let bytes = serde_json::to_vec(&data)?;
        if bytes.len() as u64 > CAPTIONS_LIMIT {
            return Err(AppError::invalid("内封字幕超过大小限制"));
        }
        if !playback.0.lock().unwrap().contains_key(&source_url) {
            return Err(AppError::busy("视频已关闭"));
        }
        let dest = if data["tracks"].as_array().is_some_and(Vec::is_empty) {
            &empty
        } else {
            &file
        };
        crate::store::write_atomic(dest, &bytes)?;
        data
    };
    if let Some(session) = playback.0.lock().unwrap().get_mut(&source_url) {
        session.captions_safe = data["skipped"] == 0 && data["truncated"] == false;
    }
    let mut data = data;
    if let Some(mut tracks) = crate::store::read_json_file(&file.with_file_name("companions.json"), 96 << 20)? {
        if let Some(items) = tracks.as_array_mut() {
            for item in items.iter_mut().filter_map(Value::as_object_mut) { item.remove("original"); }
        }
        data["companions"] = tracks;
    }
    Ok(data)
}

#[tauri::command]
pub async fn video_details(
    app: AppHandle,
    player: State<'_, Player>,
    path: PathBuf,
) -> AppResult<VideoDetails> {
    selected_video(&app, &path)?;
    let (program, mut args) = playback_command(&player.engine.program)?;
    args.extend([
        "--list-audio-tracks".into(),
        "--details".into(),
        "--input".into(),
        path.display().to_string(),
    ]);
    let output = worker::output(&program, &args, 60, 1024 * 1024).await?;
    serde_json::from_slice(&output).map_err(|_| AppError::invalid("视频音轨信息格式无效"))
}

#[tauri::command]
pub async fn prepare_playback(
    app: AppHandle,
    player: State<'_, Player>,
    playback: State<'_, Playback>,
    path: PathBuf,
    source_url: String,
    id: String,
    force: bool,
    repair_audio: bool,
    switching: Option<bool>,
    audio_track: Option<usize>,
    on_progress: Channel<Value>,
) -> AppResult<String> {
    selected_video(&app, &path)?;
    let track = audio_track.unwrap_or(0);
    let (folder, remux) = {
        let current = playback.0.lock().unwrap();
        let item = current
            .get(&source_url)
            .and_then(|s| s.item.as_ref())
            .filter(|item| item.path == path)
            .ok_or_else(|| AppError::busy("视频已切换"))?;
        (item.folder.clone(), item.path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mkv")))
    };
    // Alternate audio playback uses a disposable single-track remux.
    // Only a verified multi-track output can replace the library file.
    let archive = track == 0 && !switching.unwrap_or(false);
    let (program, mut args) = playback_command(&player.engine.program)?;
    let directory = tempfile::Builder::new()
        .prefix("playback-")
        .tempdir_in(folder)?;
    let output = directory.path().join(PREVIEW_FILE);
    args.extend([
        "--playback".into(),
        "--input".into(),
        path.display().to_string(),
        "--directory".into(),
        directory.path().display().to_string(),
    ]);
    if archive {
        args.push("--library-video".into());
    }
    if force {
        args.push("--force-transcode".into());
    }
    if repair_audio {
        args.push("--repair-audio".into());
    }
    if let Some(audio_track) = audio_track {
        args.extend(["--audio-track".into(), audio_track.to_string()]);
    }
    let cancel = Cancel::default();
    {
        let mut current = playback.0.lock().unwrap();
        let session = current
            .get_mut(&source_url)
            .ok_or_else(|| AppError::busy("视频已切换"))?;
        session.pending = Some(Conversion {
            id: id.clone(),
            cancel: cancel.clone(),
        });
    }
    let result = async {
        let opening = if remux && archive && !force {
            Some(VideoStream::open(directory.path().join("opening.mp4")).await)
        } else {
            None
        };
        if remux {
            crate::maintenance::record(&player.paths.data, "mkv-engine");
        }
        // Limit silence, not the total duration of a movie. A malformed input
        // can hang during stream discovery before FFmpeg emits its first frame.
        let heartbeat = tokio::sync::Notify::new();
        let outcome = {
            let work = worker::run(&program, &args, &cancel, |event| {
                heartbeat.notify_one();
                let mut message = json!(event);
                if event.stage == "opening" {
                    if let Some(stream) = opening.as_ref().filter(|s| s.url.starts_with("http://")) {
                        message["openingUrl"] = json!(stream.url);
                    }
                }
                let _ = on_progress.send(message);
            });
            tokio::pin!(work);
            loop {
                tokio::select! {
                    result = &mut work => break result?,
                    _ = heartbeat.notified() => continue,
                    _ = tokio::time::sleep(std::time::Duration::from_secs(120)), if remux => {
                        cancel.cancel();
                        let _ = work.await;
                        return Err(AppError::unavailable("读取 MKV 连续两分钟没有进度，已停止处理并保留原文件。"));
                    }
                }
            }
        };
        if matches!(outcome, Outcome::Cancelled) || cancel.is_cancelled() {
            return Err(AppError::busy("已取消兼容播放"));
        }
        if !output
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
        {
            return Err(AppError::invalid("没有生成可播放的视频"));
        }
        if archive {
            let verified =
                crate::store::read_json_file(&directory.path().join("verified.json"), 1024)?;
            if verified.as_ref().and_then(|v| v["size"].as_u64()) != Some(output.metadata()?.len())
            {
                return Err(AppError::invalid(
                    "转换结果未通过校验，原文件已保留。请更新本地引擎。",
                ));
            }
        }
        let stream = VideoStream::open(output).await;
        Ok(Preview {
            id: id.clone(),
            stream,
            opening,
            directory: Some(Arc::new(directory)),
            archive,
            track,
        })
    }
    .await;

    if remux {
        let event = if result.is_ok() { "mkv-ready" } else { "mkv-stopped" };
        crate::maintenance::record(&player.paths.data, event);
    }
    let mut current = playback.0.lock().unwrap();
    let session = current
        .get_mut(&source_url)
        .filter(|session| session.pending.as_ref().is_some_and(|job| job.id == id))
        .ok_or_else(|| AppError::busy("已取消兼容播放"))?;
    session.pending.take();
    let preview = result?;
    let url = preview.stream.url.clone();
    session.preview = Some(preview);
    Ok(url)
}

#[tauri::command]
pub async fn release_playback(playback: State<'_, Playback>, id: String) -> AppResult<bool> {
    Ok(playback.release(&id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_uses_the_bundled_ffmpeg_for_the_same_target() {
        let directory = tempfile::tempdir().unwrap();
        for suffix in [
            "",
            ".exe",
            "-aarch64-apple-darwin",
            "-x86_64-pc-windows-msvc.exe",
        ] {
            let engine = directory.path().join(format!("learning-engine{suffix}"));
            let ffmpeg = directory.path().join(format!("ffmpeg{suffix}"));
            std::fs::write(&engine, b"engine").unwrap();
            std::fs::write(&ffmpeg, b"ffmpeg").unwrap();
            let (program, args) = playback_command(&engine).unwrap();
            assert_eq!(program, engine);
            assert_eq!(args, ["--portable", "--ffmpeg", ffmpeg.to_str().unwrap()]);
        }
    }

    #[tokio::test]
    async fn cancellation_keeps_the_playable_preview_and_closing_releases_everything() {
        let playback = Playback::default();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(PREVIEW_FILE);
        std::fs::write(&path, b"temporary").unwrap();
        let source = VideoStream::open(path.clone()).await;
        let url = source.url.clone();
        let stream = VideoStream::open(path.clone()).await;
        let route = stream.url.parse::<hyper::Uri>().unwrap().path().to_owned();
        let cancel = Cancel::default();
        playback.0.lock().unwrap().insert(
            source.url.clone(),
            Session {
                native: None,
                source: Some(source),
                mkv: None,
                item: None,
                captions_safe: false,
                scan: Cancel::default(),
                pending: Some(Conversion {
                    id: "pending".into(),
                    cancel: cancel.clone(),
                }),
                preview: Some(Preview {
                    id: "ready".into(),
                    stream,
                    opening: None,
                    directory: Some(Arc::new(directory)),
                    archive: false,
                    track: 0,
                }),
            },
        );
        let scan = playback.0.lock().unwrap()[&url].scan.clone();
        let other = VideoStream::open(path.clone()).await;
        let other_url = other.url.clone();
        playback.0.lock().unwrap().insert(
            other_url.clone(),
            Session {
                native: None,
                source: Some(other),
                mkv: None,
                pending: None,
                preview: None,
                item: None,
                captions_safe: false,
                scan: Cancel::default(),
            },
        );
        assert!(playback.release(&other_url));
        assert!(!playback.release("previous"));
        assert!(!cancel.is_cancelled());
        assert!(!scan.is_cancelled());
        playback.release("pending");
        assert!(playback.resolve(&route).is_some());
        assert!(playback.resolve("/previous.mp4").is_none());
        assert!(cancel.is_cancelled());
        assert!(path.is_file());
        playback.release(&url);
        assert!(scan.is_cancelled());
        assert!(playback.resolve(&route).is_none());
        assert!(!path.exists());
        assert!(playback.0.lock().unwrap().is_empty());
    }
}
