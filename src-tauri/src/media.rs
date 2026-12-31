use crate::error::{AppError, AppResult};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use libloading::Library;
use serde::Serialize;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::process::Stdio;
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tokio::io::{AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::task::AbortHandle;

pub mod mixer;
pub mod gapless;
pub mod output;

type Instance = *mut c_void;
type Media = *mut c_void;
type MediaPlayer = *mut c_void;
type New = unsafe extern "C" fn(c_int, *const *const c_char) -> Instance;
type Release = unsafe extern "C" fn(Instance);
type NewMedia = unsafe extern "C" fn(Instance, *const c_char) -> Media;
type MediaRelease = unsafe extern "C" fn(Media);
type Parse = unsafe extern "C" fn(Media);
type MediaDuration = unsafe extern "C" fn(Media) -> i64;
type GetMeta = unsafe extern "C" fn(Media, c_int) -> *mut c_char;
type Free = unsafe extern "C" fn(*mut c_void);
type NewPlayer = unsafe extern "C" fn(Instance) -> MediaPlayer;
type PlayerRelease = unsafe extern "C" fn(MediaPlayer);
type SetMedia = unsafe extern "C" fn(MediaPlayer, Media);
type Play = unsafe extern "C" fn(MediaPlayer) -> c_int;
type SetPause = unsafe extern "C" fn(MediaPlayer, c_int);
type Stop = unsafe extern "C" fn(MediaPlayer);
type IsPlaying = unsafe extern "C" fn(MediaPlayer) -> c_int;
type GetState = unsafe extern "C" fn(MediaPlayer) -> c_int;
type GetTime = unsafe extern "C" fn(MediaPlayer) -> i64;
type GetLength = unsafe extern "C" fn(MediaPlayer) -> i64;
type SetTime = unsafe extern "C" fn(MediaPlayer, i64);
type SetVolume = unsafe extern "C" fn(MediaPlayer, c_int) -> c_int;
type GetVolume = unsafe extern "C" fn(MediaPlayer) -> c_int;

struct Api {
    new: New,
    release: Release,
    new_media: NewMedia,
    media_release: MediaRelease,
    parse: Parse,
    parse_async: Parse,
    new_eq: unsafe extern "C" fn() -> *mut c_void,
    free_eq: unsafe extern "C" fn(*mut c_void),
    preamp: unsafe extern "C" fn(*mut c_void, f32) -> c_int,
    band: unsafe extern "C" fn(*mut c_void, f32, u32) -> c_int,
    set_eq: unsafe extern "C" fn(MediaPlayer, *mut c_void) -> c_int,
    media_duration: MediaDuration,
    get_meta: GetMeta,
    free: Free,
    new_player: NewPlayer,
    player_release: PlayerRelease,
    set_media: SetMedia,
    play: Play,
    set_pause: SetPause,
    stop: Stop,
    is_playing: IsPlaying,
    get_state: GetState,
    get_time: GetTime,
    get_length: GetLength,
    set_time: SetTime,
    set_volume: SetVolume,
    get_volume: GetVolume,
    devices: unsafe extern "C" fn(MediaPlayer) -> *mut output::Device,
    free_devices: unsafe extern "C" fn(*mut output::Device),
    route: unsafe extern "C" fn(MediaPlayer, *const c_char, *const c_char),
}

pub(crate) struct Vlc {
    _library: Library,
    _core_library: Library,
    api: Api,
    instance: Instance,
    player: MediaPlayer,
    tail: Option<mixer::Tail>,
    primed: Option<(PathBuf, Media)>,
    path: Option<PathBuf>,
    serial: u64,
    volume: i32,
    device: Option<CString>,
}

unsafe impl Send for Vlc {}

pub fn configure_plugin_paths(directory: &Path) {
    let plugins = if cfg!(debug_assertions) {
        std::env::var_os("PLAYER_VLC_PLUGIN_PATH").map(PathBuf::from)
    } else {
        None
    };
    std::env::set_var("VLC_PLUGIN_PATH", plugins.unwrap_or_else(|| directory.join("plugins")));
    #[cfg(target_os = "macos")]
    std::env::set_var("VLC_DATA_PATH", directory.join("share"));
}

impl Vlc {
    pub(crate) fn load(bundled_directory: &Path) -> Result<Self, String> {
        let bundled_library = if cfg!(windows) {
            bundled_directory.join("libvlc.dll")
        } else {
            bundled_directory.join("lib/libvlc.dylib")
        };
        let library_path = if cfg!(debug_assertions) {
            std::env::var_os("PLAYER_VLC_LIBRARY").map(PathBuf::from).unwrap_or(bundled_library)
        } else {
            bundled_library
        };
        if !library_path.is_file() {
            return Err("安装包没有包含 LibVLC，请重新安装桌面版".into());
        }
        let bundled_core = if cfg!(windows) {
            bundled_directory.join("libvlccore.dll")
        } else {
            bundled_directory.join("lib/libvlccore.dylib")
        };
        let core_path = if cfg!(debug_assertions) {
            std::env::var_os("PLAYER_VLC_CORE_LIBRARY").map(PathBuf::from).unwrap_or(bundled_core)
        } else {
            bundled_core
        };
        let core_library = unsafe { Library::new(&core_path) }
            .map_err(|_| "LibVLC 核心库无法加载，请重新安装桌面版".to_string())?;
        let library = unsafe { Library::new(&library_path) }
            .map_err(|_| "LibVLC 或其系统依赖无法加载，请重新安装桌面版".to_string())?;
        unsafe fn symbol<T: Copy>(library: &Library, name: &[u8]) -> Result<T, String> {
            library
                .get::<T>(name)
                .map(|value| *value)
                .map_err(|_| "安装包中的 LibVLC 接口不完整".to_string())
        }
        let api = unsafe {
            Api {
                new: symbol(&library, b"libvlc_new\0")?,
                release: symbol(&library, b"libvlc_release\0")?,
                new_media: symbol(&library, b"libvlc_media_new_location\0")?,
                media_release: symbol(&library, b"libvlc_media_release\0")?,
                parse_async: symbol(&library, b"libvlc_media_parse_async\0")?,
                new_eq: symbol(&library, b"libvlc_audio_equalizer_new\0")?,
                free_eq: symbol(&library, b"libvlc_audio_equalizer_release\0")?,
                preamp: symbol(&library, b"libvlc_audio_equalizer_set_preamp\0")?,
                band: symbol(&library, b"libvlc_audio_equalizer_set_amp_at_index\0")?,
                set_eq: symbol(&library, b"libvlc_media_player_set_equalizer\0")?,
                parse: symbol(&library, b"libvlc_media_parse\0")?,
                media_duration: symbol(&library, b"libvlc_media_get_duration\0")?,
                get_meta: symbol(&library, b"libvlc_media_get_meta\0")?,
                free: symbol(&library, b"libvlc_free\0")?,
                new_player: symbol(&library, b"libvlc_media_player_new\0")?,
                player_release: symbol(&library, b"libvlc_media_player_release\0")?,
                set_media: symbol(&library, b"libvlc_media_player_set_media\0")?,
                play: symbol(&library, b"libvlc_media_player_play\0")?,
                set_pause: symbol(&library, b"libvlc_media_player_set_pause\0")?,
                stop: symbol(&library, b"libvlc_media_player_stop\0")?,
                is_playing: symbol(&library, b"libvlc_media_player_is_playing\0")?,
                get_state: symbol(&library, b"libvlc_media_player_get_state\0")?,
                get_time: symbol(&library, b"libvlc_media_player_get_time\0")?,
                get_length: symbol(&library, b"libvlc_media_player_get_length\0")?,
                set_time: symbol(&library, b"libvlc_media_player_set_time\0")?,
                set_volume: symbol(&library, b"libvlc_audio_set_volume\0")?,
                devices: symbol(&library, b"libvlc_audio_output_device_enum\0")?,
                free_devices: symbol(&library, b"libvlc_audio_output_device_list_release\0")?,
                route: symbol(&library, b"libvlc_audio_output_device_set\0")?,
                get_volume: symbol(&library, b"libvlc_audio_get_volume\0")?,
            }
        };
        let options = [
            CString::new("--no-video").unwrap(),
            CString::new("--no-video-title-show").unwrap(),
            CString::new("--ignore-config").unwrap(),
            CString::new("--no-metadata-network-access").unwrap(),
            CString::new("--quiet").unwrap(),
        ];
        let arguments: Vec<*const c_char> = options.iter().map(|value| value.as_ptr()).collect();
        let instance = unsafe { (api.new)(arguments.len() as c_int, arguments.as_ptr()) };
        if instance.is_null() {
            return Err("LibVLC 初始化失败，请重装播放器".into());
        }
        let player = unsafe { (api.new_player)(instance) };
        if player.is_null() {
            unsafe { (api.release)(instance) };
            return Err("LibVLC 音频播放器初始化失败".into());
        }
        Ok(Self { _library: library, _core_library: core_library, api, instance, player, tail: None, primed: None, path: None, serial: 0, volume: 80, device: None })
    }

    fn file_media(&self, path: &Path) -> AppResult<Media> {
        // Windows canonicalize() 会产生 \\?\C:\… 路径。用 file URL 传递给 VLC，
        // 同时保留本地文件名中的中文、空格、# 和 %。
        let location = file_location(path)?;
        let media = unsafe { (self.api.new_media)(self.instance, location.as_ptr()) };
        if media.is_null() {
            return Err(AppError::invalid("LibVLC 无法识别此音频文件"));
        }
        Ok(media)
    }

    fn parse_file(&self, path: &Path) -> AppResult<Media> {
        let media = self.file_media(path)?;
        unsafe { (self.api.parse)(media) };
        Ok(media)
    }

    pub(crate) fn read_tags(&self, path: &Path) -> AppResult<[Option<String>; 6]> {
        let media = self.parse_file(path)?;
        let tags = [0, 1, 4, 23, 24, 5].map(|key| {
            self.metadata(media, key).map(|v| v.trim().chars().take(512).collect())
        });
        unsafe { (self.api.media_release)(media) };
        Ok(tags)
    }

    fn metadata(&self, media: Media, kind: c_int) -> Option<String> {
        let value = unsafe { (self.api.get_meta)(media, kind) };
        if value.is_null() {
            return None;
        }
        let text = unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned();
        unsafe { (self.api.free)(value.cast()) };
        (!text.trim().is_empty()).then_some(text)
    }
}

fn file_location(path: &Path) -> AppResult<CString> {
    let url = url::Url::from_file_path(path)
        .map_err(|_| AppError::invalid("音频路径编码无法识别"))?;
    CString::new(url.as_str()).map_err(|_| AppError::invalid("音频路径包含无效字符"))
}

/// 在发布构建中实际加载动态库和解复用插件，无需声卡或模型。
pub fn check_bundled_audio() -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let base = executable.parent().ok_or("找不到播放器安装目录")?;
    let directory = if cfg!(target_os = "macos") {
        base.join("../Resources/runtime/vlc")
    } else {
        base.join("runtime/vlc")
    };
    configure_plugin_paths(&directory);
    let vlc = Vlc::load(&directory)?;
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let sample = temp.path().join("播放器 自检 #100%.wav");
    // 1 秒，8000 Hz，单声道 8 位无符号 PCM 静音。
    let mut wav = b"RIFF\x64\x1f\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data\x40\x1f\0\0".to_vec();
    wav.resize(44 + 8000, 128);
    std::fs::write(&sample, wav).map_err(|e| e.to_string())?;
    let media = vlc.parse_file(&sample.canonicalize().map_err(|e| e.to_string())?)
        .map_err(|error| error.message)?;
    let duration = unsafe { (vlc.api.media_duration)(media) };
    unsafe { (vlc.api.media_release)(media) };
    if duration <= 0 {
        return Err("LibVLC 无法读取自检音频的时长，请检查插件目录".into());
    }
    Ok(())
}

fn embedded_artwork(uri: &str) -> Option<String> {
    let url = url::Url::parse(uri).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    let path = url.to_file_path().ok()?;
    let metadata = std::fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > 8 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let (mime, valid) = match bytes.as_slice() {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => ("image/png", true),
        [0xff, 0xd8, 0xff, ..] => ("image/jpeg", true),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => ("image/gif", true),
        [b'R', b'I', b'F', b'F', .., b'W', b'E', b'B', b'P'] if bytes.len() >= 12 => ("image/webp", true),
        _ => ("", false),
    };
    valid.then(|| format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

impl Drop for Vlc {
    fn drop(&mut self) {
        self.clear_tail();
        self.clear_prime();
        unsafe {
            (self.api.stop)(self.player);
            (self.api.player_release)(self.player);
            (self.api.release)(self.instance);
        }
    }
}

pub struct NativePlayer {
    vlc: Mutex<Option<Vlc>>,
    unavailable: Option<String>,
    ffmpeg: PathBuf,
    visualizer: Mutex<Option<AbortHandle>>,
}

impl NativePlayer {
    pub fn new(directory: &Path, ffmpeg: PathBuf) -> Self {
        match Vlc::load(directory) {
            Ok(vlc) => Self { vlc: Mutex::new(Some(vlc)), unavailable: None, ffmpeg, visualizer: Mutex::new(None) },
            Err(error) => Self { vlc: Mutex::new(None), unavailable: Some(error), ffmpeg, visualizer: Mutex::new(None) },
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
            return crate::paths::which("ffmpeg", &["/opt/homebrew/bin".into(), "/usr/local/bin".into()])
                .ok_or_else(|| AppError::unavailable("未找到 FFmpeg，无法显示实时音频频谱"));
        }
        Err(AppError::unavailable("安装包缺少 FFmpeg，无法显示实时音频频谱"))
    }

    fn lock(&self) -> AppResult<std::sync::MutexGuard<'_, Option<Vlc>>> {
        let player = self.vlc.lock().map_err(|_| AppError::internal("音频内核状态异常"))?;
        if player.is_none() {
            return Err(AppError::unavailable(self.unavailable.as_deref().unwrap_or("LibVLC 不可用")));
        }
        Ok(player)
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
            .map(|index| 0.5 - 0.5 * (std::f32::consts::TAU * index as f32 / SPECTRUM_FFT as f32).cos())
            .collect();
        let bin_hz = SPECTRUM_RATE / SPECTRUM_FFT as f32;
        let edge = |index: usize| {
            SPECTRUM_LOW_HZ * (SPECTRUM_HIGH_HZ / SPECTRUM_LOW_HZ).powf(index as f32 / SPECTRUM_BANDS as f32)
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
        let mut real: Vec<f32> = samples.iter().zip(&self.hann).map(|(sample, weight)| sample * weight).collect();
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
                let product_real = real[lower] * twiddle_real - imaginary[lower] * twiddle_imaginary;
                let product_imaginary = real[lower] * twiddle_imaginary + imaginary[lower] * twiddle_real;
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
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-re", "-ss"])
        .arg(format!("{seconds:.3}"))
        .args(["-protocol_whitelist", "file,pipe"])
        .arg("-i")
        .arg(&path)
        .args(["-map", "0:a:0", "-vn", "-ac", "1", "-ar", "16000", "-f", "s16le", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| AppError::unavailable("无法启动实时音频频谱分析"))?;
    let stdout = child.stdout.take().ok_or_else(|| AppError::internal("频谱音频流不可用"))?;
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
            for (slot, pair) in window[SPECTRUM_FFT - SPECTRUM_HOP..].iter_mut().zip(bytes.chunks_exact(2)) {
                *slot = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0;
            }
            let frame = if waveform { waveform_points(&window) } else { analyzer.levels(&window) };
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
    artwork: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStatus {
    playing: bool,
    state: c_int,
    current: f64,
    duration: f64,
    volume: c_int,
}

pub(crate) fn selected_audio(app: &AppHandle, path: &Path) -> AppResult<()> {
    let extensions: Vec<String> = serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
    let extension = path.extension().and_then(|value| value.to_str()).unwrap_or("");
    if !path.is_absolute()
        || !extensions.iter().any(|value| value.eq_ignore_ascii_case(extension))
        || !app.asset_protocol_scope().is_allowed(path)
        || !path.is_file()
    {
        return Err(AppError::invalid("请通过文件选择器打开受支持的本地音频文件"));
    }
    Ok(())
}

#[tauri::command]
pub fn open_local_audio(
    app: AppHandle,
    player: State<'_, NativePlayer>,
    path: PathBuf,
    fade_ms: Option<u64>,
    volume: Option<i32>,
    inspect_only: Option<bool>,
) -> AppResult<AudioTrack> {
    selected_audio(&app, &path)?;
    player.stop_visualizer();
    let mut guard = player.lock()?;
    let vlc = guard.as_mut().unwrap();
    let media = if vlc.primed.as_ref().is_some_and(|(p, _)| p == &path) {
        vlc.primed.take().unwrap().1
    } else {
        vlc.clear_prime();
        vlc.parse_file(&path)?
    };
    vlc.volume = volume.unwrap_or(vlc.volume).clamp(0, 100);
    let fallback = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("本地音频")
        .to_string();
    let track = AudioTrack {
        path,
        title: vlc.metadata(media, 0).unwrap_or(fallback),
        artist: vlc.metadata(media, 1),
        album: vlc.metadata(media, 4),
        genre: vlc.metadata(media, 2),
        duration: (unsafe { (vlc.api.media_duration)(media) }.max(0)) as f64 / 1000.0,
        artwork: vlc.metadata(media, 15).and_then(|uri| embedded_artwork(&uri)),
    };
    if inspect_only == Some(true) {
        unsafe { (vlc.api.media_release)(media) };
        return Ok(track);
    }
    vlc.activate(&app, media, fade_ms)?;
    vlc.path = Some(track.path.clone());
    Ok(track)
}

#[tauri::command]
pub fn audio_play(player: State<'_, NativePlayer>) -> AppResult<()> {
    let guard = player.lock()?;
    let vlc = guard.as_ref().unwrap();
    if unsafe { (vlc.api.play)(vlc.player) } < 0 {
        return Err(AppError::unavailable("无法播放此音频文件"));
    }
    Ok(())
}

#[tauri::command]
pub fn audio_pause(player: State<'_, NativePlayer>, paused: bool) -> AppResult<()> {
    let mut guard = player.lock()?;
    let vlc = guard.as_mut().unwrap();
    vlc.clear_tail();
    unsafe { (vlc.api.set_pause)(vlc.player, if paused { 1 } else { 0 }) };
    Ok(())
}

#[tauri::command]
pub fn audio_seek(player: State<'_, NativePlayer>, seconds: f64) -> AppResult<()> {
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(AppError::invalid("音频跳转时间无效"));
    }
    let mut guard = player.lock()?;
    let vlc = guard.as_mut().unwrap();
    vlc.clear_tail();
    unsafe { (vlc.api.set_time)(vlc.player, (seconds * 1000.0) as i64) };
    Ok(())
}

#[tauri::command]
pub fn audio_set_volume(player: State<'_, NativePlayer>, volume: c_int) -> AppResult<()> {
    if !(0..=100).contains(&volume) {
        return Err(AppError::invalid("音量范围应为 0 到 100"));
    }
    let mut guard = player.lock()?;
    let vlc = guard.as_mut().unwrap();
    vlc.volume = volume;
    if vlc.mix() { return Ok(()); }
    if unsafe { (vlc.api.set_volume)(vlc.player, volume) } < 0 {
        return Err(AppError::unavailable("无法设置音量"));
    }
    Ok(())
}

#[tauri::command]
pub fn audio_status(player: State<'_, NativePlayer>) -> AppResult<AudioStatus> {
    let guard = player.lock()?;
    let vlc = guard.as_ref().unwrap();
    unsafe {
        Ok(AudioStatus {
            playing: (vlc.api.is_playing)(vlc.player) != 0,
            state: (vlc.api.get_state)(vlc.player),
            current: ((vlc.api.get_time)(vlc.player).max(0)) as f64 / 1000.0,
            duration: ((vlc.api.get_length)(vlc.player).max(0)) as f64 / 1000.0,
            volume: (vlc.api.get_volume)(vlc.player),
        })
    }
}

#[tauri::command]
pub fn audio_stop(player: State<'_, NativePlayer>) -> AppResult<()> {
    player.stop_visualizer();
    let mut guard = player.lock()?;
    let vlc = guard.as_mut().unwrap();
    vlc.clear_tail();
    vlc.clear_prime();
    vlc.path = None;
    unsafe { (vlc.api.stop)(vlc.player) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vlc_file_locations_escape_special_characters() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().canonicalize().unwrap().join("歌曲 #100%.wav");
        let uri = file_location(&path).unwrap();
        let text = uri.to_str().unwrap();
        assert!(text.starts_with("file:///"));
        assert!(text.ends_with("%E6%AD%8C%E6%9B%B2%20%23100%25.wav"));
        assert!(!text.contains('?'));
        assert!(!text.contains('\\'));
    }

    #[test]
    fn missing_libvlc_does_not_prevent_application_startup() {
        let player = NativePlayer::new(Path::new("missing-vlc"), PathBuf::from("missing-ffmpeg"));
        assert!(player.lock().is_err());
    }

    fn tone(frequency: f32) -> Vec<f32> {
        (0..SPECTRUM_FFT)
            .map(|index| 0.01 * (std::f32::consts::TAU * frequency * index as f32 / SPECTRUM_RATE).sin())
            .collect()
    }

    fn loudest_band(levels: &[f32]) -> usize {
        levels.iter().enumerate().max_by(|left, right| left.1.total_cmp(right.1)).unwrap().0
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
            assert!(levels[peak] < 1.0, "{frequency} Hz saturates the meter, so the peak band is ambiguous");
            let found = peak as f32 + 0.5;
            assert!((found - expected).abs() <= 2.0, "{frequency} Hz landed in band {found}, expected near {expected}");
        }
    }

    #[test]
    fn visualizer_finds_ffmpeg_bundled_beside_the_app_executable() {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join(crate::paths::exe("bilingual-player"));
        let ffmpeg = directory.path().join(crate::paths::exe("ffmpeg"));
        std::fs::write(&executable, b"player").unwrap();
        std::fs::write(&ffmpeg, b"ffmpeg").unwrap();
        assert_eq!(bundled_ffmpeg(Path::new("missing/ffmpeg"), &executable), Some(ffmpeg));
    }

    #[test]
    fn serialized_audio_status_uses_frontend_field_names() {
        let status = AudioStatus { playing: true, state: 3, current: 2.5, duration: 60.0, volume: 80 };
        let json = serde_json::to_value(status).unwrap();
        assert_eq!(json["playing"], true);
        assert_eq!(json["current"], 2.5);
        assert_eq!(json["duration"], 60.0);
        assert_eq!(json["volume"], 80);
    }

    #[test]
    fn artwork_is_embedded_only_for_small_local_images() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cover.png");
        std::fs::write(&path, [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]).unwrap();
        let artwork = embedded_artwork(&url::Url::from_file_path(path).unwrap().to_string()).unwrap();
        assert!(artwork.starts_with("data:image/png;base64,"));
        assert!(embedded_artwork("https://example.com/cover.jpg").is_none());
    }
}
