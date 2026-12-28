//! A single session follows the main player, including native LibVLC playback.
//! Keep Cocoa objects and the Windows HWND on the app event loop.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use std::cell::RefCell;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;

#[derive(Deserialize)]
pub struct Status {
    revision: u64,
    audio: bool,
    playing: bool,
    duration: f64,
    position: f64,
    rate: f64,
    metadata: Option<Metadata>,
}

#[derive(Deserialize)]
struct Metadata {
    title: String,
    artist: String,
    album: String,
    artwork: Option<String>,
}

impl Metadata {
    fn cover(&self) -> Option<Vec<u8>> {
        let data = self
            .artwork
            .as_deref()?
            .strip_prefix("data:image/jpeg;base64,")?;
        if data.len() > 256 * 1024 {
            return None;
        }
        STANDARD
            .decode(data)
            .ok()
            .filter(|b| b.starts_with(&[255, 216]))
    }
}

#[derive(Clone)]
struct Remote {
    app: AppHandle,
    revision: u64,
}

impl Remote {
    fn send(&self, action: &str, position: Option<f64>) -> bool {
        self.app
            .emit_to(
                "main",
                "system-media-action",
                serde_json::json!({
                    "revision": self.revision, "action": action, "position": position
                }),
            )
            .is_ok()
    }
}

// No native controller is needed on the non-shipping Linux development target.
#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    pub struct Session;
    impl Session {
        pub fn open(_: super::Remote, _: &super::Status) -> Result<Self, String> {
            Err("当前系统不支持原生媒体控制".into())
        }
        pub fn update(&mut self, _: &super::Status) -> Result<(), String> {
            Ok(())
        }
    }
}

thread_local! {
    static SESSION: RefCell<Option<(u64, platform::Session)>> = const { RefCell::new(None) };
}

pub fn clear() {
    SESSION.with(|slot| slot.borrow_mut().take());
}

fn apply(app: AppHandle, status: Option<Status>) -> Result<(), String> {
    let Some(mut state) = status else {
        clear();
        return Ok(());
    };
    state.duration = state.duration.clamp(0., 1_000_000_000.);
    state.position = state.position.clamp(0., state.duration);
    state.rate = state.rate.clamp(0.1, 8.);
    SESSION.with(|slot| {
        let mut active = slot.borrow_mut();
        if active.as_ref().map(|s| s.0) != Some(state.revision) {
            active.take();
            let remote = Remote {
                app,
                revision: state.revision,
            };
            let session = platform::Session::open(remote, &state).map_err(|e| e.to_string())?;
            *active = Some((state.revision, session));
        }
        active
            .as_mut()
            .unwrap()
            .1
            .update(&state)
            .map_err(|e| e.to_string())
    })
}

#[tauri::command]
pub async fn sync_now_playing(window: WebviewWindow, status: Option<Status>) -> Result<(), String> {
    if window.label() != "main" {
        return Err("只允许主播放器设置媒体信息".into());
    }
    let app = window.app_handle().clone();
    let (send, receive) = tokio::sync::oneshot::channel();
    window
        .run_on_main_thread(move || {
            let _ = send.send(apply(app, status));
        })
        .map_err(|e| e.to_string())?;
    receive.await.map_err(|e| e.to_string())?
}
