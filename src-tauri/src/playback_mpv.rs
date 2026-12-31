//! Native video is scoped to an existing ordinary playback session. Neither
//! vault routes nor caller-provided paths are accepted here.
use super::*;
use crate::mpv::{Action, Decoder};
use std::time::Duration;

pub(super) struct Native {
    id: String,
    decoder: Option<Arc<Decoder>>,
}

impl Drop for Native {
    fn drop(&mut self) {
        // In-flight status/seek calls can temporarily keep the decoder alive.
        if let Some(client) = &self.decoder {
            client.revoke_output();
        }
    }
}

impl Playback {
    fn native_decoder(&self, source: &str, id: &str) -> AppResult<Arc<Decoder>> {
        self.0
            .lock()
            .unwrap()
            .get(source)
            .and_then(|s| s.native.as_ref())
            .filter(|n| n.id == id)
            .and_then(|n| n.decoder.clone())
            .ok_or_else(|| AppError::busy("原生播放已结束"))
    }
    fn close_native(&self, source: &str, id: &str) {
        let mut sessions = self.0.lock().unwrap();
        if let Some(session) = sessions.get_mut(source) {
            if session.native.as_ref().is_some_and(|n| n.id == id) {
                let old = session.native.take();
                drop(sessions);
                drop(old);
            }
        }
    }
}

#[tauri::command]
pub async fn mpv_available() -> bool {
    tokio::task::spawn_blocking(crate::mpv::available)
        .await
        .unwrap_or(false)
}

#[tauri::command]
pub async fn mpv_open(
    playback: State<'_, Playback>,
    source_url: String,
    track: usize,
    window: tauri::WebviewWindow,
    native_output: Option<bool>,
) -> AppResult<Value> {
    let id = uuid::Uuid::new_v4().to_string();
    let path = {
        let mut sessions = playback.0.lock().unwrap();
        let s = sessions
            .get_mut(&source_url)
            .filter(|s| s.native.is_none() && s.pending.is_none() && s.preview.is_none())
            .ok_or_else(|| AppError::busy("当前播放会话不可用"))?;
        let path = s
            .item
            .as_ref()
            .filter(|i| !i.requires_remux())
            .ok_or_else(|| AppError::busy("仅普通库原片支持原生播放"))?
            .path
            .clone();
        s.native = Some(Native {
            id: id.clone(),
            decoder: None,
        });
        path
    };
    let job = tokio::task::spawn_blocking(move || {
        #[cfg(any(windows, target_os = "macos"))]
        if native_output == Some(true) && window.label() == "main" {
            if let Ok(result) = Decoder::display(&path, track, window) {
                return Ok(result);
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = (window, native_output);
        Decoder::open(&path, track)
    });
    let result = match tokio::time::timeout(Duration::from_secs(18), job).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(AppError::internal("原生解码启动中断")),
        Err(_) => Err(AppError::unavailable("原生解码启动超时")),
    };
    let (decoder, mut info) = match result {
        Ok(result) => result,
        Err(error) => {
            playback.close_native(&source_url, &id);
            return Err(error);
        }
    };
    let mut sessions = playback.0.lock().unwrap();
    let slot = sessions
        .get_mut(&source_url)
        .and_then(|s| s.native.as_mut())
        .filter(|n| n.id == id)
        .ok_or_else(|| AppError::busy("视频已切换"))?;
    slot.decoder = Some(Arc::new(decoder));
    info["id"] = json!(id);
    Ok(info)
}

#[tauri::command]
pub async fn mpv_control(
    playback: State<'_, Playback>,
    source_url: String,
    id: String,
    action: Action,
) -> AppResult<Value> {
    let decoder = playback.native_decoder(&source_url, &id)?;
    let job = tokio::task::spawn_blocking(move || decoder.control(action));
    tokio::time::timeout(Duration::from_secs(5), job)
        .await
        .map_err(|_| AppError::unavailable("原生播放响应超时"))?
        .map_err(|_| AppError::internal("原生播放已中断"))?
}
#[tauri::command]
pub async fn mpv_frame(
    playback: State<'_, Playback>,
    source_url: String,
    id: String,
    width: u32,
    height: u32,
    force: bool,
) -> AppResult<tauri::ipc::Response> {
    let decoder = playback.native_decoder(&source_url, &id)?;
    let frame = decoder.frame(width, height, force).await?;
    Ok(tauri::ipc::Response::new(frame))
}
#[tauri::command]
pub fn mpv_close(playback: State<'_, Playback>, source_url: String, id: String) {
    playback.close_native(&source_url, &id)
}
