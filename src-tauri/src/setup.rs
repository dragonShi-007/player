use crate::error::{AppError, AppResult};
use crate::paths::{exe, AppPaths};
use crate::player::Player;
use crate::store::{read_json_file, write_atomic};
use crate::worker::{self, Cancel, Outcome};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

pub const MODEL: &str = "local:gemma-3-12b";

pub struct Engine {
    pub program: PathBuf,
    pub directory: PathBuf,
    pub active: Mutex<Option<Cancel>>,
    pub access: tokio::sync::RwLock<()>,
}

impl Engine {
    pub fn new(paths: &AppPaths) -> Self {
        let mut program = std::env::current_exe()
            .unwrap_or_default()
            .with_file_name(exe("learning-engine"));
        if let Some(hash) = crate::maintenance::ENGINE_HASH {
            program = paths.data.join("engines").join(hash).join(exe("learning-engine"));
        } else if cfg!(debug_assertions) && !program.is_file() {
            let target = match (std::env::consts::OS, std::env::consts::ARCH) {
                ("windows", "x86_64") => "x86_64-pc-windows-msvc",
                ("macos", "x86_64") => "x86_64-apple-darwin",
                ("macos", "aarch64") => "aarch64-apple-darwin",
                _ => "unsupported",
            };
            program = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("binaries")
                .join(exe(&format!("learning-engine-{target}")));
        }
        Self {
            program,
            directory: paths.models().join("learning-v1"),
            active: Mutex::new(None),
            access: tokio::sync::RwLock::new(()),
        }
    }

    pub fn gguf(&self) -> PathBuf {
        self.directory.join("gemma-3-12b-it-Q5_K_M.gguf")
    }

    pub fn vocals(&self) -> PathBuf {
        self.directory.join("UVR-MDX-NET-Voc_FT.onnx")
    }

    pub fn vocals_ready(&self) -> bool {
        self.program.is_file()
            && std::fs::symlink_metadata(self.vocals())
                .is_ok_and(|meta| meta.is_file() && meta.len() == 66_762_490)
    }

    pub fn ensure_whisper_config(&self) -> AppResult<()> {
        const CONFIG: &[u8] = include_bytes!("../../worker/preprocessor_config.json");
        let path = self.directory.join("preprocessor_config.json");
        let expected: Value = serde_json::from_slice(CONFIG)?;
        if read_json_file(&path, 4096).ok().flatten().as_ref() != Some(&expected) {
            write_atomic(&path, CONFIG).map_err(|_| {
                AppError::unavailable("无法修复语音预处理配置，请检查模型目录的写入权限和磁盘空间")
            })?;
        }
        Ok(())
    }

    fn installed(&self, files: &[&str]) -> bool {
        let Ok(Some(sizes)) = read_json_file(&self.directory.join("ready"), 4096) else {
            return false;
        };
        self.program.is_file()
            && files.iter().all(|name| {
                std::fs::symlink_metadata(self.directory.join(name)).is_ok_and(|meta| {
                    meta.is_file() && meta.len() > 0 && Some(meta.len()) == sizes[*name].as_u64()
                })
            })
    }

    pub fn whisper_ready(&self) -> bool {
        self.installed(&[
            "model.bin",
            "config.json",
            "tokenizer.json",
            "vocabulary.json",
        ])
    }

    pub fn ready(&self) -> bool {
        self.whisper_ready() && self.gemma_ready()
    }

    pub fn gemma_ready(&self) -> bool {
        self.installed(&["gemma-3-12b-it-Q5_K_M.gguf"])
    }

    fn weight(&self, id: &str) -> AppResult<PathBuf> {
        match id {
            "whisper" => Ok(self.directory.join("model.bin")),
            "gemma" => Ok(self.gguf()),
            "vocals" => Ok(self.vocals()),
            _ => Err(AppError::invalid("只能管理由播放器安装的模型")),
        }
    }

    fn files(&self, id: &str) -> AppResult<[PathBuf; 2]> {
        let weight = self.weight(id)?;
        let mut part = weight.clone().into_os_string();
        part.push(".part");
        Ok([weight, part.into()])
    }

    pub fn inventory(&self) -> Vec<Value> {
        let pack: Value =
            serde_json::from_str(include_str!("../../worker/model-pack.json")).unwrap();
        [
            (
                "whisper",
                self.whisper_ready(),
                pack[0]["size"].as_u64().unwrap(),
            ),
            (
                "gemma",
                self.gemma_ready(),
                pack[1]["size"].as_u64().unwrap(),
            ),
            ("vocals", self.vocals_ready(), 66_762_490),
        ]
        .into_iter()
        .map(|(id, ready, expected)| {
            let bytes: u64 = self
                .files(id)
                .unwrap()
                .into_iter()
                .filter_map(|path| std::fs::symlink_metadata(path).ok())
                .filter(|file| file.is_file())
                .map(|file| file.len())
                .sum();
            serde_json::json!({"id":id,"ready":ready,"expected":expected,"bytes":bytes})
        })
        .collect()
    }

    pub fn remove(&self, id: &str) -> AppResult<()> {
        let _writing = self
            .access
            .try_write()
            .map_err(|_| AppError::busy("模型正在使用或安装，请稍后再试"))?;
        let files = self.files(id)?;
        if !std::fs::symlink_metadata(&self.directory)?.is_dir() {
            return Err(AppError::invalid("模型目录无效"));
        }
        let marker = self.directory.join("ready");
        let key = files[0].file_name().unwrap().to_string_lossy();
        if let Ok(Some(Value::Object(mut sizes))) = read_json_file(&marker, 4096) {
            if sizes.remove(key.as_ref()).is_some() {
                write_atomic(&marker, &serde_json::to_vec(&sizes)?)?;
            }
        }
        for file in files {
            match std::fs::symlink_metadata(&file) {
                Ok(meta) if meta.is_file() => std::fs::remove_file(file)?,
                Ok(_) => return Err(AppError::invalid("模型路径不是普通文件")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    pub fn record_usage(&self, folder: &Path) {
        if let Ok(Some(data)) = read_json_file(&folder.join("usage.json"), 4096) {
            let _ = write_atomic(
                &self.directory.join("last-usage.json"),
                data.to_string().as_bytes(),
            );
        }
    }

    pub fn last_usage(&self) -> Option<Value> {
        read_json_file(&self.directory.join("last-usage.json"), 4096)
            .ok()
            .flatten()
    }

    pub async fn analyze(&self, request: &Value) -> AppResult<Value> {
        let _reading = self
            .access
            .try_read()
            .map_err(|_| AppError::busy("正在安装模型，请稍后再试"))?;
        if !self.gemma_ready() {
            return Err(AppError::unavailable("请先在「本地 AI」中安装模型"));
        }
        let temp = tempfile::tempdir()?;
        crate::inference::write_plan(temp.path(), true, None)?;
        write_atomic(
            &temp.path().join("request.json"),
            &serde_json::to_vec(request)?,
        )?;
        let args = vec![
            "--lesson".into(),
            "--directory".into(),
            temp.path().display().to_string(),
            "--gguf".into(),
            self.gguf().display().to_string(),
        ];
        tokio::time::timeout(
            std::time::Duration::from_secs(360),
            worker::run(&self.program, &args, &Cancel::default(), |_| {}),
        )
        .await
        .map_err(|_| AppError::unavailable("本地解析超时，请重试"))??;
        self.record_usage(temp.path());
        let response = read_json_file(&temp.path().join("lesson.json"), 128 * 1024)?
            .ok_or_else(|| AppError::unavailable("本地模型未返回解析"))?;
        crate::lesson::validate_lesson(&response)
    }
}

#[tauri::command]
pub async fn remove_model(player: State<'_, Player>, id: String) -> AppResult<()> {
    player.engine.remove(&id)
}

#[tauri::command]
pub async fn install_models(
    app: AppHandle,
    player: State<'_, Player>,
    source: String,
    only: Option<String>,
) -> AppResult<bool> {
    let engine = &player.engine;
    let vocals = matches!(source.as_str(), "vocals" | "vocals-offline");
    if only.is_some() && (vocals || !matches!(only.as_deref(), Some("whisper" | "gemma"))) {
        return Err(AppError::invalid("请选择要安装的模型"));
    }
    if !vocals && !matches!(source.as_str(), "auto" | "china" | "official" | "offline") {
        return Err(AppError::invalid("请选择支持的模型来源"));
    }
    let _writing = engine
        .access
        .try_write()
        .map_err(|_| AppError::busy("模型正在使用或安装，请稍后再试"))?;
    if !engine.program.is_file() {
        return Err(AppError::unavailable(
            "请先在设置的「组件与诊断」中安装本地引擎，或安装完整版",
        ));
    }
    let mut args = vec![
        "--install".into(),
        source.clone(),
        "--directory".into(),
        engine.directory.display().to_string(),
    ];
    if let Some(id) = &only {
        args.extend(["--install-only".into(), id.clone()]);
    }
    if matches!(source.as_str(), "offline" | "vocals-offline") {
        let Some(folder) = app
            .dialog()
            .file()
            .set_title(if vocals {
                "选择包含 UVR-MDX-NET-Voc_FT.onnx 的文件夹"
            } else {
                "选择包含所需模型的文件夹"
            })
            .blocking_pick_folder()
        else {
            return Ok(false);
        };
        let directory = folder
            .into_path()
            .map_err(|_| AppError::invalid("请选择本地模型文件夹"))?;
        args.extend(["--offline-dir".into(), directory.display().to_string()]);
    }
    let cancel = Cancel::default();
    *engine.active.lock().unwrap() = Some(cancel.clone());
    let result = worker::run(&engine.program, &args, &cancel, |event| {
        let _ = app.emit("install-progress", event);
    })
    .await;
    engine.active.lock().unwrap().take();
    if matches!(result?, Outcome::Cancelled) {
        return Err(AppError::busy("安装已暂停，已下载的部分会保留"));
    }
    let installed = match only.as_deref() {
        Some("whisper") => engine.whisper_ready(),
        Some("gemma") => engine.gemma_ready(),
        _ if vocals => engine.vocals_ready(),
        _ => engine.ready(),
    };
    if !installed {
        return Err(AppError::unavailable("模型安装未完成，请重试"));
    }
    Ok(true)
}

#[tauri::command]
pub fn cancel_install(player: State<'_, Player>) {
    if let Some(cancel) = player.engine.active.lock().unwrap().as_ref() {
        cancel.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_removal_is_scoped_and_rejected_while_running() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().into(), temp.path().into());
        let mut engine = Engine::new(&paths);
        engine.program = temp.path().join("engine");
        std::fs::create_dir_all(&engine.directory).unwrap();
        std::fs::write(&engine.program, b"engine").unwrap();
        std::fs::write(engine.gguf(), b"gguf").unwrap();
        std::fs::write(engine.directory.join("model.bin"), b"whisper").unwrap();
        std::fs::write(engine.directory.join("model.bin.part"), b"part").unwrap();
        std::fs::write(
            engine.directory.join("ready"),
            r#"{"gemma-3-12b-it-Q5_K_M.gguf":4}"#,
        )
        .unwrap();
        assert_eq!(engine.inventory()[0]["bytes"], 11);
        assert!(engine.remove("../../engine").is_err());
        let reading = engine.access.try_read().unwrap();
        assert!(engine.remove("whisper").is_err());
        drop(reading);
        engine.remove("whisper").unwrap();
        assert_eq!(engine.inventory()[0]["bytes"], 0);
        assert!(engine.gemma_ready());
        assert!(engine.program.is_file());
        engine.remove("gemma").unwrap();
        assert!(!engine.gemma_ready());
        assert!(engine.directory.join("ready").is_file());
    }

    #[test]
    fn repairs_missing_or_incorrect_turbo_config_without_changing_weights() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().into(), temp.path().into());
        let engine = Engine::new(&paths);
        std::fs::create_dir_all(&engine.directory).unwrap();
        let config = engine.directory.join("preprocessor_config.json");
        let weights = engine.directory.join("model.bin");
        std::fs::write(&weights, "existing model").unwrap();
        for previous in [None, Some(r#"{"feature_size":80}"#), Some("{")] {
            if let Some(contents) = previous {
                std::fs::write(&config, contents).unwrap();
            }
            engine.ensure_whisper_config().unwrap();
            let value = read_json_file(&config, 4096).unwrap().unwrap();
            assert_eq!(value["feature_size"], 128);
            assert_eq!(value["sampling_rate"], 16000);
            assert_eq!(value["hop_length"], 160);
            assert_eq!(value["chunk_length"], 30);
            assert_eq!(std::fs::read(&weights).unwrap(), b"existing model");
        }
        let valid = std::fs::read_to_string(&config).unwrap() + "\n";
        std::fs::write(&config, &valid).unwrap();
        engine.ensure_whisper_config().unwrap();
        assert_eq!(std::fs::read_to_string(&config).unwrap(), valid);
    }

    #[test]
    fn partial_setup_cannot_be_used() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().into(), temp.path().into());
        let mut engine = Engine::new(&paths);
        engine.program = temp.path().join("engine");
        std::fs::create_dir_all(&engine.directory).unwrap();
        std::fs::write(&engine.program, "engine").unwrap();
        std::fs::write(engine.gguf(), "gguf").unwrap();
        for name in [
            "model.bin",
            "tokenizer.json",
            "config.json",
            "vocabulary.json",
        ] {
            std::fs::write(engine.directory.join(name), "fixture").unwrap();
        }
        assert!(!engine.ready());
        std::fs::write(engine.directory.join("ready"), r#"{"model.bin":7,"config.json":7,"tokenizer.json":7,"vocabulary.json":7,"gemma-3-12b-it-Q5_K_M.gguf":4}"#).unwrap();
        assert!(engine.ready());
        std::fs::write(engine.gguf(), "bad").unwrap();
        assert!(!engine.ready());
        std::fs::remove_file(engine.gguf()).unwrap();
        assert!(!engine.ready());
        assert!(engine.whisper_ready());
    }
}
