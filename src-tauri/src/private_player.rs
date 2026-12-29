use crate::{
    error::{AppError, AppResult},
    player::Player,
    vault::{
        self, location, locked,
        reader::{Playback, Reader},
        subtitles, Key, Movie, Pending, Source,
    },
    video_library::Roots,
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{
    http::{Request, Response},
    ipc::Channel,
    AppHandle, Emitter, Manager, Runtime, State, UriSchemeContext, UriSchemeResponder,
};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use zeroize::Zeroizing;

struct Review {
    id: String,
    files: Vec<subtitles::External>,
    tracks: Vec<subtitles::Track>,
}

struct Session {
    files: Vec<subtitles::External>,
    review: Option<Review>,
    ticket: String,
    key: Arc<Key>,
    fingerprint: [u8; 32],
    seen: Instant,
    picking: bool,
    selected: Option<Source>,
    pending: Option<Pending>,
    active: Option<(String, Playback)>,
}
#[derive(Default)]
struct Inner {
    generation: u64,
    session: Option<Session>,
    authenticating: bool,
}
#[derive(Default, Clone)]
pub struct PrivatePlayer(Arc<Mutex<Inner>>, Arc<tokio::sync::RwLock<()>>);
fn token() -> String {
    uuid::Uuid::new_v4().to_string()
}
fn interrupted<T>(_: T) -> AppError {
    AppError::internal("隐私库操作中断")
}
const IDLE: Duration = Duration::from_secs(300);

impl PrivatePlayer {
    // A worker may outlive a lock/blur. Keep the permit inside the blocking
    // worker until its last file operation has completed, even on cancellation.
    fn writing(&self) -> AppResult<tokio::sync::OwnedRwLockReadGuard<()>> {
        self.1
            .clone()
            .try_read_owned()
            .map_err(|_| AppError::busy("隐私库正在迁移"))
    }
    fn moving(&self) -> AppResult<tokio::sync::OwnedRwLockWriteGuard<()>> {
        let permit = self
            .1
            .clone()
            .try_write_owned()
            .map_err(|_| AppError::busy("请等待隐私库操作完成"))?;
        let state = self.0.lock().unwrap();
        if state.session.is_some() || state.authenticating {
            return Err(AppError::busy("请先锁定隐私库"));
        }
        Ok(permit)
    }
    fn access<T>(
        &self,
        ticket: &str,
        f: impl FnOnce(&mut Session) -> AppResult<T>,
    ) -> AppResult<T> {
        let mut state = self.0.lock().unwrap();
        let s = state
            .session
            .as_mut()
            .filter(|s| s.ticket == ticket && s.seen.elapsed() < IDLE)
            .ok_or_else(locked)?;
        s.seen = Instant::now();
        f(s)
    }
    fn revoke(&self, blur: bool) -> bool {
        let mut state = self.0.lock().unwrap();
        if blur && state.session.as_ref().is_some_and(|s| s.picking) {
            return false;
        }
        state.generation = state.generation.wrapping_add(1);
        state.session.take().is_some() || state.authenticating
    }
    fn resolve(&self, route: &str) -> Option<Arc<Reader>> {
        let mut state = self.0.lock().unwrap();
        let s = state.session.as_mut().filter(|s| s.seen.elapsed() < IDLE)?;
        let (id, playback) = s.active.as_ref()?;
        if id != route {
            return None;
        }
        s.seen = Instant::now();
        Some(playback.0.clone())
    }
}
pub fn lock_window(app: &AppHandle, blur: bool) {
    if app
        .try_state::<PrivatePlayer>()
        .is_some_and(|v| v.revoke(blur))
    {
        let _ = app.emit_to("main", "vault-locked", ());
    }
}
pub fn install(app: &AppHandle) {
    let vault = PrivatePlayer::default();
    app.manage(vault.clone());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if vault
                .0
                .lock()
                .unwrap()
                .session
                .as_ref()
                .is_some_and(|s| s.seen.elapsed() >= IDLE)
            {
                lock_window(&app, false);
            }
        }
    });
}

#[tauri::command]
pub async fn library_storage(
    window: tauri::WebviewWindow,
    player: State<'_, Player>,
) -> AppResult<Value> {
    if window.label() != "main" {
        return Err(locked());
    }
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || {
        let mut folders = vec![];
        let roots = Roots::load(&paths)?;
        for (index, path) in roots.directories().iter().enumerate() {
            let size = if *path == paths.videos() && !path.try_exists()? {
                Some(0)
            } else {
                location::usage(path).ok()
            };
            folders.push(json!({"kind":"video","index":index,"path":path,"bytes":size}));
        }
        for (kind, path) in [
            ("music", paths.music()),
            ("models", paths.models()),
            ("ollama", paths.ollama_home()),
        ] {
            let size = if path.try_exists().ok() == Some(false) {
                Some(0)
            } else {
                location::usage(&path).ok()
            };
            folders.push(json!({"kind":kind,"path":path,"bytes":size}));
        }
        let private = location::status(&paths).unwrap_or_else(|e| json!({"error":e.message}));
        Ok(json!({"folders":folders,"private":private}))
    })
    .await
    .map_err(interrupted)?
}

// Never accept a path, URL or opener executable from the webview.
#[tauri::command]
pub async fn open_library_folder(
    window: tauri::WebviewWindow,
    player: State<'_, Player>,
    kind: String,
    index: Option<usize>,
) -> AppResult<()> {
    if window.label() != "main" {
        return Err(locked());
    }
    let paths = &player.paths;
    let path = match kind.as_str() {
        "video" => Roots::load(paths)?
            .directories()
            .get(index.unwrap_or(0))
            .cloned()
            .ok_or_else(locked)?,
        "music" => paths.music(),
        "models" => paths.models(),
        "ollama" => paths.ollama_home(),
        "private" => location::current(paths)?,
        _ => return Err(locked()),
    };
    if path == paths.videos()
        || path == paths.music()
        || path == paths.models()
        || path == paths.ollama_home()
    {
        std::fs::create_dir_all(&path)?;
    }
    if !path.is_absolute() || !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(AppError::unavailable("目录不可用，请检查外接磁盘"));
    }
    window
        .opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|_| AppError::unavailable("无法打开目录"))
}

#[tauri::command]
pub async fn vault_relocate(
    window: tauri::WebviewWindow,
    vault: State<'_, PrivatePlayer>,
    player: State<'_, Player>,
    action: String,
    password: String,
    setup: bool,
    progress: Channel<u32>,
) -> AppResult<Option<bool>> {
    let password = Zeroizing::new(password);
    if window.label() != "main" || !window.is_focused().unwrap_or(false) {
        return Err(locked());
    }
    let permit = vault.moving()?;
    let picked = match action.as_str() {
        "reset" if !setup => None,
        "move" | "reconnect" => {
            let title = if action == "reconnect" {
                "选择原隐私库文件夹（包含 key）"
            } else {
                "选择保存位置，将在此创建 DaoWave Private"
            };
            let Some(folder) = window
                .dialog()
                .file()
                .set_title(title)
                .blocking_pick_folder()
            else {
                return Ok(None);
            };
            Some(
                folder
                    .into_path()
                    .map_err(|_| AppError::invalid("请选择本机或外接磁盘上的文件夹"))?,
            )
        }
        _ => return Err(locked()),
    };
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if action == "reconnect" {
            location::reconnect(&paths, picked.ok_or_else(locked)?, password)?;
            return Ok(Some(true));
        }
        progress.send(0).map_err(interrupted)?;
        let clean = location::relocate(&paths, picked, password, setup, |n| {
            progress.send(n).map_err(interrupted)
        })?;
        Ok(Some(clean))
    })
    .await
    .map_err(interrupted)?
}

#[tauri::command]
pub fn vault_lock(window: tauri::WebviewWindow, vault: State<'_, PrivatePlayer>) {
    vault.revoke(false);
    if window.label() == "main" {
        let _ = window.set_content_protected(false);
    }
}
#[tauri::command]
pub async fn vault_exists(player: State<'_, Player>) -> AppResult<bool> {
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || vault::initialized(&location::current(&paths)?))
        .await
        .map_err(interrupted)?
}
#[tauri::command]
pub async fn vault_unlock(
    window: tauri::WebviewWindow,
    vault: State<'_, PrivatePlayer>,
    player: State<'_, Player>,
    password: String,
    setup: bool,
) -> AppResult<String> {
    let password = Zeroizing::new(password);
    if window.label() != "main" || !window.is_focused().unwrap_or(false) {
        return Err(locked());
    }
    let permit = vault.writing()?;
    let root = location::current(&player.paths)?;
    let generation = {
        let mut state = vault.0.lock().unwrap();
        if state.authenticating {
            return Err(AppError::busy("正在验证密码"));
        }
        state.authenticating = true;
        state.session = None;
        state.generation
    };
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        vault::authenticate(&root, password, setup)
    })
    .await;
    let mut state = vault.0.lock().unwrap();
    state.authenticating = false;
    let (key, fingerprint) = result.map_err(interrupted)??;
    if state.generation != generation {
        return Err(locked());
    }
    let ticket = token();
    state.session = Some(Session {
        ticket: ticket.clone(),
        key: Arc::new(key),
        fingerprint,
        seen: Instant::now(),
        picking: false,
        selected: None,
        files: vec![],
        review: None,
        pending: None,
        active: None,
    });
    drop(state);
    let _ = window.set_content_protected(true);
    Ok(ticket)
}

#[tauri::command]
pub async fn vault_manage(
    vault: State<'_, PrivatePlayer>,
    player: State<'_, Player>,
    ticket: String,
    password: String,
    new_password: Option<String>,
    remove_id: Option<String>,
) -> AppResult<()> {
    let permit = vault.writing()?;
    let password = Zeroizing::new(password);
    let new_password = new_password.map(Zeroizing::new);
    let root = location::current(&player.paths)?;
    let stamp = vault.access(&ticket, |s| Ok(s.fingerprint))?;
    let handle = vault.inner().clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let (key, valid) = vault::authenticate(&root, password, false)?;
        if valid != stamp {
            return Err(locked());
        }
        handle.access(&ticket, |s| {
            if s.active.is_some() || s.picking || s.fingerprint != stamp {
                return Err(locked());
            }
            match (new_password, remove_id) {
                (Some(new), None) => {
                    s.fingerprint = vault::change_password(&root, stamp, &key, new)?;
                }
                (None, Some(id)) => Movie::open(&root, &id, &key)?.delete()?,
                _ => return Err(locked()),
            }
            Ok(())
        })
    })
    .await
    .map_err(interrupted)?
}

#[tauri::command]
pub async fn vault_pick(
    app: AppHandle,
    vault: State<'_, PrivatePlayer>,
    ticket: String,
    player: State<'_, Player>,
) -> AppResult<Option<Value>> {
    vault.access(&ticket, |s| {
        if s.active.is_some() || s.picking {
            return Err(locked());
        }
        s.files.clear();
        s.review = None;
        s.selected = None;
        s.picking = true;
        Ok(())
    })?;
    let extensions: Vec<&str> =
        serde_json::from_str(include_str!("../../src/learning/video-extensions.json"))?;
    let picked = app
        .dialog()
        .file()
        .add_filter("本地视频", &extensions)
        .blocking_pick_file();
    vault.access(&ticket, |s| {
        s.picking = false;
        Ok(())
    })?;
    let Some(file) = picked else { return Ok(None) };
    let path = file
        .into_path()
        .map_err(|_| AppError::invalid("请选择本机视频"))?;
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    if !extensions.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
        return Err(AppError::invalid("请选择支持的本地视频文件"));
    }
    let paths = player.paths.clone();
    let (source, files, position) = tokio::task::spawn_blocking(move || {
        let source = Source::new(&paths, &path, None)?;
        let files = subtitles::discover(source.path())?;
        let position = crate::transcript_cache::playback_id(source.path())?;
        Ok::<_, AppError>((source, files, position))
    })
    .await
    .map_err(interrupted)??;
    vault.access(&ticket, |s| {
        let result = json!({
            "name": source.path().file_name().unwrap_or_default().to_string_lossy(),
            "positionKey": position,
            "subtitles": files.iter().map(subtitles::External::info).collect::<Vec<_>>()
        });
        s.files = files;
        s.selected = Some(source);
        Ok(Some(result))
    })
}

#[tauri::command]
pub fn vault_clear_selection(vault: State<'_, PrivatePlayer>, ticket: String) -> AppResult<()> {
    vault.access(&ticket, |s| {
        s.selected = None;
        s.files.clear();
        s.review = None;
        Ok(())
    })
}

#[tauri::command]
pub async fn vault_pick_subtitles(
    app: AppHandle,
    player: State<'_, Player>,
    vault: State<'_, PrivatePlayer>,
    ticket: String,
) -> AppResult<Option<Value>> {
    vault.access(&ticket, |s| {
        if s.active.is_some() || s.picking {
            return Err(locked());
        }
        s.picking = true;
        Ok(())
    })?;
    let selected = app
        .dialog()
        .file()
        .add_filter("字幕", subtitles::TYPES)
        .blocking_pick_files();
    vault.access(&ticket, |s| {
        s.picking = false;
        Ok(())
    })?;
    let Some(picked) = selected else {
        return Ok(None);
    };
    let paths = player.paths.clone();
    let files = tokio::task::spawn_blocking(move || {
        let roots = Roots::load(&paths)?;
        let data = paths.data.canonicalize()?;
        let mut chosen = vec![];
        for entry in picked {
            let path = entry
                .into_path()
                .map_err(|_| AppError::invalid("请选择本机字幕"))?;
            let absolute = path.canonicalize()?;
            if absolute.starts_with(&data)
                || absolute.starts_with(location::current(&paths)?.canonicalize()?)
                || roots.folder(&absolute).is_some()
            {
                return Err(AppError::invalid("请勿选择应用数据目录中的文件"));
            }
            chosen.push(path);
        }
        subtitles::files(chosen)
    })
    .await
    .map_err(interrupted)??;
    vault.access(&ticket, |s| {
        let info = files
            .iter()
            .map(subtitles::External::info)
            .collect::<Vec<_>>();
        s.files = files;
        s.review = None;
        Ok(Some(json!(info)))
    })
}

// Review text comes from native file handles, not from the webview. The Vue
// parser must accept every selected track before it requests a move.
#[tauri::command]
pub async fn vault_review_subtitles(
    player: State<'_, Player>,
    vault: State<'_, PrivatePlayer>,
    ticket: String,
    ids: Vec<String>,
) -> AppResult<Value> {
    let files = vault.access(&ticket, |s| {
        if s.active.is_some() || s.picking || ids.is_empty() {
            return Err(locked());
        }
        s.review = None;
        subtitles::selected(std::mem::take(&mut s.files), ids)
    })?;
    let program = subtitles::needs_ffmpeg(&files)
        .then(|| crate::vault_transcode::program(&player.engine.program, &player.paths))
        .transpose()?;
    let current = ticket.clone();
    let state = vault.inner().clone();
    let (files, tracks) = tokio::task::spawn_blocking(move || {
        let tracks = subtitles::external_tracks(&files, program.as_deref(), || {
            state.access(&current, |_| Ok(()))
        })?;
        Ok::<_, AppError>((files, tracks))
    })
    .await
    .map_err(interrupted)??;
    vault.access(&ticket, |s| {
        let id = token();
        let info =
            json!({"id":id,"tracks":tracks.iter().map(|t|t.text.as_str()).collect::<Vec<_>>()});
        s.review = Some(Review { id, files, tracks });
        Ok(info)
    })
}

#[tauri::command]
pub async fn vault_attach(
    player: State<'_, Player>,
    vault: State<'_, PrivatePlayer>,
    ticket: String,
    id: String,
    review: String,
) -> AppResult<bool> {
    let permit = vault.writing()?;
    let root = location::current(&player.paths)?;
    let state = vault.inner().clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        state.access(&ticket, |s| {
            if s.active.is_some() || s.picking {
                return Err(locked());
            }
            let batch = s
                .review
                .take()
                .filter(|r| r.id == review)
                .ok_or_else(locked)?;
            let movie = Movie::open(&root, &id, &s.key)?;
            movie.attach(&s.key, s.fingerprint, batch.files, batch.tracks)
        })
    })
    .await
    .map_err(interrupted)?
}

#[tauri::command]
pub async fn vault_stage(
    vault: State<'_, PrivatePlayer>,
    player: State<'_, Player>,
    ticket: String,
    library: Option<String>,
    preferences: Value,
    transcode: bool,
    retry: Option<String>,
    review: Option<String>,
    progress: Channel<u32>,
) -> AppResult<String> {
    let permit = vault.writing()?;
    let (master, selected, previous, batch) = vault.access(&ticket, |s| {
        if s.picking {
            return Err(locked());
        }
        let previous = match (retry, &s.active) {
            (Some(token), Some((id, _))) if transcode && token == *id && s.pending.is_some() => {
                s.active = None;
                s.pending.take()
            }
            (None, None) => None,
            _ => return Err(locked()),
        };
        let batch = match review {
            Some(id) if previous.is_none() => {
                Some(s.review.take().filter(|r| r.id == id).ok_or_else(locked)?)
            }
            _ => None,
        };
        s.files.clear();
        s.review = None;
        Ok((s.key.clone(), s.selected.take(), previous, batch))
    })?;
    let paths = player.paths.clone();
    // Retry only the previously authorized source, retaining its original
    // identity even if the path was replaced while the WebView was probing.
    let mut src = if let Some(pending) = previous {
        pending.retry_source()?
    } else if let Some(id) = &library {
        let path = Roots::load(&paths)?.open(id)?.path;
        Source::new(&paths, &path, Some(id))?
    } else {
        selected.ok_or_else(locked)?
    };
    if let Some(batch) = batch {
        src.attachments = batch.files;
        src.tracks = batch.tracks;
    }
    if player.in_use(src.path()) {
        return Err(AppError::busy("请先结束该视频的任务"));
    }
    let ffmpeg = transcode
        .then(|| crate::vault_transcode::program(&player.engine.program, &paths))
        .transpose()?;
    let handle = vault.inner().clone();
    let current = ticket.clone();
    let pending = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        vault::stage(
            &location::current(&paths)?,
            src,
            &master,
            preferences,
            ffmpeg.as_deref(),
            |n| {
                handle.access(&current, |_| Ok(()))?;
                progress.send(n).map_err(interrupted)
            },
        )
    })
    .await
    .map_err(interrupted)??;
    vault.access(&ticket, |s| {
        let route = token();
        s.active = Some((route.clone(), Playback::new(pending.movie.clone(), false)));
        s.pending = Some(pending);
        Ok(route)
    })
}

#[tauri::command]
pub async fn vault_finish(
    vault: State<'_, PrivatePlayer>,
    player: State<'_, Player>,
    ticket: String,
    route: String,
    commit: bool,
    progress: Channel<u32>,
) -> AppResult<bool> {
    let permit = vault.writing()?;
    let root = location::current(&player.paths)?;
    let (pending, fingerprint) = vault.access(&ticket, |s| {
        if !s.active.as_ref().is_some_and(|(id, _)| id == &route) {
            return Err(locked());
        }
        s.active = None;
        Ok((s.pending.take().ok_or_else(locked)?, s.fingerprint))
    })?;
    if !commit {
        return Ok(false);
    }
    let handle = vault.inner().clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        pending.commit(&root, fingerprint, |n| {
            handle.access(&ticket, |_| Ok(()))?;
            progress.send(n).map_err(interrupted)
        })
    })
    .await
    .map_err(interrupted)?
}

#[tauri::command]
pub async fn vault_list(
    vault: State<'_, PrivatePlayer>,
    player: State<'_, Player>,
    ticket: String,
) -> AppResult<Value> {
    let master = vault.access(&ticket, |s| Ok(s.key.clone()))?;
    let root = location::current(&player.paths)?;
    let list = tokio::task::spawn_blocking(move || vault::list(&root, &master))
        .await
        .map_err(interrupted)??;
    vault.access(&ticket, |_| Ok(list))
}
#[tauri::command]
pub async fn vault_play(
    vault: State<'_, PrivatePlayer>,
    player: State<'_, Player>,
    ticket: String,
    id: String,
) -> AppResult<Value> {
    let master = vault.access(&ticket, |s| {
        if s.pending.is_some() || s.picking {
            Err(locked())
        } else {
            Ok(s.key.clone())
        }
    })?;
    let root = location::current(&player.paths)?;
    let (movie, position, records) = tokio::task::spawn_blocking(move || {
        let movie = Movie::open(&root, &id, &master)?;
        let position = movie.position(&master).unwrap_or_default();
        let records = movie.captions(&master)?;
        Ok::<_, AppError>((movie, position, records))
    })
    .await
    .map_err(interrupted)??;
    vault.access(&ticket, |s| {
        let route = token();
        let data =
            json!({"route":route,"position":position,"records":records,"track":movie.meta.track,"convertedSeconds":movie.meta.converted_seconds});
        s.active = Some((route, Playback::new(Arc::new(movie), true)));
        Ok(data)
    })
}
#[tauri::command]
pub async fn vault_position(
    vault: State<'_, PrivatePlayer>,
    ticket: String,
    route: String,
    time: f64,
    close: bool,
) -> AppResult<()> {
    let permit = vault.writing()?;
    let save = vault.access(&ticket, |s| {
        let (_, playback) = s
            .active
            .as_ref()
            .filter(|(r, _)| r == &route && s.pending.is_none())
            .ok_or_else(locked)?;
        let save = playback
            .movie()?
            .prepare_progress(&s.key, s.fingerprint, time);
        if close {
            s.active = None
        }
        save
    })?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        save()
    })
    .await
    .map_err(interrupted)?
}

pub fn serve<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let vault = context
        .app_handle()
        .state::<PrivatePlayer>()
        .inner()
        .clone();
    let route = request.uri().path().trim_start_matches('/').to_owned();
    let allowed = context.webview_label() == "main" && request.uri().query().is_none();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(reader) = allowed.then(|| vault.resolve(&route)).flatten() {
            let authorized = || {
                vault
                    .resolve(&route)
                    .is_some_and(|active| Arc::ptr_eq(&active, &reader))
            };
            if let Ok((response, ahead)) = reader.request(&request, authorized) {
                responder.respond(response);
                if let Some(plan) = ahead {
                    reader.prefetch(plan);
                }
                return;
            }
        }
        responder.respond(Response::builder().status(403).body(Vec::new()).unwrap());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_excludes_pending_writes_and_new_sessions() {
        let player = PrivatePlayer::default();
        let save = player.writing().unwrap();
        player.revoke(false);
        assert!(player.moving().is_err());
        drop(save);
        let moving = player.moving().unwrap();
        assert!(player.writing().is_err());
        assert!(player.moving().is_err());
        drop(moving);
        assert!(player.writing().is_ok());
    }

    #[test]
    fn lock_and_expiry_revoke_private_routes_and_tickets() {
        let tmp = tempfile::tempdir().unwrap();
        let paths =
            crate::paths::AppPaths::new(tmp.path().join("data"), tmp.path().join("runtime"));
        let dir = vault::root(&paths);
        std::fs::create_dir_all(&dir).unwrap();
        let source = tmp.path().join("sample.mp4");
        std::fs::write(&source, b"sample").unwrap();
        let master = Arc::new(Zeroizing::new([42; 32]));
        let pending = vault::stage(
            &dir,
            Source::new(&paths, &source, None).unwrap(),
            &master,
            json!({}),
            None,
            |_| Ok(()),
        )
        .unwrap();
        let player = PrivatePlayer::default();
        let ticket = token();
        let route = token();
        player.0.lock().unwrap().session = Some(Session {
            ticket: ticket.clone(),
            key: master,
            fingerprint: [0; 32],
            seen: Instant::now(),
            picking: false,
            selected: None,
            files: vec![],
            review: None,
            active: Some((route.clone(), Playback::new(pending.movie.clone(), false))),
            pending: Some(pending),
        });
        assert!(player.moving().is_err());
        assert!(player.access("wrong", |_| Ok(())).is_err());
        assert!(player.resolve("not-the-route").is_none());
        let request = hyper::Request::get("/video").body(vec![]).unwrap();
        let previous = player.resolve(&route).unwrap();
        assert_eq!(
            previous.request(&request, || true).unwrap().0.body(),
            b"sample"
        );
        let next_route = token();
        player
            .access(&ticket, |s| {
                let movie = s.pending.as_ref().unwrap().movie.clone();
                s.active = Some((next_route.clone(), Playback::new(movie, false)));
                Ok(())
            })
            .unwrap();
        assert!(player.resolve(&route).is_none());
        assert!(previous.request(&request, || true).is_err());
        let route = next_route;
        let worker = player.resolve(&route).unwrap();
        assert_eq!(
            worker.request(&request, || true).unwrap().0.body(),
            b"sample"
        );
        player.0.lock().unwrap().session.as_mut().unwrap().seen = Instant::now() - IDLE;
        assert!(player.resolve(&route).is_none());
        assert!(player.access(&ticket, |_| Ok(())).is_err());
        player.0.lock().unwrap().session.as_mut().unwrap().seen = Instant::now();
        assert!(player.revoke(true));
        assert!(worker.request(&request, || true).is_err());
        assert!(player.resolve(&route).is_none());
        assert!(player.access(&ticket, |_| Ok(())).is_err());
        assert!(source.exists());
    }
}
