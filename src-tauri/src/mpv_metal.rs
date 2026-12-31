// libmpv's render API exposes GL and software, not native Metal. Render into
// an IOSurface on the mpv thread and hand the same storage to Metal or AVKit.
// No NSWindow, screen capture, readback, or second decoder.
use super::*;
#[link(name = "OpenGL", kind = "framework")]
extern "C" {
    fn CGLChoosePixelFormat(attributes: *const u32, format: *mut Ptr, count: *mut i32) -> i32;
    fn CGLDestroyPixelFormat(format: Ptr) -> i32;
    fn CGLCreateContext(format: Ptr, share: Ptr, ctx: *mut Ptr) -> i32;
    fn CGLSetCurrentContext(ctx: Ptr) -> i32;
    fn CGLDestroyContext(ctx: Ptr) -> i32;
    fn CGLTexImageIOSurface2D(
        ctx: Ptr,
        target: u32,
        internal: u32,
        w: i32,
        h: i32,
        format: u32,
        ty: u32,
        surface: Ptr,
        plane: u32,
    ) -> i32;
    fn glGenTextures(n: i32, t: *mut u32);
    fn glBindTexture(target: u32, t: u32);
    fn glDeleteTextures(n: i32, t: *const u32);
    fn glGenFramebuffers(n: i32, t: *mut u32);
    fn glBindFramebuffer(target: u32, t: u32);
    fn glDeleteFramebuffers(n: i32, t: *const u32);
    fn glFramebufferTexture2D(target: u32, attachment: u32, texture: u32, t: u32, level: i32);
    fn glCheckFramebufferStatus(target: u32) -> u32;
    fn glFinish();
}
#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    fn CVPixelBufferGetIOSurface(buffer: Ptr) -> Ptr;
    fn CVPixelBufferGetWidth(buffer: Ptr) -> usize;
    fn CVPixelBufferGetHeight(buffer: Ptr) -> usize;
    fn CVPixelBufferGetPixelFormatType(buffer: Ptr) -> u32;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRetain(value: Ptr) -> Ptr;
    fn CFRelease(value: Ptr);
}
extern "C" {
    fn dlsym(lib: Ptr, name: *const c_char) -> Ptr;
}
unsafe extern "C" fn resolve(_: Ptr, name: *const c_char) -> Ptr {
    dlsym((-2isize) as Ptr, name) // RTLD_DEFAULT on Darwin
}
#[repr(C)]
struct Init {
    resolve: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr,
    data: Ptr,
}
pub struct Context(Ptr);
impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            CGLSetCurrentContext(ptr::null_mut());
            CGLDestroyContext(self.0);
        }
    }
}
impl Context {
    pub unsafe fn create(core: &Handle, ctx: &mut Ptr) -> AppResult<Self> {
        // accelerated, 3.2 core profile, allow offline renderers
        let attrs = [73, 99, 0x3200, 96, 0];
        let mut pf = ptr::null_mut();
        if CGLChoosePixelFormat(attrs.as_ptr(), &mut pf, &mut 0) != 0 || pf.is_null() {
            return Err(failed());
        }
        let mut gl = ptr::null_mut();
        let result = CGLCreateContext(pf, ptr::null_mut(), &mut gl);
        CGLDestroyPixelFormat(pf);
        if result != 0 || gl.is_null() {
            return Err(failed());
        }
        let owner = Self(gl);
        if CGLSetCurrentContext(gl) != 0 {
            return Err(failed());
        }
        let mut init = Init {
            resolve,
            data: ptr::null_mut(),
        };
        let mut params = [
            Param {
                kind: 1,
                data: c"opengl".as_ptr().cast_mut().cast(),
            },
            param(2, &mut init),
            end(),
        ];
        checked((core.api.render_create)(ctx, core.raw, params.as_mut_ptr()))?;
        Ok(owner)
    }

    pub unsafe fn render(&self, api: &Api, ctx: Ptr, b: &Buffer) -> AppResult<Vec<u8>> {
        const RECT: u32 = 0x84F5;
        const FB: u32 = 0x8D40;
        let (internal, format, ty) = if b.hdr {
            (0x881A, 0x1908, 0x140B) // RGBA16F, RGBA, HALF_FLOAT
        } else {
            (0x1908, 0x80E1, 0x8367) // RGBA, BGRA, UNSIGNED_INT_8_8_8_8_REV
        };
        let mut texture = 0;
        let mut fbo = 0;
        glGenTextures(1, &mut texture);
        glBindTexture(RECT, texture);
        let error = CGLTexImageIOSurface2D(
            self.0,
            RECT,
            internal,
            b.w,
            b.h,
            format,
            ty,
            CVPixelBufferGetIOSurface(b.pixel),
            0,
        );
        glBindTexture(RECT, 0);
        glGenFramebuffers(1, &mut fbo);
        glBindFramebuffer(FB, fbo);
        glFramebufferTexture2D(FB, 0x8CE0, RECT, texture, 0);
        let valid = error == 0 && fbo != 0 && glCheckFramebufferStatus(FB) == 0x8CD5;
        glBindFramebuffer(FB, 0);
        let result = if valid {
            // libmpv FBO layout, top row first for CoreVideo.
            let mut target = [fbo as i32, b.w, b.h, if b.hdr { 0x881A } else { 0x8058 }];
            let mut block = 0i32;
            let mut params = [param(3, &mut target), param(12, &mut block), end()];
            let result = (api.render)(ctx, params.as_mut_ptr());
            glFinish(); // no GL/Metal shared fence on this backend
            checked(result).map(|_| vec![1])
        } else {
            Err(failed())
        };
        glDeleteFramebuffers(1, &fbo);
        glDeleteTextures(1, &texture);
        result
    }
}

// A timeout can outlive the caller. Retain the pixel buffer, not just its
// IOSurface, to keep the CV pool from recycling it before glFinish.
pub struct Buffer {
    pixel: Ptr,
    w: i32,
    h: i32,
    hdr: bool,
}
unsafe impl Send for Buffer {}
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            CFRelease(self.pixel);
        }
    }
}
impl Decoder {
    pub fn metal(path: &Path, track: usize, hdr: bool) -> AppResult<(Self, Value)> {
        if !path.is_absolute() || !path.is_file() {
            return Err(failed());
        }
        let mut handle = Handle::new(true, false)?;
        handle.metal = true;
        handle.command(&["set", "hwdec", "videotoolbox,videotoolbox-copy"])?;
        let (decoder, mut info) = Self::load(handle, path.to_str().ok_or_else(failed)?, track)?;
        let core = &decoder.core;
        let pq = hdr && matches!(core.get("video-params/gamma").as_str(), "pq" | "hlg");
        for (k, v) in [
            ("target-prim", if pq { "bt.2020" } else { "bt.709" }),
            ("target-trc", if pq { "pq" } else { "srgb" }),
            ("target-peak", if pq { "1000" } else { "100" }),
            ("tone-mapping", "auto"),
        ] {
            core.command(&["set", k, v])?;
        }
        info["output"] = json!("metal");
        info["edr"] = json!(pq);
        Ok((decoder, info))
    }
    pub async unsafe fn draw_buffer(&self, pixel: Ptr, force: bool) -> AppResult<bool> {
        if !self.core.metal || pixel.is_null() || CVPixelBufferGetIOSurface(pixel).is_null() {
            return Err(failed());
        }
        let width = CVPixelBufferGetWidth(pixel);
        let height = CVPixelBufferGetHeight(pixel);
        let hdr = match CVPixelBufferGetPixelFormatType(pixel).to_be_bytes() {
            [b'R', b'G', b'h', b'A'] => true,
            [b'B', b'G', b'R', b'A'] => false,
            _ => return Err(failed()),
        };
        if width == 0 || height == 0 || width > 4096 || height > 4096 || width * height > 8_847_360
        {
            return Err(failed());
        }
        let buffer = Buffer {
            pixel: CFRetain(pixel),
            w: width as i32,
            h: height as i32,
            hdr,
        };
        let (reply, rx) = oneshot::channel();
        self.tx
            .try_send(Draw {
                width: width as u32,
                height: height as u32,
                force,
                buffer: Some(buffer),
                reply,
            })
            .map_err(|_| failed())?;
        tokio::time::timeout(Duration::from_millis(850), rx)
            .await
            .map_err(|_| failed())?
            .map_err(|_| failed())?
            .map(|v| !v.is_empty())
    }
}
