use crate::{
    paths::AppPaths,
    transcript_cache::Cache,
    worker::{Cancel, Outcome},
    *,
};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const LITE: Option<&str> = option_env!("DAOWAVE_ENGINE_HASH");
const MODEL: &str = "gemma-3-12b-it-Q5_K_M.gguf";
const SPEECH: &[&str] = &[
    "model.bin",
    "tokenizer.json",
    "config.json",
    "vocabulary.json",
];

fn installed(dir: &Path, names: &[&str]) -> bool {
    let Ok(Some(marker)) = store::read_json_file(&dir.join("ready"), 4096) else {
        return false;
    };
    names.iter().all(|&name| {
        dir.join(name)
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0 && Some(m.len()) == marker[name].as_u64())
    })
}

pub fn program(paths: &AppPaths) -> PathBuf {
    LITE.map(|hash| paths.data.join("engines").join(hash))
        .unwrap_or_else(|| paths.runtime.clone())
        .join("learning-engine")
}

pub fn install_engine(paths: &AppPaths, file: &Path) -> AppResult<()> {
    let expected = LITE.ok_or_else(|| AppError::invalid("当前版本已内置引擎"))?;
    let dest = program(paths);
    let dir = dest.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    std::io::copy(&mut std::fs::File::open(file)?, &mut temp)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(temp.path())?, &mut hash)?;
    if format!("{:x}", hash.finalize()) != expected {
        return Err(AppError::invalid("请选择同一次构建生成的引擎"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o700))?;
    }
    temp.persist(dest).map_err(|e| e.error)?;
    Ok(())
}

#[derive(Clone)]
pub struct Source {
    pub path: PathBuf,
    pub folder: Option<PathBuf>,
    pub track: Option<usize>,
}
impl Source {
    pub fn cache(&self, paths: &AppPaths) -> AppResult<Cache> {
        if let (Some(folder), Some(track)) = (&self.folder, self.track) {
            return Cache::library(folder, &self.path, track);
        }
        let dir = paths.models().join("learning-v1");
        let mut files = ["model.bin", "tokenizer.json", "config.json"]
            .map(|s| dir.join(s))
            .to_vec();
        if let Some(mlx) = inference::mlx_directory(&paths.models()) {
            files
                .extend(["config.json", "weights.safetensors", "weights.npz"].map(|s| mlx.join(s)));
        }
        Cache::new(&paths.data, &self.path, self.track, &files)
    }
    pub fn captions(&self, paths: &AppPaths) -> Value {
        captions::display(self, paths)
    }
}

pub fn status(paths: &AppPaths) -> Value {
    let dir = paths.models().join("learning-v1");
    json!({"engine":program(paths).is_file(),"whisper":installed(&dir,SPEECH),"gemma":installed(&dir,&[MODEL])})
}

pub fn run(
    paths: &AppPaths,
    source: Option<Source>,
    model: Option<&str>,
    retry: Option<Cache>,
    folder: &Path,
    cancel: &Cancel,
    mut update: impl FnMut(&str, f64, bool),
) -> AppResult<()> {
    let exe = program(paths);
    if !exe.is_file() {
        return Err(AppError::unavailable("请先安装配套引擎"));
    }
    let dir = paths.models().join("learning-v1");
    std::fs::create_dir_all(folder)?;
    let mut args: Vec<String>;
    let translating = retry.is_some();
    let mut original_key = None;
    let cache = if let Some(target) = retry {
        let doc = target
            .load()?
            .ok_or_else(|| AppError::invalid("请先选择字幕或识别原文"))?;
        if !doc["segments"].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|r| r["zh"].as_str().unwrap_or("").trim().is_empty())
        }) {
            return Ok(());
        }
        if !installed(&dir, &[MODEL]) {
            return Err(AppError::invalid("补译需要先安装 Gemma"));
        }
        original_key = doc.get("sourceKey").cloned();
        store::write_atomic(
            &folder.join("subtitle-progress.json"),
            &serde_json::to_vec(&doc)?,
        )?;
        args = vec![
            "--portable".into(),
            "--translate-captions".into(),
            "--transcript-only".into(),
            "--directory".into(),
            folder.display().to_string(),
            "--gguf".into(),
            dir.join(MODEL).display().to_string(),
            "--translation-model".into(),
            "local:gemma-3-12b".into(),
        ];
        inference::write_plan(folder, false, None)?;
        Some(target)
    } else if let Some(s) = source.as_ref() {
        if !installed(&dir, SPEECH) {
            return Err(AppError::unavailable("请先在本地 AI 中安装语音模型"));
        }
        let gguf = dir.join(MODEL);
        let translate = installed(&dir, &[MODEL]);
        const CONFIG: &[u8] = include_bytes!("../../../worker/preprocessor_config.json");
        let config = dir.join("preprocessor_config.json");
        if store::read_json_file(&config, 4096).ok().flatten()
            != Some(serde_json::from_slice(CONFIG)?)
        {
            store::write_atomic(&config, CONFIG)?;
        }
        let ffmpeg = paths.runtime.join("ffmpeg");
        let runtime = worker::WorkerRuntime {
            python: exe.clone(),
            script: "--portable".into(),
            ffmpeg: ffmpeg.clone(),
            ffprobe: ffmpeg,
            ocr_helper: None,
            whisper: dir.clone(),
            ollama: String::new(),
            device: "cpu".into(),
        };
        let job = store::Job {
            input: s.path.to_string_lossy().into_owned(),
            language: "mixed".into(),
            model: if translate {
                "local:gemma-3-12b".into()
            } else {
                String::new()
            },
            ..Default::default()
        };
        let plan = worker::RunPlan {
            kind: "subtitles".into(),
            ..Default::default()
        };
        args = worker::worker_args(&job, &plan, folder, &runtime);
        args.push("--transcript-only".into());
        args.extend([
            "--speech-journal".into(),
            folder.join("speech.jsonl").display().to_string(),
        ]);
        if let Some(track) = s.track {
            args.extend(["--audio-track".into(), track.to_string()])
        } else {
            args.push("--audio-only".into())
        }
        if translate {
            args.extend(["--gguf".into(), gguf.display().to_string()])
        }
        inference::write_plan(folder, false, inference::mlx_directory(&paths.models()))?;
        Some(s.cache(paths)?)
    } else {
        let Some(model @ ("whisper" | "gemma")) = model else {
            return Err(AppError::invalid("未知模型"));
        };
        args = vec![
            "--install".into(),
            "auto".into(),
            "--directory".into(),
            dir.display().to_string(),
            "--install-only".into(),
            model.into(),
        ];
        None
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let read = |name: &str| {
        store::read_json_file(&folder.join(name), 96 << 20)?
            .ok_or_else(|| AppError::internal("未找到生成的字幕"))
    };
    let mut logging = translating;
    let mut key = None;
    let outcome = rt.block_on(worker::run(&exe, &args, cancel, |event| {
        let mut changed = false;
        if let Some(c) = &cache {
            if !translating && event.stage == "extracted" {
                if let Ok(doc) = read("subtitle-progress.json") {
                    key = doc.get("sourceKey").cloned();
                    logging = c.snapshot(&doc, "mixed").is_ok();
                    if logging {
                        let _ = captions::generated(source.as_ref().unwrap());
                    }
                    changed = true;
                }
            }
            if let Some(update) = event.translation.filter(|_| logging) {
                logging = c.append(&update).is_ok();
                changed = true;
            }
        }
        update(&event.detail, event.progress, changed);
    }))?;
    if matches!(outcome, Outcome::Cancelled) {
        return Err(AppError::busy("任务已取消"));
    }
    if let Some(c) = cache {
        let mut doc = read("transcript.json")?;
        if let Some(key) = original_key.or(key) {
            doc["sourceKey"] = key
        }
        c.snapshot(&doc, "mixed")?;
        if !translating {
            captions::generated(source.as_ref().unwrap())?;
        }
        update("已保存识别结果", 100., true);
    }
    Ok(())
}
