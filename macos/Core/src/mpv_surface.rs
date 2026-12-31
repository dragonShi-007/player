// AppKit owns layout, visibility and resizing. mpv retains the host through
// terminate_destroy; the release callback removes the view on the main queue.
use crate::{
    error::AppResult,
    mpv::{failed, Viewport},
};
pub type Window = crate::Host;
pub struct Surface(Window);
impl Surface {
    pub fn create(view: Window) -> AppResult<Self> {
        if view.id == 0 {
            return Err(failed());
        }
        Ok(Self(view))
    }
    pub fn wid(&self) -> String {
        self.0.id.to_string()
    }
    pub fn revoke(&self) {}
    pub fn place(&self, _: Viewport) -> AppResult<()> {
        Ok(())
    }
}
