//! The WebView owns input, subtitles and controls. mpv draws into a sibling
//! behind it. All view operations (including removal) run on the UI thread.
//! Never accept a native view pointer or HWND from JavaScript.
use crate::error::AppResult;
use crate::mpv::{failed, Viewport};
pub(crate) type Window = tauri::WebviewWindow;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};
use tauri::WebviewWindow;

pub(super) struct Surface {
    window: WebviewWindow,
    id: usize,
    revoked: Arc<AtomicBool>,
}

impl Surface {
    // Called on the blocking decoder setup thread, never from the UI thread.
    pub fn create(window: WebviewWindow) -> AppResult<Self> {
        if window.label() != "main" {
            return Err(failed());
        }
        let (send, recv) = mpsc::channel();
        let owner = window.clone();
        window
            .as_ref()
            .set_background_color(Some(tauri::window::Color(0, 0, 0, 0)))
            .map_err(|_| failed())?;
        window
            .with_webview(move |view| {
                #[cfg(target_os = "macos")]
                let id = unsafe { platform::create(view.inner().cast()) };
                #[cfg(windows)]
                let id = {
                    let _ = view;
                    owner
                        .hwnd()
                        .ok()
                        .and_then(|hwnd| unsafe { platform::create(hwnd) })
                };
                let _ = send.send(id.map(|id| Self {
                    window: owner,
                    id,
                    revoked: Arc::new(AtomicBool::new(false)),
                }));
            })
            .map_err(|_| failed())?;
        recv.recv_timeout(Duration::from_secs(3))
            .ok()
            .flatten()
            .ok_or_else(failed)
    }
    pub fn wid(&self) -> String {
        self.id.to_string()
    }
    // Invalidate even queued UI callbacks when a vault locks during a resize.
    pub fn revoke(&self) {
        if !self.revoked.swap(true, Ordering::AcqRel) {
            let id = self.id;
            let _ = self
                .window
                .run_on_main_thread(move || unsafe { platform::place(id, Viewport::default()) });
        }
    }
    pub fn place(&self, area: Viewport) -> AppResult<()> {
        let id = self.id;
        let revoked = self.revoked.clone();
        self.window
            .run_on_main_thread(move || {
                if !revoked.load(Ordering::Acquire) {
                    unsafe { platform::place(id, area) }
                }
            })
            .map_err(|_| failed())
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        let id = self.id;
        let _ = self
            .window
            .run_on_main_thread(move || unsafe { platform::remove(id) });
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::Viewport;
    use objc2::{class, msg_send, runtime::AnyObject};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    pub unsafe fn create(web: *mut AnyObject) -> Option<usize> {
        let parent: *mut AnyObject = msg_send![web, superview];
        if parent.is_null() {
            return None;
        }
        let alloc: *mut AnyObject = msg_send![class!(NSView), alloc];
        let initial = NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 180.));
        let host: *mut AnyObject = msg_send![alloc, initWithFrame:initial];
        if host.is_null() {
            return None;
        }
        let _: () = msg_send![host, setHidden:true];
        let _: () = msg_send![parent, addSubview:host, positioned:-1isize, relativeTo:web];
        // Keep our +1 reference until mpv has removed its own views.
        Some(host as usize)
    }

    pub unsafe fn place(id: usize, area: Viewport) {
        let host = id as *mut AnyObject;
        let parent: *mut AnyObject = msg_send![host, superview];
        if parent.is_null() {
            return;
        }
        if area.visible {
            let pixels = NSRect::new(
                NSPoint::new(area.x as f64, area.y as f64),
                NSSize::new(area.width as f64, area.height as f64),
            );
            let mut rect: NSRect = msg_send![parent, convertRectFromBacking:pixels];
            let flipped: bool = msg_send![parent, isFlipped];
            if !flipped {
                let bounds: NSRect = msg_send![parent, bounds];
                rect.origin.y = bounds.size.height - rect.origin.y - rect.size.height;
            }
            let _: () = msg_send![host, setFrame:rect];
        }
        let _: () = msg_send![host, setHidden:!area.visible];
    }
    pub unsafe fn remove(id: usize) {
        let host = id as *mut AnyObject;
        let _: () = msg_send![host, removeFromSuperview];
        let _: () = msg_send![host, release];
    }
}

#[cfg(windows)]
mod platform {
    use super::Viewport;
    use windows::{
        core::w,
        Win32::{Foundation::HWND, UI::WindowsAndMessaging::*},
    };

    pub unsafe fn create(parent: HWND) -> Option<usize> {
        let host = CreateWindowExW(
            WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!(""),
            WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_DISABLED,
            0,
            0,
            320,
            180,
            Some(parent),
            None,
            None,
            None,
        )
        .ok()?;
        Some(host.0 as usize)
    }
    pub unsafe fn place(id: usize, area: Viewport) {
        let host = HWND(id as _);
        if !area.visible {
            let _ = ShowWindow(host, SW_HIDE);
            return;
        }
        let _ = SetWindowPos(
            host,
            Some(HWND_BOTTOM),
            area.x,
            area.y,
            area.width,
            area.height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    pub unsafe fn remove(id: usize) {
        let _ = DestroyWindow(HWND(id as _));
    }
}
