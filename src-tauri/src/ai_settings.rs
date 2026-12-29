use crate::{
    ai_service::{Draft, Settings},
    error::{AppError, AppResult},
    player::Player,
};
use serde_json::Value;
use tauri::State;
use zeroize::Zeroizing;

fn main_only(window: &tauri::WebviewWindow) -> AppResult<()> {
    if window.label() != "main" {
        return Err(AppError::invalid("请在主窗口配置模型"));
    }
    Ok(())
}

#[tauri::command]
pub fn ai_settings(window: tauri::WebviewWindow, player: State<'_, Player>) -> AppResult<Value> {
    main_only(&window)?;
    Ok(Settings::load(&player.paths)?.view())
}
#[tauri::command]
pub async fn save_ai_settings(
    window: tauri::WebviewWindow,
    player: State<'_, Player>,
    draft: Draft,
    keys: [String; 4],
) -> AppResult<Value> {
    let keys = Zeroizing::new(keys);
    main_only(&window)?;
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || Settings::save(&paths, draft, &keys))
        .await
        .map_err(|_| AppError::internal("配置保存中断"))?
}
#[tauri::command]
pub async fn test_ai_service(
    window: tauri::WebviewWindow,
    player: State<'_, Player>,
    slot: usize,
    id: String,
) -> AppResult<()> {
    main_only(&window)?;
    let paths = player.paths.clone();
    let service = tokio::task::spawn_blocking(move || Settings::load(&paths)?.test(slot, &id))
        .await
        .map_err(|_| AppError::internal("测试中断"))??;
    service.probe().await
}
