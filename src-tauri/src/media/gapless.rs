//! Pull PCM only as the output clock consumes it. A full pipe backpressures
//! FFmpeg during pause. No music data is written to the filesystem.
use super::*;
use std::sync::Arc;
use tokio::process::Child;
use tokio::sync::Mutex as AsyncMutex;

type Stream = (String, Arc<AsyncMutex<Child>>);
static STREAM: Mutex<Option<Stream>> = Mutex::new(None);

#[tauri::command]
pub async fn start_pcm(
    app: AppHandle,
    player: State<'_, NativePlayer>,
    path: PathBuf,
    offset: f64,
) -> AppResult<String> {
    selected_audio(&app, &path)?;
    if !offset.is_finite() || offset < 0. || player.lock()?.as_ref().unwrap().device.is_some() {
        return Err(AppError::unavailable("使用原生音频输出"));
    }
    let mut command = Command::new(player.visualizer_program()?);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command.args([
        "-nostdin",
        "-v",
        "error",
        "-protocol_whitelist",
        "file,pipe",
    ]);
    if offset > 0. {
        command.arg("-ss").arg(format!("{offset:.6}"));
    }
    let child = command
        .arg("-i")
        .arg(path)
        .args([
            "-map", "0:a:0", "-vn", "-ac", "2", "-ar", "48000", "-f", "f32le", "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let id = uuid::Uuid::new_v4().to_string();
    *STREAM.lock().unwrap() = Some((id.clone(), Arc::new(AsyncMutex::new(child))));
    Ok(id)
}

#[tauri::command]
pub fn stop_pcm(id: String) {
    let mut stream = STREAM.lock().unwrap();
    if stream.as_ref().is_some_and(|(key, _)| key == &id) {
        stream.take();
    }
}

#[tauri::command]
pub async fn read_pcm(id: String) -> AppResult<tauri::ipc::Response> {
    let stream = STREAM
        .lock()
        .unwrap()
        .as_ref()
        .filter(|(key, _)| key == &id)
        .map(|(_, s)| s.clone())
        .ok_or_else(|| AppError::invalid("音频流已切换"))?;
    let mut child = stream
        .try_lock()
        .map_err(|_| AppError::busy("音频读取中"))?;
    let result = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        let mut data = Vec::with_capacity(384000);
        let pipe = child
            .stdout
            .as_mut()
            .ok_or_else(|| AppError::invalid("无法读取音频"))?;
        pipe.take(384000).read_to_end(&mut data).await?;
        if data.len() < 384000 && !child.wait().await?.success() {
            return Err(AppError::invalid("音频解码中断"));
        }
        if data.len() % 8 != 0 {
            return Err(AppError::invalid("音频分块不完整"));
        }
        Ok(tauri::ipc::Response::new(data))
    })
    .await;
    result.map_err(|_| AppError::unavailable("音频解码超时"))?
}
