use crate::error::{AppError, AppResult};
use crate::paths::which;
use crate::player::{selected_video, Player};
use crate::worker::{self, Cancel, Outcome, WorkerEvent};
use serde::{Deserialize, Serialize};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::http::{header, Request, Response, StatusCode};
use tauri::{ipc::Channel, AppHandle, Manager, Runtime, State, UriSchemeContext, UriSchemeResponder};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const PREVIEW_FILE: &str = "preview.mp4";
// Tauri's built-in asset protocol truncates every response to 1000 KiB, which cuts the MP4 index
// of long videos and makes WebKit report no audio track.
const OPEN_ENDED_LIMIT: u64 = 8 * 1024 * 1024;
const BOUNDED_LIMIT: u64 = 64 * 1024 * 1024;

struct Preview {
    id: String,
    cancel: Cancel,
    directory: Arc<tempfile::TempDir>,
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

    fn preview_file(&self, id: &str) -> Option<PathBuf> {
        let current = self.0.lock().unwrap();
        current
            .as_ref()
            .filter(|preview| preview.id == id)
            .map(|preview| preview.directory.path().join(PREVIEW_FILE))
    }
}

enum Span {
    Part(u64, u64),
    Unsatisfiable,
}

// WebViews send a single byte range for media. A missing header is served like `bytes=0-`.
fn parse_span(header: Option<&str>, len: u64) -> Span {
    let spec = match header {
        None => "0-",
        Some(value) => match value.trim().strip_prefix("bytes=") {
            Some(spec) if !spec.contains(',') => spec,
            _ => return Span::Unsatisfiable,
        },
    };
    let Some((first, last)) = spec.split_once('-') else {
        return Span::Unsatisfiable;
    };
    let number = |text: &str| text.trim().parse::<u64>().ok();
    let last_byte = len.saturating_sub(1);
    let (start, end, limit) = match (first.trim(), last.trim()) {
        ("", suffix) => match number(suffix) {
            Some(count) if count > 0 => (len.saturating_sub(count), last_byte, BOUNDED_LIMIT),
            _ => return Span::Unsatisfiable,
        },
        (start, "") => match number(start) {
            Some(start) => (start, last_byte, OPEN_ENDED_LIMIT),
            None => return Span::Unsatisfiable,
        },
        (start, end) => match (number(start), number(end)) {
            (Some(start), Some(end)) => (start, end.min(last_byte), BOUNDED_LIMIT),
            _ => return Span::Unsatisfiable,
        },
    };
    if len == 0 || start >= len || end < start {
        return Span::Unsatisfiable;
    }
    Span::Part(start, end.min(start.saturating_add(limit - 1)))
}

fn status_only(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder().status(status).body(Vec::new()).unwrap()
}

async fn preview_response(path: &Path, range: Option<&str>) -> Response<Vec<u8>> {
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return status_only(StatusCode::NOT_FOUND);
    };
    let Ok(len) = file.metadata().await.map(|meta| meta.len()) else {
        return status_only(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let Span::Part(start, end) = parse_span(range, len) else {
        return Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{len}"))
            .body(Vec::new())
            .unwrap();
    };
    let count = end - start + 1;
    let mut body = Vec::with_capacity(count as usize);
    if file.seek(SeekFrom::Start(start)).await.is_err()
        || file.take(count).read_to_end(&mut body).await.is_err()
    {
        return status_only(StatusCode::INTERNAL_SERVER_ERROR);
    }
    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
        .header(header::CONTENT_LENGTH, body.len())
        .body(body)
        .unwrap()
}

// Serves only the file of the preview that is currently registered, addressed by its id.
pub fn serve_preview<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = context.app_handle().clone();
    tauri::async_runtime::spawn(async move {
        let id = request.uri().path().trim_start_matches('/');
        let path = app.state::<Playback>().preview_file(id);
        let range = request.headers().get(header::RANGE).and_then(|value| value.to_str().ok());
        responder.respond(match path {
            Some(path) => preview_response(&path, range).await,
            None => status_only(StatusCode::NOT_FOUND),
        });
    });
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
    let output = worker::output(&program, &args, 60, 1024 * 1024).await?;
    serde_json::from_slice(&output)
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
) -> AppResult<()> {
    selected_video(&app, &path)?;
    let (program, mut args) = playback_command(&player.engine.program)?;
    let directory = Arc::new(tempfile::Builder::new().prefix("playback-").tempdir()?);
    let output = directory.path().join(PREVIEW_FILE);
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
        directory: directory.clone(),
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
        Ok(())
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
            directory: Arc::new(directory),
        });
        playback.release("previous");
        assert!(!cancel.is_cancelled());
        assert!(path.is_file());
        playback.release("current");
        assert!(cancel.is_cancelled());
        assert!(!path.exists());
    }

    #[test]
    fn preview_protocol_only_resolves_the_registered_preview() {
        let playback = Playback::default();
        let directory = Arc::new(tempfile::tempdir().unwrap());
        *playback.0.lock().unwrap() = Some(Preview {
            id: "current".into(),
            cancel: Cancel::default(),
            directory: directory.clone(),
        });
        assert_eq!(
            playback.preview_file("current"),
            Some(directory.path().join("preview.mp4"))
        );
        assert_eq!(playback.preview_file("previous"), None);
        assert_eq!(playback.preview_file("../etc/passwd"), None);
        playback.clear();
        assert_eq!(playback.preview_file("current"), None);
    }

    #[test]
    fn byte_ranges_are_not_cut_to_one_megabyte() {
        let len = 3_279_264_080;
        let span = |header| parse_span(header, len);
        assert!(matches!(span(Some("bytes=1741673-3187884")), Span::Part(1_741_673, 3_187_884)));
        assert!(matches!(span(Some("bytes=0-1")), Span::Part(0, 1)));
        assert!(matches!(span(Some("bytes=3279264079-")), Span::Part(3_279_264_079, 3_279_264_079)));
        assert!(matches!(span(Some("bytes=-1000")), Span::Part(3_279_263_080, 3_279_264_079)));
        assert!(matches!(span(Some("bytes=100-9999999999")), Span::Part(100, end) if end == 100 + BOUNDED_LIMIT - 1));
        assert!(matches!(span(Some("bytes=0-")), Span::Part(0, end) if end == OPEN_ENDED_LIMIT - 1));
        assert!(matches!(span(None), Span::Part(0, end) if end == OPEN_ENDED_LIMIT - 1));
    }

    #[test]
    fn invalid_byte_ranges_are_unsatisfiable() {
        for header in ["bytes=3279264080-", "bytes=9-3", "bytes=-0", "bytes=0-1,5-9", "lines=0-1", "bytes=a-b", "bytes="] {
            assert!(matches!(parse_span(Some(header), 3_279_264_080), Span::Unsatisfiable), "{header}");
        }
        assert!(matches!(parse_span(None, 0), Span::Unsatisfiable));
    }

    #[tokio::test]
    async fn preview_response_returns_the_requested_slice_with_headers() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preview.mp4");
        std::fs::write(&path, (0..=255u8).cycle().take(5000).collect::<Vec<_>>()).unwrap();
        let response = preview_response(&path, Some("bytes=250-259")).await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.body(), &[250, 251, 252, 253, 254, 255, 0, 1, 2, 3]);
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 250-259/5000");
        assert_eq!(response.headers()[header::CONTENT_LENGTH], "10");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "video/mp4");
        let missing = preview_response(&path, Some("bytes=5000-")).await;
        assert_eq!(missing.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(missing.headers()[header::CONTENT_RANGE], "bytes */5000");
        let absent = preview_response(&directory.path().join("gone.mp4"), None).await;
        assert_eq!(absent.status(), StatusCode::NOT_FOUND);
    }
}
