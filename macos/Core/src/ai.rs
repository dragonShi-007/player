use crate::{
    paths::AppPaths,
    transcript_cache::Cache,
    worker::{Cancel, Outcome},
    *,
};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread::JoinHandle,
};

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

fn program(paths: &AppPaths) -> PathBuf {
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
    fn cache(&self, paths: &AppPaths) -> AppResult<Cache> {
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
        self.cache(paths)
            .and_then(|cache| cache.for_display(None))
            .ok()
            .flatten()
            .unwrap_or_default()
    }
}

#[derive(Default)]
struct Progress {
    detail: String,
    revision: u64,
}
#[derive(Default)]
pub struct Task {
    cancel: Cancel,
    thread: Option<JoinHandle<()>>,
    progress: Arc<Mutex<Progress>>,
}
impl Task {
    pub fn busy(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
    pub fn cancel(&self) {
        self.cancel.cancel()
    }
    pub fn shutdown(&mut self) {
        self.cancel();
        if let Some(job) = self.thread.take() {
            let _ = job.join();
        }
    }
    pub fn status(&self, paths: &AppPaths) -> Value {
        let dir = paths.models().join("learning-v1");
        let p = self.progress.lock().unwrap();
        json!({"running":self.busy(),"detail":p.detail,"revision":p.revision,"engine":program(paths).is_file(),
            "whisper":installed(&dir,SPEECH),"gemma":installed(&dir,&[MODEL])})
    }
    pub fn start(
        &mut self,
        paths: AppPaths,
        source: Option<Source>,
        model: Option<&str>,
    ) -> AppResult<()> {
        if self.busy() {
            return Err(AppError::busy("已有任务运行中"));
        }
        let exe = program(&paths);
        if !exe.is_file() {
            return Err(AppError::unavailable("请先安装配套引擎"));
        }
        let dir = paths.models().join("learning-v1");
        let temp = tempfile::tempdir()?;
        let mut args: Vec<String>;
        let cache = if let Some(s) = source {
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
            args = worker::worker_args(&job, &plan, temp.path(), &runtime);
            args.push("--transcript-only".into());
            if let Some(track) = s.track {
                args.extend(["--audio-track".into(), track.to_string()])
            } else {
                args.push("--audio-only".into())
            }
            if translate {
                args.extend(["--gguf".into(), gguf.display().to_string()])
            }
            inference::write_plan(
                temp.path(),
                false,
                inference::mlx_directory(&paths.models()),
            )?;
            Some(s.cache(&paths)?)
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
        self.cancel = Cancel::default();
        let cancel = self.cancel.clone();
        let progress = self.progress.clone();
        progress.lock().unwrap().detail = "正在准备…".into();
        self.thread = Some(std::thread::Builder::new().spawn(move || {
            let result = (|| -> AppResult<()> {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                let read = |name: &str| {
                    store::read_json_file(&temp.path().join(name), 96 << 20)?
                        .ok_or_else(|| AppError::internal("未找到生成的字幕"))
                };
                let mut logging = false;
                let mut key = None;
                let outcome = rt.block_on(worker::run(&exe, &args, &cancel, |event| {
                    let mut p = progress.lock().unwrap();
                    if !event.detail.is_empty() {
                        p.detail = event.detail
                    }
                    if let Some(c) = &cache {
                        if event.stage == "extracted" {
                            if let Ok(doc) = read("subtitle-progress.json") {
                                key = doc.get("sourceKey").cloned();
                                logging = c.snapshot(&doc, "mixed").is_ok();
                                p.revision += 1;
                            }
                        }
                        if let Some(update) = event.translation.filter(|_| logging) {
                            logging = c.append(&update).is_ok();
                            p.revision += 1;
                        }
                    }
                }))?;
                if matches!(outcome, Outcome::Cancelled) {
                    return Err(AppError::busy("任务已取消"));
                }
                if let Some(c) = cache {
                    let mut doc = read("transcript.json")?;
                    if let Some(key) = key {
                        doc["sourceKey"] = key
                    }
                    c.snapshot(&doc, "mixed")?;
                    progress.lock().unwrap().revision += 1;
                }
                Ok(())
            })();
            progress.lock().unwrap().detail = result
                .err()
                .map(|e| e.message)
                .unwrap_or_else(|| "任务完成".into());
        })?);
        Ok(())
    }
}
