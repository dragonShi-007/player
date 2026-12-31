//! Private decoders are owned by the unlocked session. Never enter the
//! ordinary playback map or hand a vault path to libmpv.
use super::*;
use crate::mpv::{Action, Decoder};

pub(super) struct Slot {
    id: String,
    decoder: Option<Arc<Decoder>>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        // In-flight status/seek calls can temporarily keep the decoder alive.
        if let Some(client) = &self.decoder {
            client.revoke_output();
        }
    }
}

fn decoder(vault: &PrivatePlayer, ticket: &str, route: &str, id: &str) -> AppResult<Arc<Decoder>> {
    vault.access(ticket, |s| {
        if !s.active.as_ref().is_some_and(|(r, _)| r == route) {
            return Err(locked());
        }
        s.native
            .as_ref()
            .filter(|n| n.id == id)
            .and_then(|n| n.decoder.clone())
            .ok_or_else(locked)
    })
}

#[tauri::command]
pub async fn vault_mpv_open(
    vault: State<'_, PrivatePlayer>,
    ticket: String,
    source_url: String,
    track: usize,
    window: tauri::WebviewWindow,
    native_output: Option<bool>,
) -> AppResult<Value> {
    let id = token();
    let reader = vault.access(&ticket, |s| {
        let (_, owner) = s
            .active
            .as_ref()
            .filter(|(r, _)| r == &source_url && s.native.is_none())
            .ok_or_else(locked)?;
        s.native = Some(Slot {
            id: id.clone(),
            decoder: None,
        });
        Ok(owner.0.clone())
    })?;
    let job = tokio::task::spawn_blocking(move || {
        #[cfg(any(windows, target_os = "macos"))]
        if native_output == Some(true) && window.label() == "main" {
            if let Ok(result) = Decoder::private_display(reader.clone(), track, window) {
                return Ok(result);
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = (window, native_output);
        Decoder::private(reader, track)
    });
    let result = tokio::time::timeout(Duration::from_secs(18), job).await;
    vault.access(&ticket, |s| {
        let slot = s
            .native
            .as_mut()
            .filter(|n| n.id == id)
            .ok_or_else(locked)?;
        match result {
            Ok(Ok(Ok((decoder, mut info)))) => {
                slot.decoder = Some(Arc::new(decoder));
                info["id"] = json!(id);
                Ok(info)
            }
            _ => {
                s.native = None;
                Err(AppError::unavailable("无法解码此隐私视频"))
            }
        }
    })
}

#[tauri::command]
pub async fn vault_mpv_control(
    vault: State<'_, PrivatePlayer>,
    ticket: String,
    source_url: String,
    id: String,
    action: Action,
) -> AppResult<Value> {
    let client = decoder(&vault, &ticket, &source_url, &id)?;
    tokio::task::spawn_blocking(move || client.control(action))
        .await
        .map_err(interrupted)?
}

#[tauri::command]
pub async fn vault_mpv_frame(
    vault: State<'_, PrivatePlayer>,
    ticket: String,
    source_url: String,
    id: String,
    width: u32,
    height: u32,
    force: bool,
) -> AppResult<tauri::ipc::Response> {
    let client = decoder(&vault, &ticket, &source_url, &id)?;
    let mut pixels = client.frame(width, height, force).await?;
    // A lock or track switch could race the render thread.
    if decoder(&vault, &ticket, &source_url, &id).is_err() {
        use zeroize::Zeroize;
        pixels.zeroize();
        return Err(locked());
    }
    Ok(tauri::ipc::Response::new(pixels))
}

#[tauri::command]
pub fn vault_mpv_close(
    vault: State<'_, PrivatePlayer>,
    ticket: String,
    id: String,
) -> AppResult<()> {
    vault.access(&ticket, |s| {
        if s.native.as_ref().is_some_and(|n| n.id == id) {
            s.native = None;
        }
        Ok(())
    })
}
