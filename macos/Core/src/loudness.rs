//! One background FFmpeg process at a time, independent of the session lock.
//! A dropped probe cancels even a running full-track scan.
use crate::{gain::gain_for, paths::AppPaths, store, transcript_cache};
use std::{
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{mpsc, Arc, OnceLock, Weak},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    Quick,
    Full,
}

pub type Probe = Arc<OnceLock<Option<f32>>>;
struct Job {
    paths: AppPaths,
    path: PathBuf,
    full: bool,
    result: Weak<OnceLock<Option<f32>>>,
}

pub fn request(paths: &AppPaths, path: &std::path::Path, mode: Mode) -> Option<Probe> {
    if mode == Mode::Off {
        return None;
    }
    static WORK: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    let worker = WORK.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        let _ = std::thread::Builder::new()
            .name("dao-loudness".into())
            .spawn(move || {
                for job in rx {
                    if job.result.strong_count() == 0 {
                        continue;
                    }
                    let db = job.measure();
                    if let Some(target) = job.result.upgrade() {
                        let _ = target.set(db);
                    }
                }
            });
        tx
    });
    let result = Probe::default();
    let job = Job {
        paths: paths.clone(),
        path: path.into(),
        full: mode == Mode::Full,
        result: Arc::downgrade(&result),
    };
    if worker.send(job).is_err() {
        let _ = result.set(None);
    }
    Some(result)
}

impl Job {
    fn measure(&self) -> Option<f32> {
        let signature = transcript_cache::playback_id(&self.path).ok()?;
        let method = if self.full { "full" } else { "quick" };
        let file = self
            .paths
            .music()
            .join("loudness-v1")
            .join(format!("{signature}-{method}.json"));
        if let Ok(Some(v)) = store::read_json_file(&file, 128) {
            if let Some(db) = v.as_f64().filter(|n| (-12.0..=6.).contains(n)) {
                return Some(db as f32);
            }
        }
        let mut report = tempfile::tempfile().ok()?;
        let mut cmd = Command::new(self.paths.runtime.join("ffmpeg"));
        cmd.args([
            "-nostdin",
            "-nostats",
            "-hide_banner",
            "-loglevel",
            "info",
            "-threads",
            "1",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(&self.path);
        if !self.full {
            cmd.args(["-t", "60"]);
        }
        let filter = if self.full {
            "loudnorm=I=-16:TP=-1.5:LRA=11:print_format=summary"
        } else {
            "volumedetect"
        };
        let mut child = cmd
            .args([
                "-map",
                "0:a:0",
                "-vn",
                "-filter_threads",
                "1",
                "-af",
                filter,
                "-f",
                "null",
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(report.try_clone().ok()?)
            .spawn()
            .ok()?;
        let deadline = Instant::now() + Duration::from_secs(if self.full { 180 } else { 20 });
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return None,
                Ok(None) if self.result.strong_count() > 0 && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(60));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        let offset = report.metadata().ok()?.len().saturating_sub(16384);
        report.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = Vec::new();
        report.read_to_end(&mut buf).ok()?;
        let db = gain_for(&String::from_utf8_lossy(&buf))?;
        if transcript_cache::playback_id(&self.path).ok()? != signature {
            return None;
        }
        let _ = store::write_atomic(&file, db.to_string().as_bytes());
        Some(db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ffmpeg_measurements_are_cached_per_mode_and_file_identity() {
        let Some(sample) = std::env::var_os("DAOWAVE_GAIN_SAMPLE") else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("signal.wav");
        std::fs::copy(sample, &file).unwrap();
        let paths = AppPaths::new(temp.path().join("app"), PathBuf::from("/usr/bin"));
        let probe = Probe::default();
        let mut job = Job {
            paths,
            path: file.clone(),
            full: false,
            result: Arc::downgrade(&probe),
        };
        let quick = job.measure().unwrap();
        assert!((0.1..=6.).contains(&quick));
        job.full = true;
        let full = job.measure().unwrap();
        assert!((0.1..=6.).contains(&full));
        job.paths.runtime = temp.path().into();
        assert_eq!(job.measure(), Some(full));
        job.full = false;
        assert_eq!(job.measure(), Some(quick));
        std::fs::write(file, b"new").unwrap();
        assert_eq!(job.measure(), None);
    }
}
