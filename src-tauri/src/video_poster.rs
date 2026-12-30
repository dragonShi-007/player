//! One small frame from a verified ordinary library source. Never write a
//! sidecar: a user may subsequently move the recording into the vault.
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::Command;

async fn frame(program: &Path, path: &Path, at: f64) -> Option<Vec<u8>> {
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
        .args([
            "-map",
            "0:V:0",
            "-an",
            "-sn",
            "-dn",
            "-frames:v",
            "1",
            "-vf",
            "scale=640:360:force_original_aspect_ratio=decrease",
            "-threads",
            "1",
            "-c:v",
            "mjpeg",
            "-q:v",
            "4",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .output()
        .await
        .ok()?;
    let data = output.stdout;
    (output.status.success() && data.len() <= 512 * 1024 && data.starts_with(&[0xff, 0xd8]))
        .then_some(data)
}

pub async fn extract(program: &Path, path: &Path, duration: f64) -> Option<Vec<u8>> {
    tokio::time::timeout(Duration::from_secs(8), async {
        let at = (duration * 0.12).clamp(0., 30.);
        if at > 0.1 {
            if let Some(data) = frame(program, path, at).await {
                return Some(data);
            }
        }
        frame(program, path, 0.).await
    })
    .await
    .ok()
    .flatten()
}
