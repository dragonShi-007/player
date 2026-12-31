mod maintenance;
mod data;
mod decoder;
mod error;
mod floating;
mod inference;
mod lesson;
mod lyrics;
mod media;
mod mpv;
#[cfg(any(windows,target_os="macos"))]
mod mpv_surface;
mod music;
mod music_tags;
mod now_playing;
mod ollama;
mod paths;
mod playback;
mod player;
mod setup;
mod store;
mod transcript_cache;
mod tray;
mod private_player;
mod vault;
mod video_library;
mod video_poster;
mod video_stream;
mod worker;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-bundled-audio")) {
        if let Err(error) = media::check_bundled_audio() {
            eprintln!("libmpv 自检失败：{error}");
            std::process::exit(1);
        }
        return;
    }
    tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol("preview", playback::serve_preview)
        .register_asynchronous_uri_scheme_protocol("vault", private_player::serve)
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .on_window_event(tray::window_event)
        .setup(|app| {
            let paths = paths::AppPaths::new(
                app.path().app_local_data_dir()?,
                app.path().resource_dir()?.join("runtime"),
            );
            std::fs::create_dir_all(paths.music())?;
            app.asset_protocol_scope().allow_directory(paths.music(), true)?;
            app.manage(media::NativePlayer::new(paths.ffmpeg()));
            if let Err(error) = tray::install(app.handle(), paths.data.join("tray.json")) {
                eprintln!("系统托盘不可用，保留普通窗口行为。{error}");
            }
            private_player::install(app.handle());
            maintenance::start(paths.data.clone());
            app.manage(player::Player::new(paths));
            app.manage(playback::Playback::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            maintenance::maintenance_status,
            maintenance::frontend_error,
            maintenance::diagnostics,
            maintenance::install_engine,
            private_player::library_storage,
            private_player::open_library_folder,
            private_player::vault_relocate,
            private_player::vault_exists,
            private_player::vault_unlock,
            private_player::vault_lock,
            private_player::vault_list,
            private_player::vault_poster,
            private_player::vault_manage,
            private_player::vault_restore,
            private_player::vault_stage,
            private_player::vault_finish,
            private_player::vault_play,
            private_player::vault_position,
            tray::sync_tray,
            now_playing::sync_now_playing,
            floating::floating_lyrics,
            floating::lyric_fonts,
            private_player::native::vault_mpv_open,
            private_player::native::vault_mpv_control,
            private_player::native::vault_mpv_frame,
            private_player::native::vault_mpv_close,
            playback::native::mpv_available,
            playback::native::mpv_open,
            playback::native::mpv_control,
            playback::native::mpv_frame,
            playback::native::mpv_close,
            playback::open_video_source,
            playback::commit_video,
            playback::read_mkv,
            playback::list_videos,
            playback::video_frame,
            playback::save_video_frame,
            playback::video_poster,
            playback::search_video_text,
            playback::video_destination,
            playback::select_video_destination,
            playback::manage_video,
            playback::select_video_folder,
            playback::cancel_import,
            playback::reveal_video,
            playback::save_video_position,
            player::save_video_subtitle,
            playback::prepare_playback,
            playback::release_playback,
            playback::video_details,
            decoder::video_decoder,
            playback::embedded_subtitles,
            media::open_local_audio,
            media::audio_cover,
            media::mixer::prime_audio,
            media::mixer::audio_equalizer,
            media::mixer::measure_audio_gain,
            media::audio_play,
            media::audio_pause,
            media::audio_seek,
            media::audio_set_volume,
            media::output::audio_devices,
            media::output::select_audio_device,
            media::audio_status,
            media::audio_stop,
            media::start_audio_visualizer,
            media::stop_audio_visualizer,
            player::read_subtitle,
            player::save_subtitle,
            player::find_audio_lyrics,
            player::list_music,
            player::backup_data,
            player::restore_data,
            player::finish_restore,
            player::inspect_data,
            music_tags::music_tags,
            player::import_music,
            player::music_deletion_files,
            player::remove_music,
            player::model_options,
            player::set_mlx_model,
            setup::install_models,
            setup::remove_model,
            setup::cancel_install,
            player::analyze_sentence,
            player::generate_subtitles,
            player::generate_lyrics,
            player::cached_transcript,
            player::clear_transcript_cache,
            player::playback_load,
            player::cancel_generation,
            player::discard_task,
            player::notify_task,
        ])
        .build(tauri::generate_context!())
        .expect("启动失败")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if matches!(&event, tauri::RunEvent::Reopen { .. }) {
                tray::show(app);
            }
            if matches!(&event, tauri::RunEvent::WindowEvent {
                label, event: tauri::WindowEvent::Destroyed, ..
            } if label == "main") {
                if let Some(lyrics) = app.get_webview_window("lyrics") {
                    let _ = lyrics.destroy();
                }
            }
            if matches!(event, tauri::RunEvent::Exit) {
                maintenance::stop(&app.state::<player::Player>().paths.data);
                now_playing::clear();
                app.state::<player::Player>().stop_generation();
                app.state::<playback::Playback>().clear();
                app.state::<media::NativePlayer>().stop_visualizer();
            }
        });
}
