//! libmpv stream_cb.h. Each client registers only its own revocable Reader.
//! The opaque URL is constant, never a file path, key, or vault ticket.
use super::*;
use crate::vault::reader::Reader;
use std::panic::{catch_unwind, AssertUnwindSafe};

#[repr(C)]
struct Stream {
    cookie: Ptr,
    read: unsafe extern "C" fn(Ptr, *mut c_char, u64) -> i64,
    seek: unsafe extern "C" fn(Ptr, i64) -> i64,
    size: unsafe extern "C" fn(Ptr) -> i64,
    close: unsafe extern "C" fn(Ptr),
    cancel: Option<unsafe extern "C" fn(Ptr)>,
}
type Open = unsafe extern "C" fn(Ptr, *mut c_char, *mut Stream) -> c_int;
type Register = unsafe extern "C" fn(Ptr, *const c_char, Ptr, Open) -> c_int;

struct Cursor {
    reader: Arc<Reader>,
    offset: u64,
}

// mpv serializes read/seek/size for a single cookie. No Rust panic can
// cross the C boundary, including an unexpected poisoned cache mutex.
unsafe extern "C" fn read(cookie: Ptr, buffer: *mut c_char, count: u64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        let cursor = &mut *cookie.cast::<Cursor>();
        if count == 0 {
            return 0;
        }
        if buffer.is_null() {
            return -1;
        }
        let out = std::slice::from_raw_parts_mut(buffer.cast::<u8>(), count.min(1 << 20) as usize);
        match cursor.reader.read_at(cursor.offset, out) {
            Ok(n) => {
                cursor.offset += n as u64;
                n as i64
            }
            Err(_) => -1,
        }
    }))
    .unwrap_or(-1)
}
unsafe extern "C" fn seek(cookie: Ptr, offset: i64) -> i64 {
    let cursor = &mut *cookie.cast::<Cursor>();
    if offset < 0 || offset as u64 > cursor.reader.length() {
        return -1;
    }
    cursor.offset = offset as u64;
    offset
}
unsafe extern "C" fn size(cookie: Ptr) -> i64 {
    (&*cookie.cast::<Cursor>()).reader.length() as i64
}
unsafe extern "C" fn close(cookie: Ptr) {
    drop(Box::from_raw(cookie.cast::<Cursor>()));
}
unsafe extern "C" fn open(data: Ptr, uri: *mut c_char, info: *mut Stream) -> c_int {
    if uri.is_null() || CStr::from_ptr(uri) != c"daovault://media" {
        return -13;
    }
    // Handle owns this Arc through mpv_terminate_destroy. A new open gets
    // its own cursor, including when mpv reopens the input after probing.
    let reader = (&*data.cast::<Arc<Reader>>()).clone();
    let cookie = Box::into_raw(Box::new(Cursor { reader, offset: 0 })).cast();
    info.write(Stream {
        cookie,
        read,
        seek,
        size,
        close,
        cancel: None,
    });
    0
}

impl Decoder {
    pub fn private(reader: Arc<Reader>, track: usize) -> AppResult<(Self, Value)> {
        Self::open_reader(reader, track, Handle::new(true, false)?)
    }
    #[cfg(any(windows, target_os = "macos"))]
    pub fn private_display(
        reader: Arc<Reader>,
        track: usize,
        window: tauri::WebviewWindow,
    ) -> AppResult<(Self, Value)> {
        let handle = Handle::with_output(true, false, Some(Surface::create(window)?))?;
        Self::open_reader(reader, track, handle)
    }
    fn open_reader(
        reader: Arc<Reader>,
        track: usize,
        mut handle: Handle,
    ) -> AppResult<(Self, Value)> {
        handle.reader = Some(Box::new(reader));
        let data = ptr::from_ref(handle.reader.as_deref().unwrap())
            .cast_mut()
            .cast();
        unsafe {
            let register = handle
                .api
                ._library
                .get::<Register>(b"mpv_stream_cb_add_ro\0")
                .map_err(|_| failed())?;
            checked(register(handle.raw, c"daovault".as_ptr(), data, open))?;
        }
        handle.command(&["set", "cache", "no"])?;
        handle.command(&["set", "demuxer-max-bytes", "4MiB"])?;
        handle.command(&["set", "demuxer-max-back-bytes", "0"])?;
        Self::load(handle, "daovault://media", track)
    }
}
