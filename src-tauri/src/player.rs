use crate::error::{AppError, AppResult};
use crate::lyrics::{self, LyricsModel};
use crate::ollama::{valid_model, Ollama};
use crate::paths::AppPaths;
use crate::store::{read_json_file, write_atomic, Job, Settings};
use crate::transcript_cache::{self, Cache};
use crate::worker::{self, Cancel, Outcome, RunPlan, Translation, WorkerEvent, WorkerRuntime};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

const SUBTITLE_LIMIT: u64 = 16 * 1024 * 1024;
const MUSIC_LIBRARY_LIMIT: u64 = 16 * 1024 * 1024;

pub struct Player {
    pub engine: crate::setup::Engine,
    paths: AppPaths,
    settings: Settings,
    session: tokio::sync::Mutex<()>,
    active: Mutex<Option<Cancel>>,
    music: Arc<Mutex<()>>,
}

impl Player {
    pub fn new(paths: AppPaths) -> Self {
        Self {
            engine: crate::setup::Engine::new(&paths),
            settings: Settings::load(&paths.config()),
            paths,
            session: tokio::sync::Mutex::new(()),
            active: Mutex::new(None),
            music: Arc::new(Mutex::new(())),
        }
    }

    fn transcript_cache(&self, path: &Path, track: Option<usize>) -> AppResult<Cache> {
        let whisper = if self.engine.program.is_file() && self.engine.whisper_ready() {
            self.engine.directory.clone()
        } else {
            self.paths.whisper(&self.settings.whisper_size)
        };
        let mut files = vec![whisper.join("model.bin"), whisper.join("tokenizer.json"), whisper.join("config.json")];
        if track.is_none() {
            files.push(self.paths.models().join("lyrics-model.json"));
            if let Some(model) = LyricsModel::load(&self.paths.models()) {
                files.push(model.directory.join("model.bin"));
                files.push(model.directory.join("tokenizer.json"));
                files.push(model.directory.join("config.json"));
            }
        }
        Cache::new(&self.paths.data, path, track, &files)
    }

    fn runtime(&self) -> AppResult<WorkerRuntime> {
        let paths = &self.paths;
        let mut runtime = WorkerRuntime {
            python: paths.python(),
            ffmpeg: paths.ffmpeg(),
            ffprobe: paths.ffprobe(),
            script: paths.worker(),
            whisper: paths.whisper(&self.settings.whisper_size),
            ollama: crate::ollama::local_url(&self.settings.ollama)?,
            device: self.settings.device.clone(),
            ocr_helper: paths.ocr_helper(),
        };
        if cfg!(debug_assertions) {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
            runtime.script = root.join("worker/pipeline.py");
            let venv = root.join(if cfg!(windows) {
                ".venv/Scripts/python.exe"
            } else {
                ".venv/bin/python3"
            });
            if venv.is_file() {
                runtime.python = venv;
            }
            let python = if cfg!(windows) { "python" } else { "python3" };
            for (path, name) in [
                (&mut runtime.python, python),
                (&mut runtime.ffmpeg, "ffmpeg"),
                (&mut runtime.ffprobe, "ffprobe"),
            ] {
                if !path.is_file() {
                    *path = crate::paths::which(name, &[]).ok_or_else(|| {
                        AppError::unavailable(format!("未找到 {name}，请先配置本地字幕环境"))
                    })?;
                }
            }
        }
        if [
            &runtime.python,
            &runtime.script,
            &runtime.ffmpeg,
            &runtime.ffprobe,
        ]
        .iter()
        .any(|path| !path.is_file())
        {
            return Err(AppError::unavailable(
                "未安装完整字幕运行环境，仍可导入本地字幕",
            ));
        }
        Ok(runtime)
    }
}

fn selected_file(app: &AppHandle, path: &Path, allowed: &[&str]) -> AppResult<()> {
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    if !path.is_absolute()
        || !allowed
            .iter()
            .any(|ext| ext.eq_ignore_ascii_case(extension))
        || !app.asset_protocol_scope().is_allowed(path)
        || !path.is_file()
    {
        return Err(AppError::invalid(
            "请通过文件选择器或拖放打开支持的本地文件",
        ));
    }
    Ok(())
}

pub fn selected_video(app: &AppHandle, path: &Path) -> AppResult<()> {
    let extensions: Vec<&str> = serde_json::from_str(include_str!("../../src/learning/video-extensions.json"))?;
    selected_file(app, path, &extensions)
}

#[tauri::command]
pub async fn read_subtitle(app: AppHandle, path: PathBuf) -> AppResult<String> {
    selected_file(&app, &path, &["srt", "vtt", "json"])?;
    if tokio::fs::metadata(&path).await?.len() > SUBTITLE_LIMIT {
        return Err(AppError::invalid("字幕文件不能超过 16 MB"));
    }
    tokio::fs::read_to_string(path)
        .await
        .map_err(|_| AppError::invalid("无法读取字幕，请使用 UTF-8 编码"))
}

#[tauri::command]
pub async fn save_subtitle(app: AppHandle, text: String) -> AppResult<bool> {
    let picked = app
        .dialog()
        .file()
        .add_filter("SRT 字幕", &["srt"])
        .set_file_name("双语字幕.srt")
        .blocking_save_file();
    let Some(file) = picked else { return Ok(false) };
    let path = file
        .into_path()
        .map_err(|_| AppError::invalid("请选择本地保存位置"))?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("srt"))
    {
        return Err(AppError::invalid("请使用 .srt 扩展名"));
    }
    write_atomic(&path, text.as_bytes())?;
    Ok(true)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioLyricsFile {
    extension: String,
    content: String,
}

fn find_lyrics_sidecar(path: &Path) -> AppResult<Option<AudioLyricsFile>> {
    for extension in LYRIC_EXTENSIONS {
        let Some(resolved) = lyric_sidecar(path, extension)? else { continue };
        let content = std::fs::read_to_string(&resolved)
            .map_err(|_| AppError::invalid("配套歌词无法读取，请使用 UTF-8 编码"))?;
        return Ok(Some(AudioLyricsFile { extension: extension.to_string(), content }));
    }
    Ok(None)
}

#[tauri::command]
pub fn find_audio_lyrics(app: AppHandle, path: PathBuf) -> AppResult<Option<AudioLyricsFile>> {
    let extensions: Vec<&str> = serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
    selected_file(&app, &path, &extensions)?;
    find_lyrics_sidecar(&path)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MusicTrack {
    pub path: PathBuf,
    pub name: String,
    pub title: String,
}

fn music_tracks(paths: &AppPaths) -> AppResult<Vec<MusicTrack>> {
    std::fs::create_dir_all(paths.music())?;
    let Some(value) = read_json_file(&paths.music_index(), MUSIC_LIBRARY_LIMIT)? else {
        return Ok(Vec::new());
    };
    let tracks: Vec<MusicTrack> = serde_json::from_value(value)?;
    let directory = paths.music().canonicalize()?;
    let extensions: Vec<String> = serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
    Ok(tracks.into_iter().filter(|track| {
        track.path.parent().and_then(|parent| parent.canonicalize().ok()).as_ref() == Some(&directory)
            && std::fs::symlink_metadata(&track.path).is_ok_and(|metadata| metadata.file_type().is_file())
            && track.path.extension().and_then(|value| value.to_str())
                .is_some_and(|extension| extensions.iter().any(|allowed| allowed.eq_ignore_ascii_case(extension)))
    }).collect())
}

fn save_music_tracks(paths: &AppPaths, tracks: &[MusicTrack]) -> AppResult<()> {
    let bytes = serde_json::to_vec_pretty(tracks)?;
    write_atomic(&paths.music_index(), &bytes)
}

const LYRIC_EXTENSIONS: [&str; 4] = ["lrc", "srt", "vtt", "json"];

fn lyric_sidecar(path: &Path, extension: &str) -> AppResult<Option<PathBuf>> {
    let candidate = path.with_extension(extension);
    let metadata = match std::fs::symlink_metadata(&candidate) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if metadata.len() > SUBTITLE_LIMIT {
        return Err(AppError::invalid("配套歌词文件不能超过 16 MB"));
    }
    // 同名 JSON 也可能是音乐库索引或用户自己的元数据，不随歌曲移动或删除。
    if extension == "json" {
        let text = std::fs::read_to_string(&candidate)?;
        let Ok(data) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
            return Ok(None);
        };
        if !data["language"].is_string() || !data["segments"].is_array() {
            return Ok(None);
        }
    }
    Ok(Some(candidate))
}

fn audio_sidecars(path: &Path) -> AppResult<Vec<PathBuf>> {
    LYRIC_EXTENSIONS.iter()
        .filter_map(|extension| lyric_sidecar(path, extension).transpose())
        .collect()
}

fn music_target(directory: &Path, source: &Path) -> AppResult<PathBuf> {
    let file_name = source.file_name().and_then(|value| value.to_str())
        .ok_or_else(|| AppError::invalid("音频文件名无法识别"))?;
    let stem = source.file_stem().and_then(|value| value.to_str())
        .ok_or_else(|| AppError::invalid("音频文件名无法识别"))?;
    let extension = source.extension().and_then(|value| value.to_str())
        .ok_or_else(|| AppError::invalid("音频格式无法识别"))?;
    // 歌词按主文件名匹配。即便音频扩展名不同，也不能共享主文件名。
    let mut occupied = std::collections::HashSet::from([String::from("library")]);
    for entry in std::fs::read_dir(directory)? {
        if let Some(name) = entry?.path().file_stem().and_then(|name| name.to_str()) {
            occupied.insert(name.to_lowercase());
        }
    }
    for suffix in 1_u32.. {
        let name = if suffix == 1 { file_name.to_owned() } else { format!("{stem} ({suffix}).{extension}") };
        let target = directory.join(name);
        if !occupied.contains(&target.file_stem().unwrap().to_string_lossy().to_lowercase())
            && !target.try_exists()?
            && LYRIC_EXTENSIONS.iter().all(|ext| !target.with_extension(ext).exists())
        {
            return Ok(target);
        }
    }
    Err(AppError::unavailable("无法为这首音乐分配文件名"))
}

fn move_music_file(source: &Path, target: &Path) -> AppResult<()> {
    match std::fs::rename(source, target) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::copy(source, target)?;
            if let Err(error) = std::fs::remove_file(source) {
                let _ = std::fs::remove_file(target);
                return Err(error.into());
            }
            Ok(())
        }
    }
}

#[tauri::command]
pub fn list_music(player: State<'_, Player>) -> AppResult<Vec<MusicTrack>> {
    let _guard = player.music.lock().map_err(|_| AppError::internal("音乐歌单状态异常"))?;
    let tracks = music_tracks(&player.paths)?;
    save_music_tracks(&player.paths, &tracks)?;
    Ok(tracks)
}

#[tauri::command]
pub async fn import_music(app: AppHandle, player: State<'_, Player>, path: PathBuf) -> AppResult<MusicTrack> {
    let paths = player.paths.clone();
    let music_lock = Arc::clone(&player.music);
    tokio::task::spawn_blocking(move || import_music_file(&app, &paths, &music_lock, path))
        .await
        .map_err(|_| AppError::internal("音乐导入任务中断"))?
}

fn import_music_file(app: &AppHandle, paths: &AppPaths, music_lock: &Mutex<()>, path: PathBuf) -> AppResult<MusicTrack> {
    let _guard = music_lock.lock().map_err(|_| AppError::internal("音乐歌单状态异常"))?;
    crate::media::selected_audio(app, &path)?;
    let source = path.canonicalize()?;
    let directory = paths.music();
    std::fs::create_dir_all(&directory)?;
    let canonical_directory = directory.canonicalize()?;
    let mut tracks = music_tracks(paths)?;
    if let Some(existing) = tracks.iter().find(|track| track.path == source) {
        return Ok(existing.clone());
    }
    if source.parent() == Some(canonical_directory.as_path()) {
        let track = music_track(source.clone())?;
        tracks.push(track.clone());
        save_music_tracks(paths, &tracks)?;
        return Ok(track);
    }

    let sidecars = audio_sidecars(&source)?;
    let target = music_target(&canonical_directory, &source)?;
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let transfers = std::iter::once((source.clone(), target.clone())).chain(sidecars.iter().map(|origin| {
        let extension = origin.extension().unwrap().to_string_lossy();
        (origin.clone(), target.with_extension(extension.as_ref()))
    }));
    for (origin, destination) in transfers {
        if let Err(error) = move_music_file(&origin, &destination) {
            for (moved_source, moved_target) in moved.into_iter().rev() {
                let _ = move_music_file(&moved_target, &moved_source);
            }
            return Err(error);
        }
        moved.push((origin, destination));
    }
    let track = music_track(target)?;
    tracks.push(track.clone());
    if let Err(error) = save_music_tracks(paths, &tracks) {
        for (origin, destination) in moved.into_iter().rev() {
            let _ = move_music_file(&destination, &origin);
        }
        return Err(error);
    }
    Ok(track)
}

fn music_track(path: PathBuf) -> AppResult<MusicTrack> {
    let name = path.file_name().and_then(|value| value.to_str())
        .ok_or_else(|| AppError::invalid("音频文件名无法识别"))?.to_owned();
    let title = path.file_stem().and_then(|value| value.to_str())
        .ok_or_else(|| AppError::invalid("音频文件名无法识别"))?.to_owned();
    Ok(MusicTrack { path, name, title })
}

#[tauri::command]
pub fn remove_music(player: State<'_, Player>, path: PathBuf) -> AppResult<()> {
    let _guard = player.music.lock().map_err(|_| AppError::internal("音乐歌单状态异常"))?;
    let directory = player.paths.music().canonicalize()?;
    let selected = path.canonicalize().map_err(|_| AppError::not_found("这首音乐已不在本地歌单中"))?;
    if selected.parent() != Some(directory.as_path()) {
        return Err(AppError::invalid("只能删除应用音乐目录中的歌曲"));
    }
    let mut tracks = music_tracks(&player.paths)?;
    if !tracks.iter().any(|track| track.path == selected) {
        return Err(AppError::not_found("这首音乐已不在本地歌单中"));
    }
    // 兼容旧歌单中已经存在的同名不同格式歌曲。
    let stem = selected.file_stem().unwrap().to_string_lossy().to_lowercase();
    let shared = tracks.iter().any(|track| track.path != selected
        && track.path.file_stem().is_some_and(|name| name.to_string_lossy().to_lowercase() == stem));
    let sidecars = if shared { Vec::new() } else { audio_sidecars(&selected)? };
    std::fs::remove_file(&selected)?;
    for sidecar in sidecars { let _ = std::fs::remove_file(sidecar); }
    tracks.retain(|track| track.path != selected);
    save_music_tracks(&player.paths, &tracks)
}

#[tauri::command]
pub async fn set_lyrics_model(
    app: AppHandle,
    player: State<'_, Player>,
    language: Option<String>,
) -> AppResult<()> {
    let choice = if let Some(code) = language {
        if !lyrics::valid_language(&code) {
            return Err(AppError::invalid("请选择第二个语音模型对应的歌词语言"));
        }
        let Some(folder) = app.dialog().file()
            .set_title("选择可信的本地 faster-whisper 模型目录")
            .blocking_pick_folder() else {
                return Ok(());
            };
        let directory = folder.into_path().map_err(|_| AppError::invalid("请选择本地模型目录"))?;
        Some((code, directory))
    } else {
        None
    };
    LyricsModel::save(&player.paths.models(), choice)
}

#[tauri::command]
pub async fn model_options(player: State<'_, Player>) -> AppResult<Value> {
    let mut models = match Ollama::new(&player.settings.ollama) {
        Ok(client) => client.local_models().await.unwrap_or_default(),
        Err(_) => vec![],
    };
    models.retain(|name| name != crate::setup::MODEL);
    let ready = player.engine.ready();
    if ready {
        models.insert(0, crate::setup::MODEL.into());
    }
    let whisper = player.paths.whisper(&player.settings.whisper_size);
    let manual = ["model.bin", "tokenizer.json", "config.json"]
        .iter()
        .all(|name| whisper.join(name).is_file());
    Ok(
        json!({"models": models, "preferred": player.settings.translation_model,
        "whisper": whisper, "installed": player.engine.whisper_ready() || manual, "ready": ready,
        "engine": player.engine.program.is_file(), "manual": manual,
        "vocalsReady": player.engine.vocals_ready(),
        "lyricsModel": LyricsModel::load(&player.paths.models()).map(|model| model.info())}),
    )
}

#[tauri::command]
pub async fn analyze_sentence(
    player: State<'_, Player>,
    transcript: Value,
    index: usize,
    model: String,
    language: String,
) -> AppResult<Value> {
    let rows = transcript["segments"]
        .as_array()
        .ok_or_else(|| AppError::invalid("缺少字幕"))?;
    if rows.len() > 5
        || index >= rows.len()
        || !matches!(language.as_str(), "en" | "zh")
        || rows.iter().any(|row| {
            ["text", "en", "zh"].iter().any(|key| {
                !row[key]
                    .as_str()
                    .is_some_and(|text| text.chars().count() <= 6000)
            })
        })
    {
        return Err(AppError::invalid("字幕内容或解析语言无效"));
    }
    if model == crate::setup::MODEL {
        let request = crate::lesson::request(&transcript, index, &model, &language);
        let lesson = player.engine.analyze(&request).await?;
        return Ok(json!({"lesson": lesson, "model": "Google Gemma 3 12B Q5_K_M", "language": language}));
    }
    let client = Ollama::new(&player.settings.ollama)?;
    client.verify_local(&model).await?;
    let lesson = crate::lesson::generate(&client, &transcript, index, &model, &language).await?;
    Ok(json!({"lesson": lesson, "model": model, "language": language}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Generation {
    path: PathBuf,
    model: String,
    language: String,
    #[serde(default)]
    audio_track: Option<usize>,
    #[serde(default)]
    separate_vocals: bool,
    #[serde(default)]
    retry: bool,
    #[serde(default)]
    segment_id: Option<u64>,
}

// Checkpoints include the file signature for retries. Only the transcript goes to the WebView.
fn public_transcript(mut data: Value) -> Value {
    if let Some(object) = data.as_object_mut() {
        object.remove("sourceKey");
        object.remove("translationModel");
        object.remove("requestedLanguage");
    }
    data
}

#[tauri::command]
pub async fn cached_transcript(
    app: AppHandle,
    player: State<'_, Player>,
    path: PathBuf,
    audio_track: Option<usize>,
) -> AppResult<Option<Value>> {
    if audio_track.is_some() {
        selected_video(&app, &path)?;
    } else {
        crate::media::selected_audio(&app, &path)?;
    }
    let cache = player.transcript_cache(&path, audio_track)?;
    tokio::task::spawn_blocking(move || cache.load().map(|value| value.map(public_transcript)))
        .await
        .map_err(|_| AppError::internal("读取字幕缓存失败"))?
}

#[tauri::command]
pub async fn clear_transcript_cache(player: State<'_, Player>) -> AppResult<()> {
    let _session = player.session.try_lock().map_err(|_| AppError::busy("请等待识别任务结束"))?;
    transcript_cache::clear(&player.paths.data)
}

fn recover_transcript(path: &Path, updates: Vec<Translation>, notice: String) -> AppResult<Value> {
    let mut saved = read_json_file(path, SUBTITLE_LIMIT)?
        .ok_or_else(|| AppError::internal("没有可恢复的原文"))?;
    // The worker batches disk writes. Merge even the last few sentences seen
    // before a cancellation so that retrying won't discard or repeat them.
    for update in updates {
        transcript_cache::apply(&mut saved, update);
    }
    write_atomic(path, &serde_json::to_vec(&saved)?)?;
    saved["notice"] = notice.into();
    Ok(public_transcript(saved))
}

async fn generate_transcript(
    app: AppHandle,
    player: State<'_, Player>,
    mut request: Generation,
    audio_only: bool,
    on_progress: Channel<WorkerEvent>,
) -> AppResult<Value> {
    if audio_only {
        let extensions: Vec<&str> = serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
        selected_file(&app, &request.path, &extensions)?;
    } else {
        selected_video(&app, &request.path)?;
    }
    let valid_language = request.language == "auto" || lyrics::valid_language(&request.language);
    if (!request.model.is_empty() && !valid_model(&request.model)) || !valid_language {
        return Err(AppError::invalid("请选择本地翻译模型和有效语言"));
    }
    let _session = player
        .session
        .try_lock()
        .map_err(|_| AppError::busy("正在处理另一个字幕任务"))?;
    let _reading = player
        .engine
        .access
        .try_read()
        .map_err(|_| AppError::busy("请等待模型安装完成"))?;
    let local = request.model == crate::setup::MODEL;
    let translation_ready = !local || player.engine.ready();
    let whisper_ready = player.engine.whisper_ready();
    if whisper_ready && !request.retry {
        player.engine.ensure_whisper_config()?;
    }
    let portable = player.engine.program.is_file();
    let runtime = if portable {
        WorkerRuntime {
            python: player.engine.program.clone(),
            script: PathBuf::new(),
            ffmpeg: PathBuf::new(),
            ffprobe: PathBuf::new(),
            ocr_helper: None,
            whisper: if whisper_ready {
                player.engine.directory.clone()
            } else {
                player.paths.whisper(&player.settings.whisper_size)
            },
            ollama: player.settings.ollama.clone(),
            device: if local {
                "cpu".into()
            } else {
                player.settings.device.clone()
            },
        }
    } else {
        player.runtime()?
    };
    if !request.retry && !runtime.whisper.join("model.bin").is_file() {
        return Err(AppError::unavailable("请先安装本地语音识别模型"));
    }
    let track = (!audio_only).then_some(request.audio_track.unwrap_or(0));
    let cache = player.transcript_cache(&request.path, track)?;
    let directory = tempfile::tempdir()?;
    let checkpoint = directory.path().join("subtitle-progress.json");
    if request.retry {
        let saved = cache.load()?.ok_or_else(|| AppError::invalid("媒体、音轨或语音模型已变更，请重新提取"))?;
        request.language = saved["requestedLanguage"].as_str().filter(|code| *code == "auto" || lyrics::valid_language(code))
            .unwrap_or("auto").to_string();
        request.separate_vocals = saved["lyrics"]["separated"].as_bool().unwrap_or(false);
        write_atomic(&checkpoint, &serde_json::to_vec(&saved)?)?;
    }
    let job = Job {
        input: request.path.to_string_lossy().into_owned(),
        model: if translation_ready {
            request.model
        } else {
            String::new()
        },
        language: request.language,
        ..Default::default()
    };
    let plan = RunPlan {
        kind: if request.retry { "retry" } else { "subtitles" }.into(),
        retry_segment: request.segment_id,
        ..Default::default()
    };
    let mut args = worker::worker_args(&job, &plan, directory.path(), &runtime);
    if portable {
        args[0] = "--portable".into();
    }
    if let Some(index) = request.audio_track.filter(|_| !audio_only) {
        args.extend(["--audio-track".into(), index.to_string()]);
    }
    if local && translation_ready {
        args.extend(["--gguf".into(), player.engine.gguf().display().to_string()]);
    }
    args.push("--transcript-only".into());
    if audio_only {
        args.push("--audio-only".into());
        if request.separate_vocals {
            if !player.engine.vocals_ready() {
                return Err(AppError::unavailable("请先安装人声分离模型，或关闭人声分离"));
            }
            args.extend(["--vocals-model".into(), player.engine.vocals().display().to_string()]);
        }
        if let Some(model) = LyricsModel::load(&player.paths.models()) {
            model.append_args(&mut args, &job.language);
        }
    }
    let cancel = Cancel::default();
    *player.active.lock().unwrap() = Some(cancel.clone());
    let mut extracted = false;
    let mut logging = false;
    let mut updates = Vec::new();
    let result = worker::run(&runtime.python, &args, &cancel, |mut event| {
        if event.stage == "extracted" {
            if let Ok(Some(data)) = read_json_file(&checkpoint, SUBTITLE_LIMIT) {
                logging = cache.snapshot(&data, &job.language).is_ok();
                event.transcript = Some(public_transcript(data));
                extracted = true;
            }
        }
        if let Some(update) = &event.translation {
            if logging && cache.append(update).is_err() {
                logging = false;
            }
            updates.push(update.clone());
        }
        let _ = on_progress.send(event);
    })
    .await;
    player.active.lock().unwrap().take();
    let mut transcript = match result {
        Ok(Outcome::Finished) => read_json_file(
            &directory.path().join("transcript.json"),
            SUBTITLE_LIMIT,
        )?
        .ok_or_else(|| AppError::internal("没有生成可读取的字幕"))?,
        Ok(Outcome::Cancelled) if extracted => recover_transcript(
            &checkpoint,
            updates,
            "已停止翻译，保留原文和已完成的译文。".into(),
        )?,
        Ok(Outcome::Cancelled) => return Err(AppError::busy("已取消生成")),
        Err(error) if extracted => recover_transcript(&checkpoint, updates, error.message)?,
        Err(error) => return Err(error),
    };
    // A checkpoint retains the source signature used by Python for retry validation.
    // Chinese transcripts finish immediately and have no translation checkpoint.
    let saved = read_json_file(&checkpoint, SUBTITLE_LIMIT).ok().flatten();
    if cache.snapshot(saved.as_ref().unwrap_or(&transcript), &job.language).is_err() {
        transcript["notice"] = "无法保存本地缓存，请在关闭前导出 SRT。".into();
    }
    Ok(transcript)
}

#[tauri::command]
pub async fn generate_subtitles(
    app: AppHandle,
    player: State<'_, Player>,
    request: Generation,
    on_progress: Channel<WorkerEvent>,
) -> AppResult<Value> {
    generate_transcript(app, player, request, false, on_progress).await
}

#[tauri::command]
pub async fn generate_lyrics(
    app: AppHandle,
    player: State<'_, Player>,
    request: Generation,
    on_progress: Channel<WorkerEvent>,
) -> AppResult<Value> {
    generate_transcript(app, player, request, true, on_progress).await
}

#[tauri::command]
pub fn cancel_generation(player: State<'_, Player>) {
    if let Some(cancel) = player.active.lock().unwrap().as_ref() {
        cancel.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_translation_retains_original_words_and_completed_sentences_for_retry() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("subtitle-progress.json");
        let checkpoint = json!({"sourceKey":{"track":1}, "translationModel":"test", "language":"ja",
            "segments":[{"id":0,"text":"こんにちは","words":[{"start":0.1}],"zh":"","translationStatus":"pending"},
                        {"id":1,"text":"また","zh":"","translationStatus":"pending"}]});
        write_atomic(&path, &serde_json::to_vec(&checkpoint).unwrap()).unwrap();
        let event: WorkerEvent = serde_json::from_value(json!({"stage":"translating",
            "translation":{"id":0,"zh":"你好","translationStatus":"translated","translationError":""}})).unwrap();
        let result =
            recover_transcript(&path, vec![event.translation.unwrap()], "已停止翻译".into())
                .unwrap();
        assert_eq!(result["segments"][0]["words"][0]["start"], 0.1);
        assert_eq!(result["segments"][0]["text"], "こんにちは");
        assert_eq!(result["segments"][0]["zh"], "你好");
        assert_eq!(result["segments"][1], checkpoint["segments"][1]);
        assert!(result.get("sourceKey").is_none());
        let saved = read_json_file(&path, SUBTITLE_LIMIT).unwrap().unwrap();
        assert_eq!(saved["segments"], result["segments"]);
        assert_eq!(saved["sourceKey"], checkpoint["sourceKey"]);
        assert!(saved.get("notice").is_none());
    }

    #[test]
    fn music_import_avoids_existing_audio_and_lyric_names() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("song.mp3");
        std::fs::write(directory.path().join("song.mp3"), b"existing audio").unwrap();
        std::fs::write(directory.path().join("song (2).lrc"), b"existing lyrics").unwrap();
        let target = music_target(directory.path(), &source).unwrap();
        assert_eq!(target.file_name().unwrap(), "song (3).mp3");
    }

    #[test]
    fn music_import_separates_formats_and_preserves_unrelated_json() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(root.join("Song.flac"), b"audio").unwrap();
        assert_eq!(music_target(root, Path::new("song.mp3")).unwrap(), root.join("song (2).mp3"));
        assert_eq!(music_target(root, Path::new("library.mp3")).unwrap(), root.join("library (2).mp3"));
        let track = root.join("library.mp3");
        std::fs::write(root.join("library.json"), b"[]").unwrap();
        assert!(audio_sidecars(&track).unwrap().is_empty());
        assert!(find_lyrics_sidecar(&track).unwrap().is_none());
        std::fs::write(root.join("library.json"), r#"{"language":"zh","segments":[]}"#).unwrap();
        assert_eq!(audio_sidecars(&track).unwrap(), vec![root.join("library.json")]);
    }

    #[test]
    fn moved_music_leaves_a_complete_copy_in_the_library() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.mp3");
        let target = directory.path().join("library.mp3");
        std::fs::write(&source, b"audio bytes").unwrap();
        move_music_file(&source, &target).unwrap();
        assert!(!source.exists());
        assert_eq!(std::fs::read(target).unwrap(), b"audio bytes");
    }

    #[test]
    fn music_playlist_persists_only_files_inside_its_library_directory() {
        let directory = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(directory.path().join("data"), directory.path().join("runtime"));
        std::fs::create_dir_all(paths.music()).unwrap();
        let inside = paths.music().join("inside.mp3");
        let outside = directory.path().join("outside.mp3");
        std::fs::write(&inside, b"audio").unwrap();
        std::fs::write(&outside, b"audio").unwrap();
        let track = music_track(inside).unwrap();
        save_music_tracks(&paths, std::slice::from_ref(&track)).unwrap();
        assert_eq!(music_tracks(&paths).unwrap(), vec![track]);
        let hostile = MusicTrack { path: outside, name: "outside.mp3".into(), title: "outside".into() };
        save_music_tracks(&paths, &[hostile]).unwrap();
        assert!(music_tracks(&paths).unwrap().is_empty());
    }

    #[test]
    fn finds_only_same_name_sidecars_in_the_audio_directory() {
        let directory = tempfile::tempdir().unwrap();
        let audio = directory.path().join("song.mp3");
        std::fs::write(&audio, b"audio").unwrap();
        std::fs::write(directory.path().join("song.lrc"), "[00:01.00]Hello").unwrap();
        std::fs::write(directory.path().join("other.srt"), "wrong").unwrap();
        let lyrics = find_lyrics_sidecar(&audio).unwrap().unwrap();
        assert_eq!(lyrics.extension, "lrc");
        assert_eq!(lyrics.content, "[00:01.00]Hello");
        std::fs::remove_file(directory.path().join("song.lrc")).unwrap();
        assert!(find_lyrics_sidecar(&audio).unwrap().is_none());
    }

    #[test]
    fn music_import_keeps_every_supported_sidecar_for_the_same_track() {
        let directory = tempfile::tempdir().unwrap();
        let audio = directory.path().join("song.mp3");
        std::fs::write(&audio, b"audio").unwrap();
        std::fs::write(directory.path().join("song.lrc"), "[00:01.00]Lyrics").unwrap();
        std::fs::write(directory.path().join("song.srt"), "1\nsubtitle").unwrap();
        std::fs::write(directory.path().join("other.vtt"), "WEBVTT").unwrap();
        let sidecars = audio_sidecars(&audio).unwrap();
        assert_eq!(sidecars.len(), 2);
        assert!(sidecars.iter().all(|path| path.file_stem().unwrap() == "song"));
    }
}
