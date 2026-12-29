//! Native menu only. The main WebView owns the playback session and queue.
use crate::store::{read_json_file, write_atomic};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, WebviewWindow, Window, WindowEvent, Wry,
};

struct Controls {
    stay: AtomicBool,
    title: MenuItem<Wry>,
    play: MenuItem<Wry>,
    previous: MenuItem<Wry>,
    next: MenuItem<Wry>,
    volume: [MenuItem<Wry>; 2],
    mute: MenuItem<Wry>,
    lyrics: MenuItem<Wry>,
    tasks: MenuItem<Wry>,
}

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn window_event(window: &Window, event: &WindowEvent) {
    if window.label() == "main" {
        match event {
            WindowEvent::Focused(false) => crate::private_player::lock_window(window.app_handle(), true),
            WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed => crate::private_player::lock_window(window.app_handle(), false),
            _ => {}
        }
    }
    if let WindowEvent::CloseRequested { api, .. } = event {
        if window.label() == "main"
            && window
                .try_state::<Controls>()
                .is_some_and(|s| s.stay.load(Ordering::Relaxed))
            && window.hide().is_ok()
        {
            api.prevent_close();
            let _ = window.emit_to("main", "tray-action", "save");
        }
    }
}

// Monochrome DaoWave mark. Use alpha cutouts so both menu bar themes work.
#[cfg(target_os = "macos")]
fn template_icon() -> tauri::image::Image<'static> {
    let mut rgba = Vec::with_capacity(36 * 36 * 4);
    for y in 0..36 {
        for x in 0..36 {
            let (dx, dy) = (x as f32 - 17.5, y as f32 - 17.5);
            let circle = 17. - dx.hypot(dy);
            let wave = (dy - 2.3 * (dx * 0.19).sin()).abs() - 1.5;
            let sun = (dx - 6.).hypot(dy + 8.) - 3.2;
            let play = (dx + 8.).min(-dx * 0.58 - (dy - 8.).abs());
            let alpha = (circle.min(wave).min(sun).min(-play) + 0.5).clamp(0., 1.);
            rgba.extend_from_slice(&[0, 0, 0, (alpha * 255.) as u8]);
        }
    }
    tauri::image::Image::new_owned(rgba, 36, 36)
}

pub fn install(app: &AppHandle, file: PathBuf) -> tauri::Result<()> {
    let stay = read_json_file(&file, 64)
        .ok()
        .flatten()
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let item =
        |id: &str, label: &str, enabled| MenuItem::with_id(app, id, label, enabled, None::<&str>);
    let controls = Controls {
        stay: AtomicBool::new(stay),
        title: item("dw-title", "DaoWave", false)?,
        play: item("dw-toggle", "播放", false)?,
        previous: item("dw-previous", "上一首", false)?,
        next: item("dw-next", "下一首", false)?,
        volume: [
            item("dw-quieter", "减小音量", false)?,
            item("dw-louder", "增大音量", false)?,
        ],
        mute: item("dw-mute", "静音", false)?,
        lyrics: item("dw-lyrics", "打开桌面歌词", false)?,
        tasks: item("dw-tasks", "后台任务", true)?,
    };
    let resident = CheckMenuItem::with_id(
        app,
        "dw-stay",
        "关闭窗口时驻留后台",
        true,
        stay,
        None::<&str>,
    )?;
    let menu = Menu::with_items(
        app,
        &[
            &controls.title,
            &PredefinedMenuItem::separator(app)?,
            &controls.play,
            &controls.previous,
            &controls.next,
            &controls.mute,
            &controls.volume[0],
            &controls.volume[1],
            &controls.lyrics,
            &PredefinedMenuItem::separator(app)?,
            &controls.tasks,
            &item("dw-show", "显示 DaoWave", true)?,
            &item("dw-hide", "隐藏主窗口", true)?,
            &resident,
            &PredefinedMenuItem::separator(app)?,
            &item("dw-quit", "退出 DaoWave", true)?,
        ],
    )?;
    let tray = TrayIconBuilder::with_id("daowave")
        .tooltip("DaoWave")
        .menu(&menu);
    #[cfg(target_os = "macos")]
    let tray = tray.icon_templated(template_icon());
    #[cfg(not(target_os = "macos"))]
    let tray = tray.icon(
        app.default_window_icon()
            .ok_or(tauri::Error::AssetNotFound("icon".into()))?
            .clone(),
    );
    #[cfg(windows)]
    let tray = tray
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show(tray.app_handle());
            }
        });
    tray.on_menu_event(move |app, event| {
        let Some(action) = event.id().as_ref().strip_prefix("dw-") else {
            return;
        };
        match action {
            "show" => show(app),
            "hide" => {
                crate::private_player::lock_window(app, false);
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }
            "quit" => app.exit(0),
            "stay" => {
                if let (Some(state), Ok(value)) =
                    (app.try_state::<Controls>(), resident.is_checked())
                {
                    state.stay.store(value, Ordering::Relaxed);
                    if let Err(err) = write_atomic(&file, if value { b"true" } else { b"false" }) {
                        eprintln!("无法保存托盘设置，{err}");
                    }
                }
            }
            _ => {
                if action == "tasks" {
                    show(app);
                }
                let _ = app.emit_to("main", "tray-action", action);
            }
        }
    })
    .build(app)?;
    app.manage(controls);
    Ok(())
}

#[derive(Deserialize)]
pub struct TrayStatus {
    title: String,
    ready: bool,
    audio: bool,
    playing: bool,
    muted: bool,
    floating: bool,
    locked: bool,
    tasks: usize,
}

#[tauri::command]
pub fn sync_tray(window: WebviewWindow, status: TrayStatus) -> tauri::Result<()> {
    if window.label() != "main" {
        return Ok(());
    }
    let Some(menu) = window.try_state::<Controls>() else {
        return Ok(());
    };
    let title: String = status
        .title
        .chars()
        .filter(|c| !c.is_control())
        .take(54)
        .collect();
    menu.title.set_text(if title.is_empty() {
        "DaoWave".into()
    } else {
        title.replace('&', "&&")
    })?;
    menu.play
        .set_text(if status.playing { "暂停" } else { "播放" })?;
    menu.mute.set_text(if status.muted {
        "取消静音"
    } else {
        "静音"
    })?;
    for item in [&menu.play, &menu.mute, &menu.volume[0], &menu.volume[1]] {
        item.set_enabled(status.ready)?;
    }
    menu.previous.set_enabled(status.audio)?;
    menu.next.set_enabled(status.audio)?;
    menu.lyrics.set_enabled(status.audio)?;
    menu.lyrics.set_text(if status.locked {
        "解锁桌面歌词"
    } else if status.floating {
        "关闭桌面歌词"
    } else {
        "打开桌面歌词"
    })?;
    menu.tasks.set_text(if status.tasks == 0 {
        "后台任务".into()
    } else {
        format!("后台任务 ({})", status.tasks)
    })?;
    Ok(())
}
