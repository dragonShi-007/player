//! Controls only the currently playing LibVLC stream. The tail of the
//! previous stream belongs to the same instance and is released on any stop.
use super::*;
use std::time::{Duration, Instant};

pub(super) struct Tail {
    player: MediaPlayer,
    started: Instant,
    fade: Duration,
}

impl Vlc {
    pub(super) fn clear_tail(&mut self) {
        if let Some(tail) = self.tail.take() {
            unsafe {
                (self.api.stop)(tail.player);
                (self.api.player_release)(tail.player);
                (self.api.set_volume)(self.player, self.volume);
            }
        }
    }

    pub(super) fn clear_prime(&mut self) {
        if let Some((_, media)) = self.primed.take() {
            unsafe { (self.api.media_release)(media) };
        }
    }

    pub(super) fn mix(&mut self) -> bool {
        let Some(tail) = &self.tail else { return false };
        let elapsed = tail.started.elapsed();
        let done = if tail.fade.is_zero() {
            elapsed >= Duration::from_millis(800)
                || unsafe { (self.api.get_state)(tail.player) >= 5 }
        } else {
            elapsed >= tail.fade
        };
        if done {
            self.clear_tail();
            return false;
        }
        let f = if tail.fade.is_zero() {
            1.
        } else {
            elapsed.as_secs_f32() / tail.fade.as_secs_f32()
        };
        let (old, new) = if tail.fade.is_zero() {
            (1., 1.)
        } else {
            (1. - f, f)
        };
        unsafe {
            (self.api.set_volume)(tail.player, (self.volume as f32 * old).round() as i32);
            (self.api.set_volume)(self.player, (self.volume as f32 * new).round() as i32);
        }
        true
    }

    pub(super) fn activate(
        &mut self,
        app: &AppHandle,
        media: Media,
        fade: Option<u64>,
    ) -> AppResult<()> {
        self.clear_tail();
        self.serial = self.serial.wrapping_add(1);
        let serial = self.serial;
        unsafe {
            let handoff = fade.filter(|_| (self.api.is_playing)(self.player) != 0);
            let next = if handoff.is_some() {
                (self.api.new_player)(self.instance)
            } else {
                std::ptr::null_mut()
            };
            if next.is_null() {
                (self.api.stop)(self.player);
            } else {
                self.tail = Some(Tail {
                    player: self.player,
                    started: Instant::now(),
                    fade: Duration::from_millis(handoff.unwrap().min(8000)),
                });
                self.player = next;
            }
            (self.api.set_media)(self.player, media);
            (self.api.media_release)(media);
            (self.api.set_eq)(self.player, std::ptr::null_mut());
            (self.api.set_volume)(
                self.player,
                if self.tail.is_some() && fade != Some(0) {
                    0
                } else {
                    self.volume
                },
            );
            if (self.api.play)(self.player) < 0 {
                self.clear_tail();
                return Err(AppError::unavailable("无法播放此音频文件"));
            }
        }
        self.route_audio();
        if self.tail.is_some() {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    let player = app.state::<NativePlayer>();
                    let Ok(mut guard) = player.lock() else { break };
                    let vlc = guard.as_mut().unwrap();
                    if vlc.serial != serial || !vlc.mix() {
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
    path: PathBuf,
) -> AppResult<()> {
    selected_audio(&app, &path)?;
    let mut guard = player.lock()?;
    let vlc = guard.as_mut().unwrap();
    if vlc.primed.as_ref().is_some_and(|(p, _)| p == &path) {
        return Ok(());
    }
    vlc.clear_prime();
    let media = vlc.file_media(&path)?;
    unsafe { (vlc.api.parse_async)(media) };
    vlc.primed = Some((path, media));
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
    let guard = player.lock()?;
    let vlc = guard.as_ref().unwrap();
    if vlc.path.as_ref() != Some(&path) {
        return Ok(());
    }
    let api = &vlc.api;
    unsafe {
        if gain == 0. && bands.iter().all(|v| *v == 0.) {
            (api.set_eq)(vlc.player, std::ptr::null_mut());
            return Ok(());
        }
        let eq = (api.new_eq)();
        if eq.is_null() {
            return Err(AppError::unavailable("无法创建均衡器"));
        }
        let headroom = bands.iter().copied().fold(0_f32, f32::max);
        let ok = (api.preamp)(eq, (gain - headroom).max(-20.)) == 0
            && bands
                .iter()
                .enumerate()
                .all(|(i, v)| (api.band)(eq, *v, i as u32) == 0)
            && (api.set_eq)(vlc.player, eq) == 0;
        // LibVLC copies the values on set, so we release the temporary object.
        (api.free_eq)(eq);
        if !ok {
            return Err(AppError::unavailable("当前音频输出不支持均衡器"));
        }
    }
    Ok(())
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
    if player.lock()?.as_ref().unwrap().path.as_ref() != Some(&path) {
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
                if player.lock()?.as_ref().unwrap().path.as_ref() != Some(&path) {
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
