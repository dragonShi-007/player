use crate::{
    error::{AppError, AppResult},
    player::Player,
    vault::{self, locked, Key, Movie, Pending, Source},
    video_library::Roots,
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{
    http::{Request, Response},
    ipc::Channel,
    AppHandle, Emitter, Manager, Runtime, State, UriSchemeContext, UriSchemeResponder,
};
use tauri_plugin_dialog::DialogExt;
use zeroize::Zeroizing;

struct Session {
    ticket: String,
    key: Arc<Key>,
    fingerprint: [u8; 32],
    seen: Instant,
    picking: bool,
    selected: Option<PathBuf>,
    pending: Option<Pending>,
    active: Option<(String, Arc<Movie>)>,
}
#[derive(Default)]
struct Inner {
    generation: u64,
    session: Option<Session>,
    authenticating: bool,
}
#[derive(Default, Clone)]
pub struct PrivatePlayer(Arc<Mutex<Inner>>);
fn token() -> String {
    uuid::Uuid::new_v4().to_string()
}
fn interrupted<T>(_: T) -> AppError {
    AppError::internal("隐私库操作中断")
}
const IDLE: Duration = Duration::from_secs(300);

impl PrivatePlayer {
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
    fn resolve(&self, route: &str) -> Option<Arc<Movie>> {
        let mut state = self.0.lock().unwrap();
        let s = state.session.as_mut().filter(|s| s.seen.elapsed() < IDLE)?;
        let (id, movie) = s.active.as_ref()?;
        if id != route {
            return None;
        }
        s.seen = Instant::now();
        Some(movie.clone())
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
pub fn vault_lock(window: tauri::WebviewWindow, vault: State<'_, PrivatePlayer>) {
    vault.revoke(false);
    if window.label() == "main" {
        let _ = window.set_content_protected(false);
    }
}
#[tauri::command]
pub fn vault_exists(player: State<'_, Player>) -> AppResult<bool> {
    vault::initialized(&vault::root(&player.paths))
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
    let generation = {
        let mut state = vault.0.lock().unwrap();
        if state.authenticating {
            return Err(AppError::busy("正在验证密码"));
        }
        state.authenticating = true;
        state.session = None;
        state.generation
    };
    let root = vault::root(&player.paths);
    let result =
        tokio::task::spawn_blocking(move || vault::authenticate(&root, password, setup)).await;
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
    let password = Zeroizing::new(password);
    let new_password = new_password.map(Zeroizing::new);
    let root = vault::root(&player.paths);
    let stamp = vault.access(&ticket, |s| Ok(s.fingerprint))?;
    let handle = vault.inner().clone();
    tokio::task::spawn_blocking(move || {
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
) -> AppResult<Option<String>> {
    vault.access(&ticket, |s| {
        if s.active.is_some() || s.picking {
            return Err(locked());
        }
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
        let Some(file) = picked else { return Ok(None) };
        let path = file
            .into_path()
            .map_err(|_| AppError::invalid("请选择本机视频"))?;
        let name = path
            .file_name()
            .ok_or_else(locked)?
            .to_string_lossy()
            .into_owned();
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if !extensions.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
            return Err(AppError::invalid("请选择支持的本地视频文件"));
        }
        s.selected = Some(path);
        Ok(Some(name))
    })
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
    progress: Channel<u32>,
) -> AppResult<String> {
    let (master, selected, previous) = vault.access(&ticket, |s| {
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
        Ok((s.key.clone(), s.selected.take(), previous))
    })?;
    let paths = player.paths.clone();
    // Retry only the previously authorized source, retaining its original
    // identity even if the path was replaced while the WebView was probing.
    let src = if let Some(pending) = previous {
        pending.retry_source()?
    } else {
        let path = if let Some(id) = &library {
            Roots::load(&paths)?.open(id)?.path
        } else {
            selected.ok_or_else(locked)?
        };
        Source::new(&paths, &path, library.as_deref())?
    };
    if player.in_use(src.path()) {
        return Err(AppError::busy("请先结束该视频的任务"));
    }
    let ffmpeg = transcode
        .then(|| crate::vault_transcode::program(&player.engine.program, &paths))
        .transpose()?;
    let handle = vault.inner().clone();
    let current = ticket.clone();
    let pending = tokio::task::spawn_blocking(move || {
        vault::stage(
            &vault::root(&paths),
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
        s.active = Some((route.clone(), pending.movie.clone()));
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
    let root = vault::root(&player.paths);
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
    let root = vault::root(&player.paths);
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
    let root = vault::root(&player.paths);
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
        s.active = Some((route, Arc::new(movie)));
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
    let (movie, master) = vault.access(&ticket, |s| {
        let (_, movie) = s
            .active
            .as_ref()
            .filter(|(r, _)| r == &route && s.pending.is_none())
            .ok_or_else(locked)?;
        let pair = (movie.clone(), s.key.clone());
        if close {
            s.active = None
        }
        Ok(pair)
    })?;
    tokio::task::spawn_blocking(move || movie.save(&master, time))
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
        let result = (|| {
            if !allowed {
                return None;
            }
            let movie = vault.resolve(&route)?;
            let res = vault::response(&movie, &request).ok()?;
            vault
                .resolve(&route)
                .filter(|active| Arc::ptr_eq(active, &movie))?;
            Some(res)
        })();
        responder.respond(
            result.unwrap_or_else(|| Response::builder().status(403).body(Vec::new()).unwrap()),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
            active: Some((route.clone(), pending.movie.clone())),
            pending: Some(pending),
        });
        assert!(player.access("wrong", |_| Ok(())).is_err());
        assert!(player.resolve("not-the-route").is_none());
        assert!(player.resolve(&route).is_some());
        player.0.lock().unwrap().session.as_mut().unwrap().seen = Instant::now() - IDLE;
        assert!(player.resolve(&route).is_none());
        assert!(player.access(&ticket, |_| Ok(())).is_err());
        player.0.lock().unwrap().session.as_mut().unwrap().seen = Instant::now();
        assert!(player.revoke(true));
        assert!(player.resolve(&route).is_none());
        assert!(player.access(&ticket, |_| Ok(())).is_err());
        assert!(source.exists());
    }
}
