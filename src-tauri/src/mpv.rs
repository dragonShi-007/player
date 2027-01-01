//! Shared libmpv 2 client. Only validated local media and scoped readers can
//! supply input. No command strings or library paths come from the webview.
#[path = "mpv_audio.rs"]
pub mod audio;
#[cfg(target_os = "macos")]
#[path = "mpv_metal.rs"]
mod metal;
#[path = "mpv_stream.rs"]
mod stream;
#[cfg(any(windows, target_os = "macos"))]
use crate::mpv_surface::{Surface, Window};
#[cfg(not(any(windows, target_os = "macos")))]
struct Surface;

use crate::error::{AppError, AppResult};
use libloading::Library;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    ffi::{c_char, c_int, c_ulong, c_void, CStr, CString},
    path::{Path, PathBuf},
    ptr,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

type Ptr = *mut c_void;

// mpv invokes this callback under internal locks, possibly on a decoder
// thread. Publish only a hint: no mpv calls, locks, UI pointers or frame data.
// A simultaneous probe can at most wake the active renderer once more.
static FRAME_REVISION: AtomicU64 = AtomicU64::new(0);

extern "C" fn frame_changed(_: Ptr) {
    FRAME_REVISION.fetch_add(1, Ordering::Relaxed);
}

pub fn frame_revision() -> u64 {
    FRAME_REVISION.load(Ordering::Relaxed)
}

#[repr(C)]
struct Param {
    kind: c_int,
    data: Ptr,
}
#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    userdata: u64,
    data: Ptr,
}

struct Api {
    _library: Library,
    create: unsafe extern "C" fn() -> Ptr,
    init: unsafe extern "C" fn(Ptr) -> c_int,
    destroy: unsafe extern "C" fn(Ptr),
    option: unsafe extern "C" fn(Ptr, *const c_char, *const c_char) -> c_int,
    command: unsafe extern "C" fn(Ptr, *const *const c_char) -> c_int,
    get: unsafe extern "C" fn(Ptr, *const c_char) -> *mut c_char,
    free: unsafe extern "C" fn(Ptr),
    wait: unsafe extern "C" fn(Ptr, f64) -> *const Event,
    render_create: unsafe extern "C" fn(*mut Ptr, Ptr, *mut Param) -> c_int,
    render_notify: unsafe extern "C" fn(Ptr, Option<extern "C" fn(Ptr)>, Ptr),
    render_update: unsafe extern "C" fn(Ptr) -> u64,
    render: unsafe extern "C" fn(Ptr, *mut Param) -> c_int,
    render_free: unsafe extern "C" fn(Ptr),
}

fn candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("DAOWAVE_MPV_LIBRARY")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        paths.push(path);
    }
    if let Ok(exe) = std::env::current_exe() {
        let dir = exe.parent().unwrap();
        if cfg!(windows) {
            paths.push(dir.join("mpv/libmpv-2.dll"));
        } else if cfg!(target_os = "macos") {
            paths.push(dir.join("../Frameworks/libmpv.2.dylib"));
        }
    }
    #[cfg(debug_assertions)]
    {
        let file = if cfg!(windows) {
            "libmpv-2.dll"
        } else {
            "libmpv.2.dylib"
        };
        if let Some(dir) = std::env::var_os("DAOWAVE_MPV_BUNDLE") {
            paths.push(PathBuf::from(dir).join(file));
        }
        let target = if cfg!(windows) {
            "win32-x64"
        } else if cfg!(target_arch = "aarch64") {
            "darwin-arm64"
        } else {
            "darwin-x64"
        };
        paths.push(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../.runtime-cache/mpv")
                .join(target)
                .join(file),
        );
    }
    #[cfg(all(debug_assertions, target_os = "macos"))]
    for prefix in ["/opt/homebrew", "/usr/local"] {
        paths.push(Path::new(prefix).join("opt/mpv/lib/libmpv.2.dylib"));
        paths.push(Path::new(prefix).join("lib/libmpv.2.dylib"));
    }
    paths
}

unsafe fn load(path: &Path) -> Option<Api> {
    #[cfg(windows)]
    let lib: Library = libloading::os::windows::Library::load_with_flags(path, 0x100 | 0x800)
        .ok()?
        .into();
    #[cfg(not(windows))]
    let lib = Library::new(path).ok()?;
    let version = lib
        .get::<unsafe extern "C" fn() -> c_ulong>(b"mpv_client_api_version\0")
        .ok()?();
    if version >> 16 != 2 {
        return None;
    }
    macro_rules! symbol {
        ($name:literal) => {
            *lib.get(concat!("mpv_", $name, "\0").as_bytes()).ok()?
        };
    }
    Some(Api {
        create: symbol!("create"),
        init: symbol!("initialize"),
        destroy: symbol!("terminate_destroy"),
        option: symbol!("set_option_string"),
        command: symbol!("command"),
        get: symbol!("get_property_string"),
        free: symbol!("free"),
        wait: symbol!("wait_event"),
        render_create: symbol!("render_context_create"),
        render_notify: symbol!("render_context_set_update_callback"),
        render_update: symbol!("render_context_update"),
        render: symbol!("render_context_render"),
        render_free: symbol!("render_context_free"),
        _library: lib,
    })
}

fn api() -> AppResult<&'static Api> {
    // Keep loaded code resident until exit, including audio driver callbacks.
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        candidates()
            .iter()
            .filter(|p| p.is_file())
            .find_map(|p| unsafe { load(p) })
    })
    .as_ref()
    .ok_or_else(|| AppError::unavailable("未检测到兼容的 libmpv 2 运行库"))
}
pub fn available() -> bool {
    api().is_ok()
}

struct Handle {
    metal: bool,
    raw: Ptr,
    api: &'static Api,
    surface: Option<Surface>,
    reader: Option<Box<Arc<crate::vault::reader::Reader>>>,
}
// The client API is thread-safe. Only the render thread touches the context.
// Arc prevents terminate_destroy until render_context_free has completed.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { (self.api.destroy)(self.raw) }
    }
}
pub(crate) fn failed() -> AppError {
    AppError::unavailable("libmpv 无法解码此视频或音轨")
}
// Some packaged builds omit Lua and its options. Never ignore malformed
// values or an unknown option affecting input restrictions or GPU selection.
fn check_option(name: &str, value: &str, result: c_int) -> AppResult<()> {
    const OPTION_NOT_FOUND: c_int = -5;
    if result == OPTION_NOT_FOUND
        && value == "no"
        && matches!(name, "load-scripts" | "ytdl" | "osc")
    {
        return Ok(());
    }
    checked(result)
        .map_err(|_| AppError::unavailable(format!("libmpv 设置选项 {name} 失败（{result}）")))
}
fn checked(result: c_int) -> AppResult<()> {
    if result < 0 {
        Err(failed())
    } else {
        Ok(())
    }
}
impl Handle {
    fn new(video: bool, silent: bool) -> AppResult<Self> {
        Self::with_output(video, silent, None)
    }
    fn with_output(video: bool, silent: bool, surface: Option<Surface>) -> AppResult<Self> {
        let api = api()?;
        let raw = unsafe { (api.create)() };
        if raw.is_null() {
            return Err(AppError::unavailable("无法创建 libmpv 实例"));
        }
        let handle = Self {
            raw,
            metal: false,
            api,
            reader: None,
            surface,
        };
        for (name, value) in [
            ("config", "no"),
            ("load-scripts", "no"),
            ("ytdl", "no"),
            ("access-references", "no"),
            ("autoload-files", "no"),
            ("cover-art-auto", "no"),
            // Restrict both the AVIO transport and the demuxer. This also
            // applies to metadata probes and queued gapless music.
            ("stream-lavf-o", "protocol_whitelist=file"),
            ("sub-auto", "no"),
            ("audio-file-auto", "no"),
            ("sid", "no"),
            ("osd-level", "0"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("vo", if video { "libmpv" } else { "null" }),
            ("hwdec", "auto-copy"),
            ("pause", "yes"),
            ("keep-open", "yes"),
            ("cache-on-disk", "no"),
            ("demuxer-max-bytes", "64MiB"),
            ("demuxer-max-back-bytes", "16MiB"),
            ("demuxer-lavf-o", "protocol_whitelist=file"),
        ] {
            handle.option(name, value)?;
        }
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(target) = &handle.surface {
            let windows = cfg!(windows);
            handle.option("wid", &target.wid())?;
            for (name, value) in [
                ("vo", if windows { "gpu-next" } else { "gpu" }),
                ("gpu-api", if windows { "d3d11" } else { "opengl" }),
                ("gpu-context", if windows { "d3d11" } else { "cocoa" }),
                ("hwdec", if windows { "d3d11va" } else { "videotoolbox" }),
                ("input-cursor", "no"),
                ("osc", "no"),
                ("target-prim", "bt.709"),
                ("target-trc", "srgb"),
                ("tone-mapping", "auto"),
                ("dither-depth", "auto"),
            ] {
                handle.option(name, value)?;
            }
        }
        #[cfg(target_os = "macos")]
        if video {
            // Bounded packet read-ahead, never a disk cache. The vault reader
            // overrides these limits and disables caching before loadfile.
            handle.option("demuxer-readahead-secs", "2")?;
            handle.option("demuxer-max-bytes", "96MiB")?;
            handle.option("vd-lavc-threads", "4")?;
            handle.option(
                "hwdec",
                if handle.surface.is_some() {
                    "videotoolbox,videotoolbox-copy"
                } else {
                    "videotoolbox-copy"
                },
            )?;
        }
        if !video {
            handle.option("vid", "no")?;
            handle.option("audio-display", "no")?;
            handle.option("replaygain", "no")?;
            handle.option("gapless-audio", "yes")?;
            handle.option("prefetch-playlist", "yes")?;
        }
        if silent || cfg!(test) {
            handle.option("ao", "null")?;
        }
        let result = unsafe { (api.init)(raw) };
        checked(result)
            .map_err(|_| AppError::unavailable(format!("libmpv 初始化失败（{result}）")))?;
        Ok(handle)
    }
    fn option(&self, key: &str, value: &str) -> AppResult<()> {
        let name = CString::new(key).unwrap();
        let text = CString::new(value).unwrap();
        let result = unsafe { (self.api.option)(self.raw, name.as_ptr(), text.as_ptr()) };
        check_option(key, value, result)
    }
    fn command(&self, args: &[&str]) -> AppResult<()> {
        let strings = args
            .iter()
            .map(|s| CString::new(*s))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| failed())?;
        let mut argv = strings.iter().map(|s| s.as_ptr()).collect::<Vec<_>>();
        argv.push(ptr::null());
        let result = unsafe { (self.api.command)(self.raw, argv.as_ptr()) };
        // Include only the operation, never paths, private routes or filter values.
        checked(result).map_err(|_| {
            let operation = match args {
                ["set", property, ..] => *property,
                [command, ..] => *command,
                _ => "command",
            };
            AppError::unavailable(format!("libmpv 执行 {operation} 失败（{result}）"))
        })
    }
    fn get(&self, key: &str) -> String {
        let key = CString::new(key).unwrap();
        unsafe {
            let p = (self.api.get)(self.raw, key.as_ptr());
            if p.is_null() {
                return String::new();
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (self.api.free)(p.cast());
            s
        }
    }
    fn number(&self, key: &str) -> f64 {
        self.get(key)
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .unwrap_or(0.)
    }
    fn outputs(&self) -> Vec<(String, String)> {
        (0..(self.number("audio-device-list/count") as usize).min(512))
            .filter_map(|i| {
                let name = self.get(&format!("audio-device-list/{i}/name"));
                if name.is_empty() || name == "auto" {
                    return None;
                }
                Some((
                    name,
                    self.get(&format!("audio-device-list/{i}/description")),
                ))
            })
            .collect()
    }
    fn route(&self, device: &str) -> AppResult<()> {
        self.command(&[
            "set",
            "audio-device",
            if device.is_empty() { "auto" } else { device },
        ])
    }
    fn statistics(&self) -> Value {
        json!({
            "decoder": self.get("hwdec-current"),
            "codec": self.get("video-format"),
            "transfer": self.get("video-params/gamma"), "primaries": self.get("video-params/primaries"),
            "pixelFormat": self.get("video-params/pixelformat"), "vo": self.get("current-vo"),
            "range": self.get("video-params/colorlevels"), "sync": self.number("avsync") * 1000.,
            "width": self.number("width"), "height": self.number("height"),
            "fps": self.number("container-fps"), "filterFps": self.number("estimated-vf-fps"),
            "videoRate": self.number("video-bitrate"), "audioRate": self.number("audio-bitrate"),
            "audio": self.get("audio-codec-name"), "sampleRate": self.number("audio-params/samplerate"),
            "outputSampleRate": self.number("audio-out-params/samplerate"),
            "channels": self.get("audio-params/hr-channels"), "output": self.get("current-ao"),
            "dropped": self.number("frame-drop-count") + self.number("decoder-frame-drop-count"),
            "speed": self.number("speed")
        })
    }

    fn repeat_range(&self, range: Option<[f64; 2]>) -> AppResult<()> {
        if let Some([a, b]) = range {
            if !(a >= 0. && b <= self.number("duration") && b - a >= 0.5) {
                return Err(AppError::invalid(
                    "循环终点需比起点至少晚半秒，且不能超过媒体时长",
                ));
            }
        }
        // Disable the old pair before installing either boundary of a new one.
        self.command(&["set", "ab-loop-b", "no"])?;
        self.command(&["set", "ab-loop-a", "no"])?;
        if let Some([a, b]) = range {
            self.command(&["set", "ab-loop-a", &a.to_string()])?;
            if let Err(e) = self.command(&["set", "ab-loop-b", &b.to_string()]) {
                let _ = self.command(&["set", "ab-loop-a", "no"]);
                return Err(e);
            }
        }
        Ok(())
    }

    fn wait(&self, timeout: f64) -> AppResult<i32> {
        let event = unsafe { (*(self.api.wait)(self.raw, timeout)).id };
        // MPV_EVENT_SHUTDOWN, END_FILE (keep-open keeps a healthy EOF loaded).
        if event == 1 {
            return Err(AppError::unavailable("libmpv 已关闭"));
        }
        if event == 7 {
            return Err(AppError::unavailable("libmpv 提前结束播放（END_FILE）"));
        }
        Ok(event)
    }
}

#[derive(Clone, Copy, Default, Deserialize)]
pub struct Viewport {
    pub(crate) visible: bool,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
}
impl Viewport {
    fn valid(self) -> bool {
        !self.visible
            || ((0..=32768).contains(&self.x)
                && (0..=32768).contains(&self.y)
                && (1..=16384).contains(&self.width)
                && (1..=16384).contains(&self.height))
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum Action {
    Status,
    Statistics,
    Pause(bool),
    Seek(f64),
    Speed(f64),
    Volume(f64),
    Track(usize),
    Viewport(Viewport),
    Picture {
        brightness: u8,
        contrast: u8,
        saturation: u8,
        sharpness: u8,
    },
}
struct Draw {
    #[cfg(target_os = "macos")]
    buffer: Option<metal::Buffer>,
    width: u32,
    height: u32,
    force: bool,
    reply: oneshot::Sender<AppResult<Vec<u8>>>,
}

pub struct Decoder {
    core: Arc<Handle>,
    tx: mpsc::SyncSender<Draw>,
    tracks: Vec<i64>,
    serial: Mutex<()>,
}
impl Drop for Decoder {
    fn drop(&mut self) {
        self.revoke_output();
    }
}

impl Decoder {
    pub fn revoke_output(&self) {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(surface) = &self.core.surface {
            surface.revoke();
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn display(path: &Path, selected: usize, window: Window) -> AppResult<(Self, Value)> {
        if !path.is_absolute() || !path.is_file() {
            return Err(failed());
        }
        let handle = Handle::with_output(true, false, Some(Surface::create(window)?))?;
        Self::load(handle, path.to_str().ok_or_else(failed)?, selected)
    }
    pub fn open(path: &Path, selected: usize) -> AppResult<(Self, Value)> {
        Self::open_file(path, selected, false)
    }
    // Keep audio tracks available for validation without opening an output
    // device while AVFoundation is releasing the camera and microphone.
    pub fn probe(path: &Path) -> AppResult<(Self, Value)> {
        Self::open_file(path, 0, true)
    }
    fn open_file(path: &Path, selected: usize, silent: bool) -> AppResult<(Self, Value)> {
        if !path.is_absolute() || !path.is_file() {
            return Err(failed());
        }
        Self::load(
            Handle::new(true, silent)?,
            path.to_str().ok_or_else(failed)?,
            selected,
        )
    }
    fn load(handle: Handle, source: &str, selected: usize) -> AppResult<(Self, Value)> {
        let embedded = handle.surface.is_some();
        let core = Arc::new(handle);
        let (tx, rx) = mpsc::sync_channel(1);
        let (ready, init) = mpsc::channel();
        let render_core = core.clone();
        std::thread::Builder::new()
            .name("mpv-render".into())
            .spawn(move || render_loop(render_core, rx, ready))?;
        init.recv_timeout(Duration::from_secs(5))
            .map_err(|_| AppError::unavailable("libmpv 渲染线程未就绪"))??;
        core.command(&["loadfile", source, "replace"])?;
        let start = Instant::now();
        // PLAYBACK_RESTART means that initial decoding/seek completed.
        while core.wait(0.1)? != 21 {
            if start.elapsed() > Duration::from_secs(12) {
                return Err(AppError::unavailable("libmpv 等待视频解码超时"));
            }
        }
        let duration = core.number("duration");
        let width = core.number("dwidth") as u32;
        let height = core.number("dheight") as u32;
        if width == 0
            || height == 0
            || duration <= 0.
            || core.get("current-vo")
                != if !embedded {
                    "libmpv"
                } else if cfg!(windows) {
                    "gpu-next"
                } else {
                    "gpu"
                }
        {
            return Err(AppError::unavailable("libmpv 视频尺寸、时长或输出模式异常"));
        }
        let mut labels = Vec::new();
        let mut tracks = Vec::new();
        let mut subtitles = false;
        for n in 0..(core.number("track-list/count") as usize).min(1024) {
            let field = |k: &str| core.get(&format!("track-list/{n}/{k}"));
            let kind = field("type");
            if kind == "sub" && field("external") != "yes" {
                subtitles = true;
            }
            if kind != "audio" || field("external") == "yes" {
                continue;
            }
            let id = field("id").parse::<i64>().map_err(|_| failed())?;
            let index = tracks.len();
            let codec = field("codec");
            let lang = field("lang");
            let label = format!(
                "音轨 {} · {}",
                index + 1,
                format!("{} {}", lang, codec.to_uppercase()).trim()
            );
            labels.push(json!({"index":index,"label":label.trim(),"codec":codec}));
            tracks.push(id);
        }
        let index = if selected < tracks.len() { selected } else { 0 };
        if let Some(id) = tracks.get(index) {
            if core.get("aid") != id.to_string() {
                core.command(&["set", "aid", &id.to_string()])?
            }
        }
        let chapters: Vec<_> = (0..(core.number("chapter-list/count") as usize).min(2048))
            .filter_map(|i| {
                let start = core
                    .get(&format!("chapter-list/{i}/time"))
                    .parse::<f64>()
                    .ok()?;
                let title: String = core
                    .get(&format!("chapter-list/{i}/title"))
                    .chars()
                    .take(180)
                    .collect();
                (0.0..duration)
                    .contains(&start)
                    .then(|| json!({"start":start,"title":title}))
            })
            .collect();
        let info = json!({"width":width,"height":height,"duration":duration,"tracks":labels,"track":index,
            "chapters":chapters,"hasSubtitles":subtitles,"fps":core.number("container-fps"),
            "output": if !embedded { "canvas" } else if cfg!(windows) { "d3d11" } else { "cocoa" },
            "decoder":core.get("hwdec-current"),"codec":core.get("video-codec"),"version":core.get("mpv-version")});
        Ok((
            Self {
                core,
                tx,
                tracks,
                serial: Mutex::new(()),
            },
            info,
        ))
    }
    pub fn outputs(&self) -> AppResult<Vec<(String, String)>> {
        let _lock = self.serial.lock().map_err(|_| failed())?;
        Ok(self.core.outputs())
    }
    pub fn route(&self, device: &str) -> AppResult<()> {
        let _lock = self.serial.lock().map_err(|_| failed())?;
        self.core.route(device)
    }
    pub fn repeat_range(&self, range: Option<[f64; 2]>) -> AppResult<()> {
        let _lock = self.serial.lock().map_err(|_| failed())?;
        self.core.repeat_range(range)
    }

    pub fn control(&self, action: Action) -> AppResult<Value> {
        let _lock = self.serial.lock().map_err(|_| failed())?;
        let c = &self.core;
        match action {
            Action::Status => {}
            Action::Statistics => {
                return Ok(c.statistics());
            }
            Action::Viewport(area) if area.valid() && c.surface.is_some() => {
                #[cfg(any(windows, target_os = "macos"))]
                c.surface.as_ref().unwrap().place(area)?;
                return Ok(Value::Null);
            }
            Action::Picture {
                brightness,
                contrast,
                saturation,
                sharpness,
            } if c.surface.is_some()
                && brightness <= 200
                && contrast <= 200
                && saturation <= 200
                && sharpness <= 100 =>
            {
                for (name, level) in [
                    ("brightness", brightness),
                    ("contrast", contrast),
                    ("saturation", saturation),
                ] {
                    c.command(&["set", name, &(i32::from(level) - 100).to_string()])?;
                }
                c.command(&["set", "sharpen", &(f64::from(sharpness) / 100.).to_string()])?;
                return Ok(Value::Null);
            }
            Action::Pause(p) => {
                if !p && c.get("eof-reached") == "yes" {
                    c.command(&["seek", "0", "absolute+exact"])?
                }
                c.command(&["set", "pause", if p { "yes" } else { "no" }])?
            }
            Action::Seek(sec) if sec.is_finite() && sec >= 0. => {
                c.command(&["seek", &sec.to_string(), "absolute+exact"])?
            }
            Action::Speed(v) if (0.1..=8.).contains(&v) => {
                c.command(&["set", "speed", &v.to_string()])?
            }
            Action::Volume(v) if (0.0..=1.).contains(&v) => {
                c.command(&["set", "volume", &(100. * v).to_string()])?
            }
            Action::Track(i) => c.command(&[
                "set",
                "aid",
                &self.tracks.get(i).ok_or_else(failed)?.to_string(),
            ])?,
            _ => return Err(AppError::invalid("无效的播放参数")),
        }
        while c.wait(0.)? != 0 {}
        Ok(
            json!({"time":c.number("time-pos"),"paused":c.get("pause")=="yes",
            "seeking":c.get("seeking")=="yes","ended":c.get("eof-reached")=="yes",
            "dropped":c.number("frame-drop-count")+c.number("decoder-frame-drop-count")}),
        )
    }
    pub async fn frame(&self, width: u32, height: u32, force: bool) -> AppResult<Vec<u8>> {
        let mut bytes = self.frame_rgbx(width, height, force).await?;
        // Canvas needs opaque RGBA. Core Graphics ignores the padding byte,
        // so native playback avoids this full-frame write on every frame.
        for pixel in bytes.chunks_exact_mut(4) {
            pixel[3] = 255
        }
        Ok(bytes)
    }

    pub async fn frame_rgbx(&self, width: u32, height: u32, force: bool) -> AppResult<Vec<u8>> {
        if self.core.surface.is_some()
            || width == 0
            || height == 0
            || width > 4096
            || height > 4096
            || u64::from(width) * u64::from(height) > 8_847_360
        {
            return Err(AppError::invalid("无效的渲染尺寸"));
        }
        let (reply, rx) = oneshot::channel();
        self.tx
            .try_send(Draw {
                #[cfg(target_os = "macos")]
                buffer: None,
                width,
                height,
                force,
                reply,
            })
            .map_err(|_| failed())?;
        tokio::time::timeout(Duration::from_secs(3), rx)
            .await
            .map_err(|_| failed())?
            .map_err(|_| failed())?
    }
}

fn param<T>(kind: c_int, data: &mut T) -> Param {
    Param {
        kind,
        data: ptr::from_mut(data).cast(),
    }
}
fn end() -> Param {
    Param {
        kind: 0,
        data: ptr::null_mut(),
    }
}
pub fn check_renderer(path: &Path) -> AppResult<()> {
    let (decoder, _) = Decoder::load(
        Handle::new(true, true)?,
        path.to_str().ok_or_else(failed)?,
        0,
    )?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    let frame = rt.block_on(decoder.frame(160, 90, true))?;
    if frame.len() != 160 * 90 * 4
        || !frame
            .chunks_exact(4)
            .any(|p| p[0] > 160 && p[1] < 80 && p[2] < 80)
    {
        return Err(AppError::unavailable("libmpv 视频首帧自检失败"));
    }
    Ok(())
}

fn render_loop(core: Arc<Handle>, rx: mpsc::Receiver<Draw>, ready: mpsc::Sender<AppResult<()>>) {
    if core.surface.is_some() {
        // The native VO owns presentation. Keep the last Handle reference
        // off the UI thread: Cocoa destruction can synchronously dispatch to it.
        // Decoder drops its core before tx, which disconnects this channel.
        let _ = ready.send(Ok(()));
        while let Ok(request) = rx.recv() {
            let _ = request.reply.send(Err(failed()));
        }
        return;
    }
    let api = core.api;
    let mut ctx = ptr::null_mut();
    let mut params = [
        Param {
            kind: 1,
            data: c"sw".as_ptr().cast_mut().cast(),
        },
        end(),
    ];
    #[cfg(target_os = "macos")]
    let metal = if core.metal {
        match unsafe { metal::Context::create(&core, &mut ctx) } {
            Ok(gl) => Some(gl),
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        }
    } else {
        None
    };
    let result = if core.metal {
        0
    } else {
        unsafe { (api.render_create)(&mut ctx, core.raw, params.as_mut_ptr()) }
    };
    if result < 0 {
        let _ = ready.send(Err(AppError::unavailable(format!(
            "libmpv 初始化软件渲染失败（{result}）"
        ))));
        return;
    }
    unsafe { (api.render_notify)(ctx, Some(frame_changed), ptr::null_mut()) }
    let _ = ready.send(Ok(()));
    // A hidden/minimized window can stop requesting frames. Keep draining
    // the mpv VO so audio, seeks and shutdown do not wait on the UI.
    let mut redraw = false;
    let mut active = false;
    loop {
        // At 24 fps the next display tick can be 50 ms away on a 60 Hz
        // screen. Don't treat that normal cadence as an occluded window.
        // Resume the shorter drain timeout once presentation stops.
        let wait_ms = if active { 75 } else { 45 };
        let request = match rx.recv_timeout(Duration::from_millis(wait_ms)) {
            Ok(draw) => Some(draw),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => None,
        };
        active = request.is_some();
        let changed = unsafe { (api.render_update)(ctx) } & 1 != 0;
        if let Some(draw) = request {
            let result = if changed || redraw || draw.force {
                redraw = false;
                #[cfg(target_os = "macos")]
                if let Some(gl) = &metal {
                    let result = draw
                        .buffer
                        .as_ref()
                        .ok_or_else(failed)
                        .and_then(|buffer| unsafe { gl.render(api, ctx, buffer) });
                    let _ = draw.reply.send(result);
                    continue;
                }
                render_pixels(api, ctx, draw.width, draw.height)
            } else {
                Ok(vec![])
            };
            let _ = draw.reply.send(result);
        } else if changed {
            redraw = true;
            let mut skip = 1i32;
            let mut params = [param(13, &mut skip), end()];
            unsafe {
                (api.render)(ctx, params.as_mut_ptr());
            }
        }
    }
    unsafe {
        (api.render_notify)(ctx, None, ptr::null_mut());
        (api.render_free)(ctx)
    }
}
fn render_pixels(api: &Api, ctx: Ptr, w: u32, h: u32) -> AppResult<Vec<u8>> {
    let mut size = [w as i32, h as i32];
    let mut stride = w as usize * 4;
    let length = stride * h as usize;
    // rgb0 requires 4-byte alignment. A native allocator normally
    // satisfies it already, so avoid a second full-frame copy.
    let mut bytes = vec![0u8; length];
    if bytes.as_ptr().align_offset(4) != 0 {
        bytes.resize(length + 3, 0);
    }
    let offset = bytes.as_ptr().align_offset(4);
    let mut block = 0i32;
    // mpv/render.h: SW_SIZE, SW_FORMAT, SW_STRIDE, SW_POINTER.
    let mut params = [
        param(17, &mut size),
        Param {
            kind: 18,
            data: c"rgb0".as_ptr().cast_mut().cast(),
        },
        param(19, &mut stride),
        Param {
            kind: 20,
            data: bytes.as_mut_ptr().wrapping_add(offset).cast(),
        },
        param(12, &mut block),
        end(),
    ];
    let result = unsafe { (api.render)(ctx, params.as_mut_ptr()) };
    checked(result)
        .map_err(|_| AppError::unavailable(format!("libmpv 渲染视频帧失败（{result}）")))?;
    if offset != 0 {
        bytes.copy_within(offset..offset + length, 0)
    }
    bytes.truncate(length);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_missing_optional_script_switches_are_tolerated() {
        assert!(check_option("osc", "no", -5).is_ok());
        assert!(check_option("ytdl", "no", -7).is_err());
        assert!(check_option("load-scripts", "yes", -5).is_err());
        assert!(check_option("access-references", "no", -5).is_err());
        assert!(check_option("gpu-context", "cocoa", -5).is_err());
    }

    #[test]
    fn viewport_is_bounded_and_never_accepts_native_handles() {
        let mut area = Viewport {
            visible: true,
            x: 4,
            y: 5,
            width: 3840,
            height: 2160,
        };
        assert!(area.valid());
        area.width = 0;
        assert!(!area.valid());
        area.width = i32::MAX;
        assert!(!area.valid());
        area.width = 1920;
        area.x = -1;
        assert!(!area.valid());
        assert!(Viewport::default().valid());
        assert!(
            serde_json::from_value::<Action>(json!({"type":"viewport","value":{"wid":42}}))
                .is_err()
        );
    }

    #[test]
    fn frontend_cannot_issue_arbitrary_mpv_commands() {
        assert!(serde_json::from_value::<Action>(
            json!({"type":"loadfile","value":"/tmp/film.mkv"})
        )
        .is_err());
        assert!(serde_json::from_value::<Action>(json!({"type":"track","value":-1})).is_err());
        assert!(serde_json::from_value::<Action>(json!({"type":"status"})).is_ok());
        assert!(Decoder::open(Path::new("relative.mkv"), 0).is_err());
    }

    #[tokio::test]
    async fn native_playback() {
        let Some(path) = std::env::var_os("DAOWAVE_MPV_SAMPLE") else {
            return;
        };
        let before = frame_revision();
        let (player, info) = Decoder::open(Path::new(&path), 0).unwrap();
        assert_ne!(frame_revision(), before, "mpv did not notify the renderer");
        eprintln!("{info}");
        assert!(info["width"].as_u64().unwrap() > 0);
        assert!(player.frame(99999, 1, true).await.is_err());
        let pixels = player.frame(320, 180, true).await.unwrap();
        assert_eq!(pixels.len(), 320 * 180 * 4);
        assert!(pixels.chunks_exact(4).all(|p| p[3] == 255));
        assert!(pixels
            .chunks_exact(4)
            .any(|p| p[0].max(p[1]).max(p[2]) > 50));
        assert!(player.control(Action::Volume(1.2)).is_err());
        player.control(Action::Volume(0.0)).unwrap();
        player.control(Action::Speed(1.25)).unwrap();
        player.repeat_range(Some([0.25, 1.0])).unwrap();
        assert_eq!(player.core.number("ab-loop-a"), 0.25);
        assert!(player.repeat_range(Some([0., 0.1])).is_err());
        assert_eq!(player.core.number("ab-loop-b"), 1.);
        player.repeat_range(None).unwrap();
        assert_eq!(player.core.get("ab-loop-a"), "no");
        assert_eq!(player.core.get("ab-loop-b"), "no");
        if player.tracks.len() > 1 {
            player.control(Action::Track(1)).unwrap();
        }
        player.control(Action::Seek(1.)).unwrap();
        player.control(Action::Pause(false)).unwrap();
        let mut updates = 0;
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if !player.frame(320, 180, false).await.unwrap().is_empty() {
                updates += 1;
            }
            let state = player.control(Action::Status).unwrap();
            if state["seeking"] == false && state["time"].as_f64().unwrap() > 1.25 && updates > 1 {
                break;
            }
        }
        let state = player.control(Action::Pause(true)).unwrap();
        assert!(state["time"].as_f64().unwrap() > 1.1, "{state}");
        assert!(updates > 1);
        let end = info["duration"].as_f64().unwrap();
        player.control(Action::Seek(end - 0.25)).unwrap();
        player.control(Action::Pause(false)).unwrap();
        let mut ended = false;
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let _ = player.frame(320, 180, false).await.unwrap();
            if player.control(Action::Status).unwrap()["ended"] == true {
                ended = true;
                break;
            }
        }
        assert!(ended);
        player.control(Action::Pause(false)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        let replay = loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let _ = player.frame(320, 180, false).await.unwrap();
            let state = player.control(Action::Status).unwrap();
            if state["seeking"] == false && state["ended"] == false || Instant::now() > deadline {
                break state;
            }
        };
        assert_eq!(replay["ended"], false);
        assert!(replay["time"].as_f64().unwrap() < 1.0);
    }
}
