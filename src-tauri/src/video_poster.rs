//! One small frame from a verified ordinary library source. Never write a
//! sidecar: a user may subsequently move the recording into the vault.
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::Command;

async fn frame(program: &Path, path: &Path, at: f64, full: bool) -> Option<Vec<u8>> {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let output = cmd
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-format_whitelist",
            "mov,matroska,avi,asf,flv,mpeg,mpegts,mpegvideo,ogg,rm,mxf",
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-ss",
        ])
        .arg(format!("{at:.3}"))
        .arg("-i")
        .arg(path)
        .args(["-map", "0:V:0", "-an", "-sn", "-dn", "-frames:v", "1"])
        .args(if full {
            &["-threads", "1", "-c:v", "png", "-pix_fmt", "rgb24"][..]
        } else {
            &[
                "-vf",
                "scale=640:360:force_original_aspect_ratio=decrease",
                "-threads",
                "1",
                "-c:v",
                "mjpeg",
                "-q:v",
                "4",
            ][..]
        })
        .args(["-f", "image2pipe", "pipe:1"])
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    use tokio::io::AsyncReadExt;
    let mut child = output;
    let limit = if full { 64 * 1024 * 1024 } else { 512 * 1024 };
    let mut data = Vec::new();
    child
        .stdout
        .take()?
        .take(limit + 1)
        .read_to_end(&mut data)
        .await
        .ok()?;
    if data.len() as u64 > limit {
        return None;
    }
    let status = child.wait().await.ok()?;
    let valid = if full {
        data.starts_with(b"\x89PNG")
    } else {
        data.starts_with(&[0xff, 0xd8])
    };
    (status.success() && valid).then_some(data)
}

pub async fn extract(program: &Path, path: &Path, duration: f64) -> Option<Vec<u8>> {
    tokio::time::timeout(Duration::from_secs(8), async {
        let at = (duration * 0.12).clamp(0., 30.);
        if at > 0.1 {
            if let Some(data) = frame(program, path, at, false).await {
                return Some(data);
            }
        }
        frame(program, path, 0., false).await
    })
    .await
    .ok()
    .flatten()
}

pub async fn screenshot(program: &Path, path: &Path, at: f64) -> Option<Vec<u8>> {
    tokio::time::timeout(Duration::from_secs(25), frame(program, path, at, true))
        .await
        .ok()
        .flatten()
}
