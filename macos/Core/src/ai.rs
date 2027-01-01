use crate::{
    paths::AppPaths,
    transcript_cache::Cache,
    worker::{Cancel, Outcome},
    *,
};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const LITE: Option<&str> = option_env!("DAOWAVE_ENGINE_HASH");
use models::GEMMA as MODEL;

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

pub use models::status;

fn configure_translation(plan: &mut Value, options: &Value, language: &str, speech_and_text: bool) {
    let cpu = plan["cpuOnly"] == true;
    let parallel = speech_and_text
        && !matches!(language, "zh" | "yue")
        && !cpu
        && options["parallel"] != false
        && plan["appleSilicon"] == true
        && plan["parallelEligible"] == true;
    if parallel {
        // Keep Metal exclusively for Gemma while Whisper decodes on CPU.
        plan["mlxModel"] = Value::Null;
    }
    plan["parallelTranslation"] = json!(parallel);
    plan["translationCpuOnly"] = json!(cpu);
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    paths: &AppPaths,
    source: Option<&Source>,
    model: Option<&str>,
    retry: Option<Cache>,
    options: &Value,
    folder: &Path,
    cancel: &Cancel,
    load: &Mutex<inference::PlaybackLoad>,
    mut update: impl FnMut(&str, f64, bool),
    mut stream: impl FnMut(&worker::WorkerEvent),
) -> AppResult<()> {
    let exe = program(paths);
    if !exe.is_file() {
        return Err(AppError::unavailable("请先安装配套引擎"));
    }
    let dir = paths.models().join("learning-v1");
    std::fs::create_dir_all(folder)?;
    let mut args: Vec<String>;
    let translating = retry.is_some();
    let ready = status(paths);
    let cpu = options["cpu"] == true;
    let language = models::language(options)?;
    let translate = ready["gemma"] == true && options["original"] != true;
    let mut original_key = None;
    let mut original_language = language.to_owned();
    let mut original_lyrics = None;
    let mut imported = false;
    let cache = if let Some(target) = retry {
        let doc = target
            .load()?
            .ok_or_else(|| AppError::invalid("请先选择字幕或识别原文"))?;
        let segment = options["segment"].as_u64();
        if !doc["segments"].as_array().is_some_and(|rows| {
            rows.iter().enumerate().any(|(i, r)| {
                r["zh"].as_str().unwrap_or("").trim().is_empty()
                    && (r["nonSpeech"] != true || segment == Some(i as u64))
            })
        }) {
            return Ok(());
        }
        if ready["gemma"] != true {
            return Err(AppError::invalid("补译需要先安装 Gemma"));
        }
        original_key = doc.get("sourceKey").cloned();
        original_lyrics = doc.get("lyrics").cloned();
        original_language = doc["requestedLanguage"]
            .as_str()
            .unwrap_or("auto")
            .to_owned();
        imported = doc["imported"] == true;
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
        if let Some(index) = segment {
            if doc["segments"].get(index as usize).is_none() {
                return Err(AppError::invalid("指定的字幕已不存在"));
            }
            args.extend(["--segment-id".into(), index.to_string()]);
        }
        // Edited lyrics can lack the recognizer's lyrics metadata.
        if source.is_some_and(|s| s.track.is_none()) {
            args.push("--audio-only".into());
        }
        Some(target)
    } else if let Some(s) = source {
        if ready["whisper"] != true {
            return Err(AppError::unavailable("请先在本地 AI 中安装语音模型"));
        }
        let gguf = dir.join(MODEL);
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
            language: language.into(),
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
            args.push("--audio-only".into());
            if options["vocals"] == true {
                if ready["vocals"] != true {
                    return Err(AppError::invalid(
                        "请先安装 UVR 人声分离模型，或关闭人声分离",
                    ));
                }
                args.extend([
                    "--vocals-model".into(),
                    dir.join(models::VOCALS).display().to_string(),
                ]);
            }
            if options["enhance"] == true {
                args.push("--enhance".into());
            }
        }
        if translate {
            args.extend(["--gguf".into(), gguf.display().to_string()])
        } else {
            args.push("--original-only".into());
        }
        Some(s.cache(paths)?)
    } else {
        args = models::install_args(paths, model.ok_or_else(mpv::failed)?, options)?;
        None
    };
    // The NAS entry point shares --portable but only the Mac client uses
    // --desktop. Network access is closed except inside model downloads.
    args.push("--desktop".into());
    if cache.is_some() {
        let mlx = if translating || cpu {
            None
        } else {
            inference::mlx_directory(&paths.models())
        };
        inference::write_plan(folder, cpu, mlx)?;
        let file = folder.join("inference.json");
        let mut plan = store::read_json_file(&file, 65536)?.ok_or_else(mpv::failed)?;
        configure_translation(&mut plan, options, language, !translating && translate);
        plan["soundFilter"] = json!(
            !translating
                && source.is_some_and(|s| s.track.is_some())
                && options["soundFilter"] != false
        );
        store::write_atomic(&file, &serde_json::to_vec(&plan)?)?;
        inference::schedule(folder, load)?;
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let read = |name: &str| {
        store::read_json_file(&folder.join(name), 96 << 20)?
            .ok_or_else(|| AppError::internal("未找到生成的字幕"))
    };
    let mut logging = translating;
    let mut key = None;
    let mut save_error = None;
    let outcome = rt.block_on(worker::run(&exe, &args, cancel, |event| {
        let mut changed = false;
        if let Some(c) = &cache {
            if event.recognition.is_some()
                || matches!(
                    event.stage.as_str(),
                    "recognition-reset" | "translation-preview"
                )
            {
                stream(&event);
            }
            if !translating && event.stage == "extracted" {
                if let Ok(doc) = read("subtitle-progress.json") {
                    key = doc.get("sourceKey").cloned();
                    match c
                        .snapshot(&doc, language)
                        .and_then(|_| captions::generated(source.unwrap()))
                    {
                        Ok(()) => logging = true,
                        Err(error) => save_error = Some(error),
                    }
                    stream(&event);
                    changed = true;
                }
            }
            if let Some(change) = event
                .translation
                .as_ref()
                .filter(|_| logging && event.stage != "translation-preview")
            {
                if let Err(error) = c.append(change) {
                    save_error = Some(error);
                    logging = false
                } else {
                    stream(&event);
                }
            }
        }
        update(&event.detail, event.progress, changed);
    }));
    if cache.is_some() {
        if let Ok(mut usage) = read("usage.json") {
            if let Ok(plan) = read("inference.json") {
                for key in ["tier", "threads", "batch"] {
                    usage[key] = plan[key].clone();
                }
            }
            let _ = store::write_atomic(&dir.join("last-usage.json"), &serde_json::to_vec(&usage)?);
        }
    }
    if let Some(err) = save_error {
        return Err(err);
    }
    if matches!(outcome?, Outcome::Cancelled) {
        return Err(AppError::busy("任务已取消"));
    }
    if let Some(c) = cache {
        let mut doc = read("transcript.json")?;
        if let Some(key) = original_key.or(key) {
            doc["sourceKey"] = key
        }
        if imported {
            doc["imported"] = json!(true);
        }
        if let Some(lyrics) = original_lyrics {
            doc["lyrics"] = lyrics
        }
        c.snapshot(&doc, &original_language)?;
        if !translating {
            captions::generated(source.unwrap())?;
        }
        update("已保存识别结果", 100., true);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_eligible_speech_jobs_reserve_metal_for_translation() {
        let base = json!({"appleSilicon":true,"parallelEligible":true,"mlxModel":"mlx"});
        for language in ["mixed", "auto", "en"] {
            let mut plan = base.clone();
            configure_translation(&mut plan, &json!({}), language, true);
            assert_eq!(plan["parallelTranslation"], true);
            assert!(plan["mlxModel"].is_null());
        }
        for (options, language, translate) in [
            (json!({"parallel":false}), "en", true),
            (json!({}), "zh", true),
            (json!({}), "yue", true),
            (json!({}), "mixed", false),
        ] {
            let mut plan = base.clone();
            configure_translation(&mut plan, &options, language, translate);
            assert_eq!(plan["parallelTranslation"], false);
            assert_eq!(plan["mlxModel"], "mlx");
        }
        for flag in ["appleSilicon", "parallelEligible", "cpuOnly"] {
            let mut plan = base.clone();
            plan[flag] = json!(flag == "cpuOnly");
            configure_translation(&mut plan, &json!({"parallel":true}), "mixed", true);
            assert_eq!(plan["parallelTranslation"], false);
            assert_eq!(plan["translationCpuOnly"], flag == "cpuOnly");
        }
    }
}
