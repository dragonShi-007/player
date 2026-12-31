use crate::error::{AppError, AppResult};
use crate::mpv::audio::Audio;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use mixer::Mixer;
use serde::Serialize;
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tokio::io::{AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::task::AbortHandle;

pub mod mixer;
pub mod output;

pub fn check_bundled_audio() -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let sample = temp.path().join("播放器 自检 #100%.wav");
    // One second of unsigned mono PCM. 48 kHz covers all ten EQ bands up to 16 kHz.
    const RATE: u32 = 48_000;
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&(36 + RATE).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(b"\x01\0\x08\0data");
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.resize(44 + RATE as usize, 128);
    std::fs::write(&sample, wav).map_err(|e| e.to_string())?;
    eprintln!("[libmpv] 检查 WAV 音轨解码");
    let a = Audio::open(&sample, true, "").map_err(|e| format!("WAV 解码失败，{}", e.message))?;
    if (a.duration() - 1.).abs() > 0.05 {
        return Err("WAV 解码时长异常".into());
    }
    eprintln!("[libmpv] 检查十段均衡器与增益");
    a.equalizer([1.; 10], 0.).map_err(|e| format!("均衡器自检失败，{}", e.message))?;
    a.equalizer([0.; 10], 0.).map_err(|e| format!("均衡器复位失败，{}", e.message))?;
    drop(a);
    eprintln!("[libmpv] 检查 MKV / H.264 解码与首帧渲染");
    let video = temp.path().join("video.mkv");
    let ffmpeg = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(crate::paths::exe("ffmpeg"));
    let result = std::process::Command::new(ffmpeg)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=160x90:d=1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&video)
        .status()
        .map_err(|e| e.to_string())?;
    if !result.success() {
        return Err("内置 FFmpeg 无法生成视频自检样片".into());
    }
    crate::mpv::check_renderer(&video).map_err(|e| format!("视频自检失败，{}", e.message))?;
    eprintln!("[libmpv] 音视频自检通过");
    Ok(())
}

pub struct NativePlayer {
    mixer: Mutex<Mixer>,
    ffmpeg: PathBuf,
    visualizer: Mutex<Option<AbortHandle>>,
}

impl NativePlayer {
    pub fn new(ffmpeg: PathBuf) -> Self {
        Self {
            mixer: Mutex::new(Mixer::new()),
            ffmpeg,
            visualizer: Mutex::new(None),
        }
    }

    pub fn stop_visualizer(&self) {
        if let Some(task) = self.visualizer.lock().unwrap().take() {
            task.abort();
        }
    }

    fn visualizer_program(&self) -> AppResult<PathBuf> {
        if let Ok(executable) = std::env::current_exe() {
            if let Some(ffmpeg) = bundled_ffmpeg(&self.ffmpeg, &executable) {
                return Ok(ffmpeg);
            }
        }
        if cfg!(debug_assertions) {
            return crate::paths::which(
                "ffmpeg",
                &["/opt/homebrew/bin".into(), "/usr/local/bin".into()],
            )
            .ok_or_else(|| AppError::unavailable("未找到 FFmpeg，无法显示实时音频频谱"));
        }
        Err(AppError::unavailable(
            "安装包缺少 FFmpeg，无法显示实时音频频谱",
        ))
    }

    fn lock(&self) -> AppResult<std::sync::MutexGuard<'_, Mixer>> {
        self.mixer
            .lock()
            .map_err(|_| AppError::internal("音频内核状态异常"))
    }
}

fn bundled_ffmpeg(resource_ffmpeg: &Path, executable: &Path) -> Option<PathBuf> {
    if resource_ffmpeg.is_file() {
        return Some(resource_ffmpeg.to_owned());
    }
    let adjacent_ffmpeg = executable.with_file_name(crate::paths::exe("ffmpeg"));
    adjacent_ffmpeg.is_file().then_some(adjacent_ffmpeg)
}

const SPECTRUM_RATE: f32 = 16_000.0;
const SPECTRUM_FFT: usize = 1024;
const SPECTRUM_HOP: usize = 400;
const SPECTRUM_BANDS: usize = 40;
const SPECTRUM_LOW_HZ: f32 = 45.0;
const SPECTRUM_HIGH_HZ: f32 = 7_000.0;
const SPECTRUM_FLOOR_DB: f32 = -78.0;
const SPECTRUM_RANGE_DB: f32 = 58.0;
const SPECTRUM_TILT_DB_PER_OCTAVE: f32 = 2.5;

struct Band {
    low: f32,
    high: f32,
    boost: f32,
}

struct Analyzer {
    hann: Vec<f32>,
    bands: Vec<Band>,
}

impl Analyzer {
    fn new() -> Self {
        let hann = (0..SPECTRUM_FFT)
            .map(|index| {
                0.5 - 0.5 * (std::f32::consts::TAU * index as f32 / SPECTRUM_FFT as f32).cos()
            })
            .collect();
        let bin_hz = SPECTRUM_RATE / SPECTRUM_FFT as f32;
        let edge = |index: usize| {
            SPECTRUM_LOW_HZ
                * (SPECTRUM_HIGH_HZ / SPECTRUM_LOW_HZ).powf(index as f32 / SPECTRUM_BANDS as f32)
        };
        let bands = (0..SPECTRUM_BANDS)
            .map(|index| {
                let (low, high) = (edge(index), edge(index + 1));
                Band {
                    low: low / bin_hz,
                    high: high / bin_hz,
                    boost: SPECTRUM_TILT_DB_PER_OCTAVE * ((low * high).sqrt() / 100.0).log2(),
                }
            })
            .collect();
        Self { hann, bands }
    }

    fn levels(&self, samples: &[f32]) -> Vec<f32> {
        debug_assert_eq!(samples.len(), SPECTRUM_FFT);
        let mut real: Vec<f32> = samples
            .iter()
            .zip(&self.hann)
            .map(|(sample, weight)| sample * weight)
            .collect();
        let mut imaginary = vec![0.0; SPECTRUM_FFT];
        fft(&mut real, &mut imaginary);
        let magnitude: Vec<f32> = (0..=SPECTRUM_FFT / 2)
            .map(|bin| real[bin].hypot(imaginary[bin]) * 4.0 / SPECTRUM_FFT as f32)
            .collect();
        self.bands
            .iter()
            .map(|band| {
                let amplitude = if band.high - band.low < 2.0 {
                    let position = (band.low + band.high) / 2.0;
                    let index = position as usize;
                    let fraction = position - index as f32;
                    magnitude[index] * (1.0 - fraction) + magnitude[index + 1] * fraction
                } else {
                    magnitude[band.low.round() as usize..=band.high.round() as usize]
                        .iter()
                        .copied()
                        .fold(0.0, f32::max)
                };
                let decibels = 20.0 * amplitude.max(1e-6).log10() + band.boost;
                ((decibels - SPECTRUM_FLOOR_DB) / SPECTRUM_RANGE_DB).clamp(0.0, 1.0)
            })
            .collect()
    }
}

fn fft(real: &mut [f32], imaginary: &mut [f32]) {
    let size = real.len();
    let mut target = 0;
    for index in 1..size {
        let mut bit = size >> 1;
        while target & bit != 0 {
            target ^= bit;
            bit >>= 1;
        }
        target ^= bit;
        if index < target {
            real.swap(index, target);
            imaginary.swap(index, target);
        }
    }
    let mut length = 2;
    while length <= size {
        let angle = -std::f32::consts::TAU / length as f32;
        let (step_real, step_imaginary) = (angle.cos(), angle.sin());
        for start in (0..size).step_by(length) {
            let (mut twiddle_real, mut twiddle_imaginary) = (1.0_f32, 0.0_f32);
            for offset in 0..length / 2 {
                let (upper, lower) = (start + offset, start + offset + length / 2);
                let product_real =
                    real[lower] * twiddle_real - imaginary[lower] * twiddle_imaginary;
                let product_imaginary =
                    real[lower] * twiddle_imaginary + imaginary[lower] * twiddle_real;
                real[lower] = real[upper] - product_real;
                imaginary[lower] = imaginary[upper] - product_imaginary;
                real[upper] += product_real;
                imaginary[upper] += product_imaginary;
                let next = twiddle_real * step_real - twiddle_imaginary * step_imaginary;
                twiddle_imaginary = twiddle_real * step_imaginary + twiddle_imaginary * step_real;
                twiddle_real = next;
            }
        }
        length <<= 1;
    }
}

// A 25 ms window condensed to 100 signed time-domain samples. In waveform
// mode the client needs these samples instead of an FFT.
fn waveform_points(window: &[f32]) -> Vec<f32> {
    window[window.len() - SPECTRUM_HOP..]
        .chunks_exact(4)
        .map(|chunk| chunk.iter().sum::<f32>() / 4.0)
        .collect()
}

#[tauri::command]
pub async fn start_audio_visualizer(
    app: AppHandle,
    player: State<'_, NativePlayer>,
    path: PathBuf,
    seconds: f64,
    waveform: bool,
    on_levels: Channel<Vec<f32>>,
) -> AppResult<()> {
    selected_audio(&app, &path)?;
    if !seconds.is_finite() || !(0.0..=28800.0).contains(&seconds) {
        return Err(AppError::invalid("频谱起始时间无效"));
    }
    let mut visualizer = player.visualizer.lock().unwrap();
    if let Some(task) = visualizer.take() {
        task.abort();
    }
    let mut command = Command::new(player.visualizer_program()?);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = command
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-re",
            "-ss",
        ])
        .arg(format!("{seconds:.3}"))
        .args(["-protocol_whitelist", "file,pipe"])
        .arg("-i")
        .arg(&path)
        .args([
            "-map", "0:a:0", "-vn", "-ac", "1", "-ar", "16000", "-f", "s16le", "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| AppError::unavailable("无法启动实时音频频谱分析"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::internal("频谱音频流不可用"))?;
    let task = tokio::spawn(async move {
        let mut reader = BufReader::new(stdout);
        let analyzer = Analyzer::new();
        let mut bytes = [0_u8; SPECTRUM_HOP * 2];
        let mut window = vec![0.0_f32; SPECTRUM_FFT];
        loop {
            if reader.read_exact(&mut bytes).await.is_err() {
                break;
            }
            window.copy_within(SPECTRUM_HOP.., 0);
            for (slot, pair) in window[SPECTRUM_FFT - SPECTRUM_HOP..]
                .iter_mut()
                .zip(bytes.chunks_exact(2))
            {
                *slot = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0;
            }
            let frame = if waveform {
                waveform_points(&window)
            } else {
                analyzer.levels(&window)
            };
            if on_levels.send(frame).is_err() {
                break;
            }
        }
        let _ = child.kill().await;
    });
    *visualizer = Some(task.abort_handle());
    Ok(())
}

#[tauri::command]
pub fn stop_audio_visualizer(player: State<'_, NativePlayer>) {
    player.stop_visualizer();
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrack {
    path: PathBuf,
    title: String,
    artist: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    duration: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStatus {
    playing: bool,
    state: c_int,
    current: f64,
    duration: f64,
    volume: c_int,
    advanced: bool,
}

pub(crate) fn selected_audio(app: &AppHandle, path: &Path) -> AppResult<()> {
    let extensions: Vec<String> =
        serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if !path.is_absolute()
        || !extensions
            .iter()
            .any(|value| value.eq_ignore_ascii_case(extension))
        || !app.asset_protocol_scope().is_allowed(path)
        || !path.is_file()
    {
        return Err(AppError::invalid(
            "请通过文件选择器打开受支持的本地音频文件",
        ));
    }
    Ok(())
}

impl AudioTrack {
    fn read(path: PathBuf, a: &Audio) -> Self {
        Self {
            title: a.tag("title").unwrap_or_else(|| {
                path.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            }),
            artist: a.tag("artist"),
            album: a.tag("album"),
            genre: a.tag("genre"),
            duration: a.duration(),
            path,
        }
    }
}

// Fetch artwork separately so an absent or slow cover never stalls playback.
#[tauri::command]
pub async fn audio_cover(
    app: AppHandle,
    player: State<'_, NativePlayer>,
    path: PathBuf,
) -> AppResult<Option<String>> {
    selected_audio(&app, &path)?;
    let mut command = Command::new(player.visualizer_program()?);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let future = command
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            "scale=640:640:force_original_aspect_ratio=decrease",
            "-threads",
            "1",
            "-c:v",
            "mjpeg",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    if let Ok(Ok(result)) = tokio::time::timeout(std::time::Duration::from_secs(5), future).await {
        if result.status.success()
            && result.stdout.starts_with(&[0xff, 0xd8, 0xff])
            && result.stdout.len() <= 2 << 20
        {
            return Ok(Some(format!(
                "data:image/jpeg;base64,{}",
                STANDARD.encode(result.stdout)
            )));
        }
    }
    Ok(None)
}

#[tauri::command]
pub async fn open_local_audio(
    app: AppHandle,
    player: State<'_, NativePlayer>,
    path: PathBuf,
    fade_ms: Option<u64>,
    volume: Option<i32>,
) -> AppResult<AudioTrack> {
    selected_audio(&app, &path)?;
    player.stop_visualizer();
    let (serial, device) = {
        let mut mix = player.lock()?;
        mix.serial = mix.serial.wrapping_add(1);
        mix.clear_tail();
        mix.volume = volume.unwrap_or(mix.volume).clamp(0, 100);
        if fade_ms == Some(0) && mix.queued.as_ref() == Some(&path) && mix.audio()?.advanced() {
            mix.audio()?.queue(None)?;
            mix.queued = None;
            mix.path = Some(path.clone());
            return Ok(AudioTrack::read(path, mix.audio()?));
        }
        if mix.queued.take().is_some() {
            mix.audio()?.queue(None)?;
        }
        (mix.serial, mix.device.clone())
    };
    let file = path.clone();
    let audio = tokio::task::spawn_blocking(move || Audio::open(&file, false, &device))
        .await
        .map_err(|_| AppError::internal("音频加载中断"))??;
    let mut mix = player.lock()?;
    if serial != mix.serial {
        return Err(AppError::busy("已切换歌曲"));
    }
    let track = AudioTrack::read(path.clone(), &audio);
    mix.activate(&app, audio, fade_ms)?;
    mix.path = Some(path);
    Ok(track)
}

#[tauri::command]
pub fn audio_play(player: State<'_, NativePlayer>) -> AppResult<()> {
    player.lock()?.audio()?.pause(false)
}

#[tauri::command]
pub fn audio_pause(player: State<'_, NativePlayer>, paused: bool) -> AppResult<()> {
    let mut mix = player.lock()?;
    mix.clear_tail();
    mix.audio()?.pause(paused)
}

#[tauri::command]
pub fn audio_seek(player: State<'_, NativePlayer>, seconds: f64) -> AppResult<()> {
    if !seconds.is_finite() || seconds < 0. {
        return Err(AppError::invalid("音频跳转时间无效"));
    }
    let mut mix = player.lock()?;
    mix.clear_tail();
    mix.audio()?.seek(seconds)
}

#[tauri::command]
pub fn audio_set_volume(player: State<'_, NativePlayer>, volume: c_int) -> AppResult<()> {
    if !(0..=100).contains(&volume) {
        return Err(AppError::invalid("音量范围应为 0 到 100"));
    }
    let mut mix = player.lock()?;
    mix.volume = volume;
    if mix.mix() {
        return Ok(());
    }
    mix.audio()?.volume(volume)
}

#[tauri::command]
pub fn audio_status(player: State<'_, NativePlayer>) -> AppResult<AudioStatus> {
    let mix = player.lock()?;
    let a = mix.audio()?;
    let state = a.state();
    Ok(AudioStatus {
        playing: state == 3,
        state,
        current: a.position(),
        duration: a.duration(),
        volume: mix.volume,
        advanced: mix.queued.is_some() && a.advanced(),
    })
}

#[tauri::command]
pub fn audio_stop(player: State<'_, NativePlayer>) -> AppResult<()> {
    player.stop_visualizer();
    let mut mix = player.lock()?;
    mix.serial = mix.serial.wrapping_add(1);
    mix.clear_tail();
    mix.current = None;
    mix.queued = None;
    mix.path = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frequency: f32) -> Vec<f32> {
        (0..SPECTRUM_FFT)
            .map(|index| {
                0.01 * (std::f32::consts::TAU * frequency * index as f32 / SPECTRUM_RATE).sin()
            })
            .collect()
    }

    fn loudest_band(levels: &[f32]) -> usize {
        levels
            .iter()
            .enumerate()
            .max_by(|left, right| left.1.total_cmp(right.1))
            .unwrap()
            .0
    }

    #[test]
    fn waveform_preserves_sign_and_uses_only_the_newest_samples() {
        let mut window = vec![1.0; SPECTRUM_FFT];
        window[SPECTRUM_FFT - SPECTRUM_HOP..].fill(0.0);
        window[SPECTRUM_FFT - 4..].copy_from_slice(&[-1.0, -0.5, 0.0, 0.5]);
        let points = waveform_points(&window);
        assert_eq!(points.len(), 100);
        assert_eq!(points[0], 0.0);
        assert_eq!(points[99], -0.25);
    }

    #[test]
    fn spectrum_separates_silence_from_audible_tone() {
        let analyzer = Analyzer::new();
        let silence = analyzer.levels(&vec![0.0; SPECTRUM_FFT]);
        let music = analyzer.levels(&tone(440.0));
        assert_eq!(silence.len(), SPECTRUM_BANDS);
        assert!(silence.iter().all(|level| *level <= 0.03));
        assert!(music.iter().any(|level| *level > 0.5));
    }

    #[test]
    fn spectrum_bands_follow_frequency_across_the_whole_range() {
        let analyzer = Analyzer::new();
        for frequency in [60.0, 200.0, 800.0, 2500.0, 5000.0, 6500.0] {
            let expected = SPECTRUM_BANDS as f32 * (frequency / SPECTRUM_LOW_HZ).ln()
                / (SPECTRUM_HIGH_HZ / SPECTRUM_LOW_HZ).ln();
            let levels = analyzer.levels(&tone(frequency));
            let peak = loudest_band(&levels);
            assert!(
                levels[peak] < 1.0,
                "{frequency} Hz saturates the meter, so the peak band is ambiguous"
            );
            let found = peak as f32 + 0.5;
            assert!(
                (found - expected).abs() <= 2.0,
                "{frequency} Hz landed in band {found}, expected near {expected}"
            );
        }
    }

    #[test]
    fn visualizer_finds_ffmpeg_bundled_beside_the_app_executable() {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join(crate::paths::exe("bilingual-player"));
        let ffmpeg = directory.path().join(crate::paths::exe("ffmpeg"));
        std::fs::write(&executable, b"player").unwrap();
        std::fs::write(&ffmpeg, b"ffmpeg").unwrap();
        assert_eq!(
            bundled_ffmpeg(Path::new("missing/ffmpeg"), &executable),
            Some(ffmpeg)
        );
    }

    #[test]
    fn serialized_audio_status_uses_frontend_field_names() {
        let status = AudioStatus {
            playing: true,
            state: 3,
            current: 2.5,
            duration: 60.0,
            advanced: false,
            volume: 80,
        };
        let json = serde_json::to_value(status).unwrap();
        assert_eq!(json["playing"], true);
        assert_eq!(json["current"], 2.5);
        assert_eq!(json["duration"], 60.0);
        assert_eq!(json["volume"], 80);
    }
}
