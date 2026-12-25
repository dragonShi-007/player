mod error;
mod lesson;
mod ollama;
mod paths;
mod player;
mod setup;
mod store;
mod worker;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let paths = paths::AppPaths::new(
                app.path().app_local_data_dir()?,
                app.path().resource_dir()?.join("runtime"),
            );
            app.manage(player::Player::new(paths));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            player::read_subtitle,
            player::save_subtitle,
            player::model_options,
            setup::install_models,
            setup::cancel_install,
            player::analyze_sentence,
            player::generate_subtitles,
            player::cancel_generation,
        ])
        .run(tauri::generate_context!())
        .expect("启动失败");
}
