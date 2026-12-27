use crate::error::{AppError, AppResult};
use crate::paths::which;
use crate::player::{selected_video, Player};
use crate::worker::{self, Cancel, Outcome, WorkerEvent};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tokio::process::Command;

struct Preview {
    id: String,
    cancel: Cancel,
    _directory: Arc<tempfile::TempDir>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[derive(Default)]
pub struct Playback(Mutex<Option<Preview>>);

impl Playback {
    pub fn clear(&self) {
        self.0.lock().unwrap().take();
    }

    fn release(&self, id: &str) {
        let mut current = self.0.lock().unwrap();
        if current.as_ref().is_some_and(|preview| preview.id == id) {
            current.take();
        }
    }
}

fn playback_command(engine: &Path) -> AppResult<(PathBuf, Vec<String>)> {
    let name = engine.file_name().unwrap_or_default().to_string_lossy();
    let ffmpeg = engine.with_file_name(name.replacen("learning-engine", "ffmpeg", 1));
    if engine.is_file() && ffmpeg.is_file() {
        return Ok((
            engine.to_owned(),
            vec![
                "--portable".into(),
                "--ffmpeg".into(),
                ffmpeg.display().to_string(),
            ],
        ));
    }
    if cfg!(debug_assertions) {
        let tool = |name: &str| {
            which(name, &["/opt/homebrew/bin".into(), "/usr/local/bin".into()]).ok_or_else(|| {
                AppError::unavailable(format!("开发版缺少 {name}，请使用完整桌面版"))
            })
        };
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../worker/pipeline.py");
        return Ok((
            tool(if cfg!(windows) { "python" } else { "python3" })?,
            vec![
                script.display().to_string(),
                "--ffmpeg".into(),
                tool("ffmpeg")?.display().to_string(),
                "--ffprobe".into(),
                tool("ffprobe")?.display().to_string(),
            ],
        ));
    }
    Err(AppError::unavailable(
        "缺少兼容播放组件，请重新安装完整桌面版",
    ))
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VideoAudioTrack {
    pub index: usize,
    pub label: String,
}

#[tauri::command]
pub async fn list_video_audio_tracks(
    app: AppHandle,
    player: State<'_, Player>,
    path: PathBuf,
) -> AppResult<Vec<VideoAudioTrack>> {
    selected_video(&app, &path)?;
    let (program, mut args) = playback_command(&player.engine.program)?;
    args.extend(["--list-audio-tracks".into(), "--input".into(), path.display().to_string()]);
    let output = Command::new(program).args(args).output().await
        .map_err(|_| AppError::unavailable("无法读取视频音轨信息"))?;
    if !output.status.success() {
        return Err(AppError::invalid("无法读取此视频的音轨信息"));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|_| AppError::invalid("视频音轨信息格式无效"))
}

#[tauri::command]
pub async fn prepare_playback(
    app: AppHandle,
    player: State<'_, Player>,
    playback: State<'_, Playback>,
    path: PathBuf,
    id: String,
    force: bool,
    audio_track: Option<usize>,
    on_progress: Channel<WorkerEvent>,
) -> AppResult<PathBuf> {
    selected_video(&app, &path)?;
    let (program, mut args) = playback_command(&player.engine.program)?;
    let directory = Arc::new(tempfile::Builder::new().prefix("playback-").tempdir()?);
    let output = directory.path().join("preview.mp4");
    args.extend([
        "--playback".into(),
        "--input".into(),
        path.display().to_string(),
        "--directory".into(),
        directory.path().display().to_string(),
    ]);
    if force {
        args.push("--force-transcode".into());
    }
    if let Some(audio_track) = audio_track {
        args.extend(["--audio-track".into(), audio_track.to_string()]);
    }
    let cancel = Cancel::default();
    *playback.0.lock().unwrap() = Some(Preview {
        id: id.clone(),
        cancel: cancel.clone(),
        _directory: directory.clone(),
    });
    let result = worker::run(&program, &args, &cancel, |event| {
        let _ = on_progress.send(event);
    })
    .await;
    let ready = result.and_then(|outcome| {
        if matches!(outcome, Outcome::Cancelled) || cancel.is_cancelled() {
            return Err(AppError::busy("已取消兼容播放"));
        }
        if !output
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
        {
            return Err(AppError::invalid("没有生成可播放的视频"));
        }
        app.asset_protocol_scope()
            .allow_file(&output)
            .map_err(|_| AppError::unavailable("无法打开临时播放文件"))?;
        Ok(output)
    });
    if ready.is_err() {
        playback.release(&id);
    }
    ready
}

#[tauri::command]
pub fn release_playback(playback: State<'_, Playback>, id: String) {
    playback.release(&id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_uses_the_bundled_ffmpeg_for_the_same_target() {
        let directory = tempfile::tempdir().unwrap();
        for suffix in [
            "",
            ".exe",
            "-aarch64-apple-darwin",
            "-x86_64-pc-windows-msvc.exe",
        ] {
            let engine = directory.path().join(format!("learning-engine{suffix}"));
            let ffmpeg = directory.path().join(format!("ffmpeg{suffix}"));
            std::fs::write(&engine, b"engine").unwrap();
            std::fs::write(&ffmpeg, b"ffmpeg").unwrap();
            let (program, args) = playback_command(&engine).unwrap();
            assert_eq!(program, engine);
            assert_eq!(args, ["--portable", "--ffmpeg", ffmpeg.to_str().unwrap()]);
        }
    }

    #[test]
    fn release_only_cancels_and_removes_the_matching_preview() {
        let playback = Playback::default();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preview.mp4");
        std::fs::write(&path, b"temporary").unwrap();
        let cancel = Cancel::default();
        *playback.0.lock().unwrap() = Some(Preview {
            id: "current".into(),
            cancel: cancel.clone(),
            _directory: Arc::new(directory),
        });
        playback.release("previous");
        assert!(!cancel.is_cancelled());
        assert!(path.is_file());
        playback.release("current");
        assert!(cancel.is_cancelled());
        assert!(!path.exists());
    }
}
