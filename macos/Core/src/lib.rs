//! Native desktop core. Shared Rust modules keep the existing on-disk formats.
#![allow(dead_code)]
mod ai;
mod captions;
mod collection;
#[path = "../../../src-tauri/src/data.rs"]
mod data;
mod deck;
mod editing;
#[path = "../../../src-tauri/src/error.rs"]
mod error;
#[path = "../../../src-tauri/src/gain.rs"]
mod gain;
#[path = "../../../src-tauri/src/inference.rs"]
mod inference;
mod live;
mod loudness;
mod management;
mod models;
#[path = "../../../src-tauri/src/mpv.rs"]
mod mpv;
#[path = "../../../src-tauri/src/mpv_check.rs"]
mod mpv_check;
#[cfg(target_os = "macos")]
mod mpv_surface;
#[path = "../../../src-tauri/src/music.rs"]
mod music;
#[path = "../../../src-tauri/src/paths.rs"]
mod paths;
mod pressure;
mod queue;
mod recording;
mod session;
#[path = "../../../src-tauri/src/store.rs"]
mod store;
mod study;
#[path = "../../../src-tauri/src/transcript_cache.rs"]
mod transcript_cache;
#[path = "../../../src-tauri/src/vault.rs"]
mod vault;
#[path = "../../../src-tauri/src/video_library.rs"]
mod video_library;
#[path = "../../../src-tauri/src/worker.rs"]
mod worker;
use error::{AppError, AppResult};
use serde_json::{json, Value};
use std::{
    ffi::{c_char, CStr, CString},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
};
use zeroize::Zeroize;

pub struct Host {
    id: usize,
    release: Option<extern "C" fn(usize)>,
}
impl Drop for Host {
    fn drop(&mut self) {
        if let Some(release) = self.release.filter(|_| self.id != 0) {
            release(self.id)
        }
    }
}
static EPOCH: AtomicU64 = AtomicU64::new(0);
static SESSION: OnceLock<Mutex<session::Session>> = OnceLock::new();

#[no_mangle]
pub extern "C" fn dao_revoke() -> u64 {
    EPOCH.fetch_add(1, Ordering::SeqCst) + 1
}

fn invoke(bytes: &[u8], host: Host) -> AppResult<Value> {
    let mut request: Value = serde_json::from_slice(bytes)?;
    if request["op"] == "musicTags" {
        let path = request["path"]
            .as_str()
            .ok_or_else(|| AppError::invalid("缺少音乐路径"))?;
        return collection::tags(std::path::Path::new(path));
    }
    if request["op"] == "check" {
        mpv_check::check_bundled_audio().map_err(AppError::unavailable)?;
        return Ok(Value::Null);
    }
    let mut session = SESSION
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| AppError::internal("请重新启动播放器"))?;
    if request["op"] == "saveRecording" {
        let import = session.reserve_recording(&request)?;
        // Copying to another drive and checking the first frame may be slow.
        // The import owns its paths and never needs the player mutex.
        drop(session);
        return import.save();
    }
    if request["op"] == "searchCaptions" {
        let epoch = EPOCH.load(Ordering::SeqCst);
        let paths = session.public_paths()?;
        drop(session);
        let result = study::search(&paths, &request)?;
        if epoch != EPOCH.load(Ordering::SeqCst) {
            return Err(vault::locked());
        }
        return Ok(result);
    }
    session.handle(&mut request, host)
}

/// # Safety
/// request must be a NUL-terminated UTF-8 string for the duration of the call.
/// release must remain callable until playback has stopped.
#[no_mangle]
pub unsafe extern "C" fn dao_call(
    request: *const c_char,
    id: usize,
    release: Option<extern "C" fn(usize)>,
) -> *mut c_char {
    let host = Host { id, release };
    let result = std::panic::catch_unwind(move || {
        if request.is_null() {
            return Err(AppError::invalid("请求为空"));
        }
        invoke(CStr::from_ptr(request).to_bytes(), host)
    });
    let reply = match result {
        Ok(Ok(value)) => json!({"value":value}),
        Ok(Err(e)) => json!({"error":e.message}),
        Err(_) => json!({"error":"播放核心出现异常，请重新启动"}),
    };
    CString::new(reply.to_string()).unwrap().into_raw()
}

/// # Safety
/// reply must be a live pointer obtained from dao_call. Release it once.
#[no_mangle]
pub unsafe extern "C" fn dao_free(reply: *mut c_char) {
    if !reply.is_null() {
        CString::from_raw(reply).into_bytes_with_nul().zeroize()
    }
}

// Safe on the display timer even while an import holds the session lock.
#[no_mangle]
pub extern "C" fn dao_frame_revision() -> u64 {
    mpv::frame_revision()
}

// The software fallback passes one bounded binary buffer, never JSON pixels.
#[no_mangle]
pub extern "C" fn dao_frame(width: u32, height: u32, force: u8) -> *mut u8 {
    std::panic::catch_unwind(|| {
        let mut session = SESSION.get()?.lock().ok()?;
        let pixels = session.pixels(width, height, force != 0)?;
        if pixels.is_empty() {
            return None;
        }
        Some(Box::into_raw(pixels.into_boxed_slice()).cast::<u8>())
    })
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// Pass the buffer returned by dao_frame with exactly width * height * 4 bytes, once.
#[no_mangle]
pub unsafe extern "C" fn dao_free_frame(pixels: *mut u8, count: usize) {
    if !pixels.is_null() {
        let mut bytes = Box::from_raw(std::ptr::slice_from_raw_parts_mut(pixels, count));
        bytes.zeroize();
    }
}

/// # Safety
/// buffer must be a live CVPixelBuffer from the app's IOSurface pool.
#[cfg(target_os = "macos")]
#[no_mangle]
pub unsafe extern "C" fn dao_surface(buffer: *mut std::ffi::c_void, force: u8) -> i32 {
    std::panic::catch_unwind(|| {
        let mut session = SESSION.get()?.lock().ok()?;
        session.surface(buffer, force != 0).ok().map(i32::from)
    })
    .ok()
    .flatten()
    .unwrap_or(-1)
}
