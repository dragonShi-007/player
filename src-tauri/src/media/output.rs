use super::*;

fn devices(mix: &Mixer) -> AppResult<Vec<(String, String)>> {
    Ok(match mix.current.as_ref() {
        Some(a) => a.outputs(),
        None => Audio::new(false)?.outputs(),
    })
}

#[tauri::command]
pub fn audio_devices(
    player: State<'_, NativePlayer>,
) -> AppResult<(Vec<(String, String)>, String)> {
    let mix = player.lock()?;
    Ok((devices(&mix)?, mix.device.clone()))
}

#[tauri::command]
pub fn select_audio_device(player: State<'_, NativePlayer>, id: String) -> AppResult<()> {
    let mut mix = player.lock()?;
    if !id.is_empty() && !devices(&mix)?.iter().any(|(key, _)| key == &id) {
        return Err(AppError::invalid("设备已断开，请刷新输出列表"));
    }
    mix.clear_tail();
    if let Some(a) = &mix.current {
        a.route(&id)?;
    }
    mix.device = id;
    Ok(())
}
