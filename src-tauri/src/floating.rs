//! Separate from the main WebView so minimizing it does not hide the lyrics.
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

const LABEL: &str = "lyrics";

#[tauri::command]
pub async fn floating_lyrics(window: WebviewWindow, action: String) -> Result<(), String> {
    if window.label() != "main" {
        return Err("请从主播放器管理桌面歌词".into());
    }
    let app = window.app_handle();
    let existing = app.get_webview_window(LABEL);
    match (action.as_str(), existing) {
        ("open", None) => {
            let overlay =
                WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
                    .title("桌面歌词")
                    .inner_size(820., 180.)
                    .min_inner_size(360., 124.)
                    .decorations(false)
                    .transparent(true)
                    .shadow(false)
                    .always_on_top(true)
                    .visible_on_all_workspaces(true)
                    .skip_taskbar(true)
                    .resizable(true)
                    .focused(false)
                    .visible(false)
                    .disable_drag_drop_handler()
                    .build()
                    .map_err(|e| format!("无法创建桌面歌词窗口，{e}"))?;
            let app = app.clone();
            overlay.on_window_event(move |event| {
                if matches!(event, WindowEvent::Destroyed) {
                    let _ = app.emit_to("main", "lyrics-closed", ());
                }
            });
            Ok(())
        }
        ("open", Some(w)) => w.show().map_err(|e| e.to_string()),
        ("close", Some(w)) => w.destroy().map_err(|e| e.to_string()),
        ("close", None) => Ok(()),
        ("lock" | "unlock", Some(w)) => w
            .set_ignore_cursor_events(action == "lock")
            .map_err(|e| format!("无法更改歌词锁定状态，{e}")),
        _ => Err("桌面歌词窗口不可用".into()),
    }
}
