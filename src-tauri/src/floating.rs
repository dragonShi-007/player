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

// Enumerate names only, on demand. No font files or paths cross into the WebView.
#[derive(serde::Serialize)]
pub struct LyricFont {
    family: String,
    label: String,
}

#[tauri::command]
pub async fn lyric_fonts(window: WebviewWindow) -> Result<Vec<LyricFont>, String> {
    if window.label() != LABEL {
        return Err("请从桌面歌词选择字体".into());
    }
    #[cfg(target_os = "macos")]
    {
        // AppKit font manager APIs require the main thread.
        let (tx, rx) = tokio::sync::oneshot::channel();
        window
            .run_on_main_thread(move || {
                let _ = tx.send(mac_fonts());
            })
            .map_err(|e| e.to_string())?;
        rx.await.map_err(|e| e.to_string())?
    }
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(windows_fonts)
            .await
            .map_err(|e| e.to_string())?
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    Ok(Vec::new())
}

#[cfg(target_os = "macos")]
fn mac_fonts() -> Result<Vec<LyricFont>, String> {
    let main = objc2::MainThreadMarker::new().ok_or("无法访问字体管理器")?;
    let manager = objc2_app_kit::NSFontManager::sharedFontManager(main);
    let names = manager.availableFontFamilies();
    Ok(names
        .iter()
        .map(|name| LyricFont {
            label: manager.localizedNameForFamily_face(&name, None).to_string(),
            family: name.to_string(),
        })
        .collect())
}

#[cfg(windows)]
fn windows_fonts() -> Result<Vec<LyricFont>, String> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory, IDWriteLocalizedStrings, DWRITE_FACTORY_TYPE_SHARED,
    };

    fn name(names: &IDWriteLocalizedStrings, locale: PCWSTR) -> Option<String> {
        let mut index = 0;
        let mut exists = windows::core::BOOL::default();
        // Callers pass null-terminated locale literals. DirectWrite lengths
        // exclude the trailing NUL, while GetString requires space for it.
        unsafe {
            names.FindLocaleName(locale, &mut index, &mut exists).ok()?;
            if !exists.as_bool() {
                index = 0;
            }
            let len = names.GetStringLength(index).ok()? as usize;
            let mut buf = vec![0; len + 1];
            names.GetString(index, &mut buf).ok()?;
            String::from_utf16(&buf[..len]).ok()
        }
    }

    // Use the installed collection only and skip individual broken faces.
    unsafe {
        let factory: IDWriteFactory =
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).map_err(|e| e.to_string())?;
        let mut collection = None;
        factory
            .GetSystemFontCollection(&mut collection, true)
            .map_err(|e| e.to_string())?;
        let collection = collection.ok_or("无法读取本机字体")?;
        Ok((0..collection.GetFontFamilyCount())
            .filter_map(|i| {
                let names = collection.GetFontFamily(i).ok()?.GetFamilyNames().ok()?;
                let family = name(&names, w!("en-us"))?;
                let label = name(&names, w!("zh-cn")).unwrap_or_else(|| family.clone());
                Some(LyricFont { family, label })
            })
            .collect())
    }
}
