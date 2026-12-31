use super::*;
use std::time::{Duration, Instant};

struct Tail {
    audio: Audio,
    started: Instant,
    fade: Duration,
}

#[derive(Default)]
pub(super) struct Mixer {
    pub(super) current: Option<Audio>,
    pub(super) path: Option<PathBuf>,
    pub(super) queued: Option<PathBuf>,
    pub(super) volume: i32,
    pub(super) serial: u64,
    pub(super) device: String,
    tail: Option<Tail>,
}

impl Mixer {
    pub(super) fn new() -> Self {
        Self {
            volume: 100,
            ..Default::default()
        }
    }
    pub(super) fn audio(&self) -> AppResult<&Audio> {
        self.current
            .as_ref()
            .ok_or_else(|| AppError::unavailable("尚未加载音乐"))
    }
    pub(super) fn clear_tail(&mut self) {
        if self.tail.take().is_some() {
            if let Some(a) = &self.current {
                let _ = a.volume(self.volume);
            }
        }
    }
    pub(super) fn mix(&mut self) -> bool {
        let Some(tail) = &self.tail else { return false };
        let fraction = tail.started.elapsed().as_secs_f32() / tail.fade.as_secs_f32();
        if fraction >= 1. {
            self.clear_tail();
            return false;
        }
        let level = (self.volume as f32 * fraction).round() as i32;
        let _ = tail.audio.volume(self.volume - level);
        if let Some(a) = &self.current {
            let _ = a.volume(level);
        }
        true
    }
    pub(super) fn activate(
        &mut self,
        app: &AppHandle,
        next: Audio,
        fade: Option<u64>,
    ) -> AppResult<()> {
        let fade = fade.unwrap_or(0).min(8000);
        let overlap = fade > 0 && self.current.as_ref().is_some_and(|a| a.state() == 3);
        next.volume(if overlap { 0 } else { self.volume })?;
        next.pause(false)?;
        let previous = self.current.replace(next);
        if overlap {
            self.tail = Some(Tail {
                audio: previous.unwrap(),
                started: Instant::now(),
                fade: Duration::from_millis(fade),
            });
            let serial = self.serial;
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    let player = app.state::<NativePlayer>();
                    let Ok(mut mix) = player.lock() else { break };
                    if mix.serial != serial || !mix.mix() {
                        break;
                    }
                }
            });
        }
        Ok(())
    }
}

#[tauri::command]
pub fn prime_audio(
    app: AppHandle,
    player: State<'_, NativePlayer>,
    current: PathBuf,
    path: Option<PathBuf>,
) -> AppResult<()> {
    let validation = path
        .as_ref()
        .map(|next| selected_audio(&app, next))
        .transpose();
    let mut mix = player.lock()?;
    if mix.path.as_ref() != Some(&current) || mix.audio()?.advanced() {
        return Ok(());
    }
    if let Err(error) = validation {
        mix.audio()?.queue(None)?;
        mix.queued = None;
        return Err(error);
    }
    if mix.queued != path {
        mix.queued = None;
        mix.audio()?.queue(path.as_deref())?;
        mix.queued = path;
    }
    Ok(())
}

#[tauri::command]
pub fn audio_equalizer(
    player: State<'_, NativePlayer>,
    path: PathBuf,
    bands: [f32; 10],
    gain: f32,
) -> AppResult<()> {
    if bands.iter().any(|v| !v.is_finite() || v.abs() > 12.)
        || !gain.is_finite()
        || !(-12.0..=6.0).contains(&gain)
    {
        return Err(AppError::invalid("均衡器参数无效"));
    }
    let mix = player.lock()?;
    if mix.path.as_ref() != Some(&path) {
        return Ok(());
    }
    mix.audio()?.equalizer(bands, gain)
}

fn gain_for(report: &str) -> Option<f32> {
    let read = |label: &str| {
        report
            .rsplit_once(label)?
            .1
            .split_whitespace()
            .next()?
            .parse::<f32>()
            .ok()
    };
    if let (Some(lufs), Some(peak)) = (read("Input Integrated:"), read("Input True Peak:")) {
        return Some(if lufs.is_finite() && peak.is_finite() && lufs >= -65. {
            (-16. - lufs).min(-1.5 - peak).clamp(-12., 6.)
        } else {
            0.
        });
    }
    let mean = read("mean_volume:")?;
    let peak = read("max_volume:")?;
    if !mean.is_finite() || !peak.is_finite() || mean < -65. {
        return Some(0.);
    }
    Some((-19. - mean).min(-1. - peak).clamp(-12., 6.))
}

#[tauri::command]
pub async fn measure_audio_gain(
    app: AppHandle,
    player: State<'_, NativePlayer>,
    path: PathBuf,
    full: Option<bool>,
) -> AppResult<f32> {
    selected_audio(&app, &path)?;
    static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _permit = SLOT
        .acquire()
        .await
        .map_err(|_| AppError::unavailable("音量分析已停止"))?;
    if player.lock()?.path.as_ref() != Some(&path) {
        return Ok(0.);
    }
    let mut command = Command::new(player.visualizer_program()?);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
        .args([
            "-nostdin",
            "-nostats",
            "-hide_banner",
            "-threads",
            "1",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(&path);
    let full = full.unwrap_or(false);
    if !full {
        command.args(["-t", "60"]);
    }
    command
        .args([
            "-map",
            "0:a:0",
            "-vn",
            "-filter_threads",
            "1",
            "-af",
            if full {
                "loudnorm=I=-16:TP=-1.5:LRA=11:print_format=summary"
            } else {
                "volumedetect"
            },
            "-f",
            "null",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .kill_on_drop(true);
    let analysis = tokio::time::timeout(
        Duration::from_secs(if full { 180 } else { 15 }),
        command.output(),
    );
    tokio::pin!(analysis);
    let result = loop {
        tokio::select! {
            result = &mut analysis => break result.map_err(|_| AppError::unavailable("音量分析超时"))??,
            _ = tokio::time::sleep(Duration::from_millis(500)) => {
                if player.lock()?.path.as_ref() != Some(&path) {
                    return Ok(0.);
                }
            }
        }
    };
    gain_for(&String::from_utf8_lossy(&result.stderr))
        .ok_or_else(|| AppError::unavailable("当前音频无法分析响度"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gain_limits_and_headroom() {
        assert_eq!(
            gain_for("Input Integrated: -25 LUFS\nInput True Peak: -4 dBTP"),
            Some(2.5)
        );
        assert_eq!(gain_for("mean_volume: -29 dB\nmax_volume: -3 dB"), Some(2.));
        assert_eq!(gain_for("mean_volume: -8 dB\nmax_volume: 0 dB"), Some(-11.));
        assert_eq!(
            gain_for("mean_volume: -91 dB\nmax_volume: -91 dB"),
            Some(0.)
        );
    }
}
