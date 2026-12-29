//! Stream FFmpeg's fragmented MP4 to the vault. Neither media nor diagnostics
//! are written to a file by the child. Only trusted executables are accepted.
use crate::{
    error::{AppError, AppResult},
    paths::{which, AppPaths},
};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::Command,
};

pub fn program(engine: &Path, paths: &AppPaths) -> AppResult<PathBuf> {
    if let Some(name) = engine
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|name| name.strip_prefix("learning-engine"))
    {
        let bundled = engine.with_file_name(format!("ffmpeg{name}"));
        if bundled.is_file() {
            return Ok(bundled);
        }
    }
    if paths.ffmpeg().is_file() {
        return Ok(paths.ffmpeg());
    }
    if cfg!(debug_assertions) {
        if let Some(tool) = which(
            "ffmpeg",
            &["/opt/homebrew/bin".into(), "/usr/local/bin".into()],
        ) {
            return Ok(tool);
        }
    }
    Err(AppError::unavailable(
        "缺少 FFmpeg，无法转码。原文件已保留。",
    ))
}

pub const SOFTWARE: &[&str] = &["-c:v", "libx264", "-preset", "veryfast", "-crf", "20"];
#[cfg(target_os = "macos")]
pub const HARDWARE: Option<&[&str]> =
    Some(&["-c:v", "h264_videotoolbox", "-q:v", "65", "-allow_sw", "0"]);
#[cfg(windows)]
pub const HARDWARE: Option<&[&str]> = Some(&[
    "-c:v",
    "h264_mf",
    "-rate_control",
    "quality",
    "-quality",
    "70",
    "-hw_encoding",
    "1",
]);
#[cfg(not(any(windows, target_os = "macos")))]
pub const HARDWARE: Option<&[&str]> = None;

fn parse_duration(line: &str) -> Option<f64> {
    let stamp = line
        .trim_start()
        .strip_prefix("Duration: ")?
        .split(',')
        .next()?;
    let mut parts = stamp.split(':');
    let h = parts.next()?.parse::<u32>().ok()?;
    let m = parts.next()?.parse::<u32>().ok()?;
    let s = parts.next()?.parse::<f64>().ok()?;
    let seconds = h as f64 * 3600. + m as f64 * 60. + s;
    (seconds.is_finite() && seconds > 0.).then_some(seconds)
}

pub fn failed() -> AppError {
    AppError::invalid("视频转码失败或输出不完整，原文件已保留。")
}

// None indicates encoder failure. IO, lock or cancellation errors must never
// be retried. The caller starts a fresh encryption key for each attempt.
pub async fn encode(
    program: &Path,
    source: &Path,
    encoder: &[&str],
    block_size: usize,
    mut write: impl FnMut(Vec<u8>) -> AppResult<()>,
    progress: &impl Fn(u32) -> AppResult<()>,
) -> AppResult<Option<(f64, Vec<String>)>> {
    let mut cmd = Command::new(program);
    cmd.kill_on_drop(true)
        .env_remove("FFREPORT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .args([
            "-hide_banner",
            "-nostdin",
            "-nostats",
            "-xerror",
            "-abort_on",
            "empty_output_stream",
            "-progress",
            "pipe:2",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(source)
        .args([
            "-map",
            "0:V:0",
            "-map",
            "0:a?",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-sn",
            "-dn",
        ])
        .args(encoder)
        .args([
            "-pix_fmt",
            "yuv420p",
            "-vf",
            "scale=ceil(iw/2)*2:ceil(ih/2)*2",
            "-force_key_frames",
            "expr:gte(t,n_forced*2)",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-ac",
            "2",
            "-movflags",
            "+frag_keyframe+empty_moov+default_base_moof",
            "-f",
            "mp4",
            "pipe:1",
        ]);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd
        .spawn()
        .map_err(|_| AppError::unavailable("无法启动 FFmpeg，原文件已保留。"))?;
    let mut stdout = child.stdout.take().unwrap();
    // FFmpeg diagnostics can contain private names and non-UTF8 data. Only
    // retain numeric progress, draining stderr concurrently to avoid a deadlock.
    let mut lines = BufReader::new(child.stderr.take().unwrap()).split(b'\n');
    let mut block = vec![0; block_size];
    let mut filled = 0;
    let mut subtitles = Vec::new();
    let (mut duration, mut elapsed) = (None, 0.);
    let (mut eof, mut done, mut ended) = (false, false, false);
    let mut timer = tokio::time::interval(Duration::from_millis(300));
    let mut activity = tokio::time::Instant::now();
    while !eof || !done {
        tokio::select! {
            result = stdout.read(&mut block[filled..]), if !eof => {
                let n = result?;
                eof = n == 0;
                filled += n;
                if filled == block_size || (eof && filled > 0) {
                    block.truncate(filled);
                    write(block)?;
                    block = vec![0; block_size];
                    filled = 0;
                }
                activity = tokio::time::Instant::now();
            }
            result = lines.next_segment(), if !done => {
                let Some(raw) = result? else { done = true; continue };
                let Ok(line) = std::str::from_utf8(&raw) else { continue };
                if let Some(stream) = line.trim_start().strip_prefix("Stream #0:") {
                    if let Some((_, sub)) = stream.split_once(": Subtitle: ") {
                        let codec=sub.split([' ', ',', '(']).next().unwrap_or_default();
                        if subtitles.len() >= 64 {return Err(AppError::invalid("内封字幕过多，已保留原片。"))}
                        subtitles.push(codec.to_owned());
                    }
                }
                if duration.is_none() { duration = parse_duration(line); }
                if let Some(time) = line.trim_end().strip_prefix("out_time_us=").and_then(|s| s.parse::<u64>().ok()) {
                    let seconds = time as f64 / 1e6;
                    if seconds > elapsed { activity = tokio::time::Instant::now(); }
                    elapsed = seconds;
                }
                if line.trim_end() == "progress=end" { ended = true; }
            }
            _ = timer.tick() => {
                progress(duration.map_or(0, |d| (elapsed / d * 70.).min(69.) as u32))?;
                if activity.elapsed() > Duration::from_secs(120) { return Err(failed()) }
            }
        }
    }
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .map_err(|_| failed())??;
    if !status.success()
        || !ended
        || elapsed <= 0.
        || duration.is_some_and(|d| elapsed + 1_f64.max(d * 0.001) < d)
    {
        return Ok(None);
    }
    progress(70)?;
    Ok(Some((elapsed, subtitles)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_packaged_binaries_and_development_target_names() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("data"), dir.path().join("runtime"));
        for suffix in [
            "",
            ".exe",
            "-aarch64-apple-darwin",
            "-x86_64-pc-windows-msvc.exe",
        ] {
            let player = dir.path().join(format!("learning-engine{suffix}"));
            let expected = dir.path().join(format!("ffmpeg{suffix}"));
            std::fs::write(&expected, b"").unwrap();
            assert_eq!(program(&player, &paths).unwrap(), expected);
        }
        assert_eq!(
            parse_duration("  Duration: 01:03:15.25, start: 0.00"),
            Some(3795.25)
        );
        assert_eq!(parse_duration("  Duration: N/A, start: 3.00"), None);
    }
}
