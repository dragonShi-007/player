// LibVLC 3 libvlc_audio_output_device_t. The list belongs to VLC.
use super::*;

#[repr(C)]
pub(super) struct Device {
    next: *mut Device,
    id: *mut c_char,
    description: *mut c_char,
}

impl Vlc {
    fn outputs(&self) -> Vec<(String, String)> {
        let mut result = Vec::new();
        unsafe {
            let head = (self.api.devices)(self.player);
            if head.is_null() {
                return result;
            }
            let mut item = head;
            while !item.is_null() {
                let d = &*item;
                if !d.id.is_null() && !d.description.is_null() {
                    if let Ok(id) = CStr::from_ptr(d.id).to_str() {
                        result.push((
                            id.to_string(),
                            CStr::from_ptr(d.description).to_string_lossy().into_owned(),
                        ));
                    }
                }
                item = d.next;
            }
            (self.api.free_devices)(head);
        }
        result
    }

    pub(super) fn route_audio(&self) {
        if let Some(id) = &self.device {
            unsafe { (self.api.route)(self.player, std::ptr::null(), id.as_ptr()) }
        }
    }
}

#[tauri::command]
pub fn audio_devices(
    player: State<'_, NativePlayer>,
) -> AppResult<(Vec<(String, String)>, String)> {
    let guard = player.lock()?;
    let vlc = guard.as_ref().unwrap();
    Ok((
        vlc.outputs(),
        vlc.device
            .as_ref()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
    ))
}

#[tauri::command]
pub fn select_audio_device(player: State<'_, NativePlayer>, id: String) -> AppResult<()> {
    let mut guard = player.lock()?;
    let vlc = guard.as_mut().unwrap();
    if id.is_empty() {
        vlc.device = None;
        // An empty string requests the default output on backends supporting it.
        unsafe { (vlc.api.route)(vlc.player, std::ptr::null(), c"".as_ptr()) }
    } else {
        if !vlc.outputs().iter().any(|(key, _)| key == &id) {
            return Err(AppError::invalid("设备已断开，请刷新输出列表"));
        }
        vlc.device = Some(CString::new(id).map_err(|_| AppError::invalid("无效音频设备"))?);
        vlc.route_audio();
    }
    Ok(())
}
