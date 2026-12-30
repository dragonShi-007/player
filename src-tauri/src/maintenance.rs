//! Maintenance never accepts a URL, command or destination from the WebView.
use crate::error::{AppError, AppResult};
use crate::player::Player;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_updater::UpdaterExt;

const FEED: Option<&str> = option_env!("DAOWAVE_UPDATE_URL");
const KEY: Option<&str> = option_env!("DAOWAVE_UPDATE_PUBKEY");
pub const ENGINE_HASH: Option<&str> = option_env!("DAOWAVE_ENGINE_HASH");
const ENGINE_URL: Option<&str> = option_env!("DAOWAVE_ENGINE_URL");
const MAX_ENGINE: u64 = 2 << 30;

fn https(s: &str) -> AppResult<url::Url> {
    url::Url::parse(s)
        .ok()
        .filter(|u| {
            u.scheme() == "https"
                && u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
        })
        .ok_or_else(|| AppError::invalid("未配置有效的 HTTPS 发布地址"))
}

fn record(dir: &Path, event: &str) {
    let log = dir.join("health.log");
    if log.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return;
    }
    if log.metadata().is_ok_and(|m| m.len() > 32768) {
        let _ = fs::rename(&log, dir.join("previous-health.log"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(log) {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _ = writeln!(f, "{} {} {}", seconds, env!("CARGO_PKG_VERSION"), event);
    }
}

pub fn start(dir: PathBuf) {
    if dir.join("session.active").exists() {
        record(&dir, "unclean-exit");
    }
    let _ = fs::write(dir.join("session.active"), []);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        record(&dir, "rust-panic");
        previous(info);
    }));
}
pub fn stop(dir: &Path) {
    let _ = fs::remove_file(dir.join("session.active"));
}

#[tauri::command]
pub fn frontend_error(player: State<'_, Player>, rejection: bool) {
    record(
        &player.paths.data,
        if rejection {
            "web-rejection"
        } else {
            "web-error"
        },
    );
}

#[tauri::command]
pub fn maintenance_status(player: State<'_, Player>) -> Value {
    json!({"version":env!("CARGO_PKG_VERSION"),"updates":FEED.is_some() && KEY.is_some(),
        "lite":ENGINE_HASH.is_some(), "download":ENGINE_URL.is_some(),
        "engine":player.engine.program.is_file()})
}

#[tauri::command]
pub fn diagnostics(player: State<'_, Player>) -> Value {
    let mut sys = sysinfo::System::new();
    let pid = sysinfo::Pid::from_u32(std::process::id());
    sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    let path = player.paths.data.join("health.log");
    let mut events = String::new();
    if path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        if let Ok(file) = fs::File::open(path) {
            let _ = file.take(33000).read_to_string(&mut events);
        }
    }
    json!({"version":env!("CARGO_PKG_VERSION"), "os":std::env::consts::OS, "cpu":std::env::consts::ARCH,
        "memoryMiB":sys.process(pid).map(|p|p.memory()>>20),"hardware":crate::inference::profile(),
        "engine":player.engine.program.is_file(),"whisper":player.engine.whisper_ready(),
        "gemma":player.engine.gemma_ready(),"vocals":player.engine.vocals_ready(),
        "events":events.lines().rev().take(12).collect::<Vec<_>>()})
}

#[tauri::command]
pub async fn desktop_update(app: AppHandle, version: Option<String>) -> AppResult<Option<String>> {
    let (Some(feed), Some(key)) = (FEED, KEY) else {
        return Err(AppError::unavailable("此构建未启用签名更新"));
    };
    let err = |_| AppError::unavailable("更新服务不可用，请检查网络或更新配置");
    let updater = app
        .updater_builder()
        .pubkey(key)
        .timeout(Duration::from_secs(300))
        .endpoints(vec![https(feed)?])
        .map_err(err)?
        .build()
        .map_err(err)?;
    let Some(update) = updater.check().await.map_err(err)? else {
        return Ok(None);
    };
    if let Some(expected) = version {
        if update.version != expected {
            return Err(AppError::busy("可用版本已变化，请重新检查"));
        }
        update
            .download_and_install(|_, _| {}, || {})
            .await
            .map_err(|_| AppError::unavailable("更新下载、签名验证或安装失败"))?;
    }
    Ok(Some(update.version))
}

fn verify(file: &mut fs::File, expected: &str) -> AppResult<()> {
    use std::io::Seek;
    file.rewind()?;
    let mut digest = Sha256::new();
    std::io::copy(file, &mut digest)?;
    if format!("{:x}", digest.finalize()) != expected {
        return Err(AppError::invalid(
            "引擎校验失败，请选择与当前安装包同批次的组件",
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn install_engine(
    app: AppHandle,
    player: State<'_, Player>,
    offline: bool,
) -> AppResult<bool> {
    let expected = ENGINE_HASH.ok_or_else(|| AppError::invalid("完整版本无需另装引擎"))?;
    let _guard = player
        .engine
        .access
        .try_write()
        .map_err(|_| AppError::busy("引擎正在使用"))?;
    let dest = &player.engine.program;
    if dest.is_file() {
        return Ok(true);
    }
    let parent = dest
        .parent()
        .ok_or_else(|| AppError::invalid("组件目录无效"))?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    if offline {
        let Some(selected) = app
            .dialog()
            .file()
            .set_title("选择与本版配套的 learning-engine 组件")
            .blocking_pick_file()
        else {
            return Ok(false);
        };
        let path = selected
            .into_path()
            .map_err(|_| AppError::invalid("请使用本机文件"))?;
        file = tokio::task::spawn_blocking(move || -> AppResult<_> {
            let input = fs::File::open(path)?;
            if !input.metadata()?.is_file()
                || std::io::copy(&mut input.take(MAX_ENGINE + 1), &mut file)? > MAX_ENGINE
            {
                return Err(AppError::invalid("引擎文件无效"));
            }
            Ok(file)
        })
        .await
        .map_err(|_| AppError::internal("读取组件失败"))??;
    } else {
        let url = https(ENGINE_URL.unwrap_or_default())?;
        let err = |_| AppError::unavailable("下载组件失败，可选择离线导入");
        let mut response = reqwest::Client::builder()
            .https_only(true)
            .timeout(Duration::from_secs(900))
            .build()
            .map_err(err)?
            .get(url)
            .send()
            .await
            .map_err(err)?
            .error_for_status()
            .map_err(err)?;
        let mut size = 0;
        while let Some(chunk) = response.chunk().await.map_err(err)? {
            size += chunk.len() as u64;
            if size > MAX_ENGINE {
                return Err(AppError::invalid("引擎文件过大"));
            }
            file.write_all(&chunk)?;
        }
    }
    let path = dest.clone();
    tokio::task::spawn_blocking(move || -> AppResult<bool> {
        verify(file.as_file_mut(), expected)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(0o700))?;
        }
        file.as_file().sync_all()?;
        file.persist_noclobber(path)
            .map_err(|e| AppError::from(e.error))?;
        Ok(true)
    })
    .await
    .map_err(|_| AppError::internal("引擎安装失败"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn component_must_match_build_and_feed_must_be_https() {
        assert!(https("http://localhost/").is_err());
        assert!(https("https://example.org/updates").is_ok());
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"sample").unwrap();
        assert!(verify(&mut file, "wrong").is_err());
        verify(&mut file, &format!("{:x}", Sha256::digest(b"sample"))).unwrap();
    }
}
