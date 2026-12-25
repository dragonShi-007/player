use crate::error::{AppError, AppResult};
use crate::ollama::{valid_model, Ollama};
use crate::paths::AppPaths;
use crate::store::{read_json_file, write_atomic, Job, Settings};
use crate::worker::{self, Cancel, Outcome, RunPlan, WorkerRuntime};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

const SUBTITLE_LIMIT: u64 = 16 * 1024 * 1024;

struct Session {
    source: PathBuf,
    directory: tempfile::TempDir,
}

pub struct Player {
    pub engine: crate::setup::Engine,
    paths: AppPaths,
    settings: Settings,
    session: tokio::sync::Mutex<Option<Session>>,
    active: Mutex<Option<Cancel>>,
}

impl Player {
    pub fn new(paths: AppPaths) -> Self {
        Self {
            engine: crate::setup::Engine::new(&paths),
            settings: Settings::load(&paths.config()),
            paths,
            session: tokio::sync::Mutex::new(None),
            active: Mutex::new(None),
        }
    }

    fn runtime(&self) -> AppResult<WorkerRuntime> {
        let paths = &self.paths;
        let mut runtime = WorkerRuntime {
            python: paths.python(),
            ffmpeg: paths.ffmpeg(),
            ffprobe: paths.ffprobe(),
            script: paths.worker(),
            whisper: paths.whisper(&self.settings.whisper_size),
            ollama: crate::ollama::local_url(&self.settings.ollama)?,
            device: self.settings.device.clone(),
            ocr_helper: paths.ocr_helper(),
        };
        if cfg!(debug_assertions) {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
            runtime.script = root.join("worker/pipeline.py");
            let venv = root.join(if cfg!(windows) {
                ".venv/Scripts/python.exe"
            } else {
                ".venv/bin/python3"
            });
            if venv.is_file() {
                runtime.python = venv;
            }
            let python = if cfg!(windows) { "python" } else { "python3" };
            for (path, name) in [
                (&mut runtime.python, python),
                (&mut runtime.ffmpeg, "ffmpeg"),
                (&mut runtime.ffprobe, "ffprobe"),
            ] {
                if !path.is_file() {
                    *path = crate::paths::which(name, &[]).ok_or_else(|| {
                        AppError::unavailable(format!("未找到 {name}，请先配置本地字幕环境"))
                    })?;
                }
            }
        }
        if [
            &runtime.python,
            &runtime.script,
            &runtime.ffmpeg,
            &runtime.ffprobe,
        ]
        .iter()
        .any(|path| !path.is_file())
        {
            return Err(AppError::unavailable(
                "未安装完整字幕运行环境，仍可导入本地字幕",
            ));
        }
        Ok(runtime)
    }
}

fn selected_file(app: &AppHandle, path: &Path, allowed: &[&str]) -> AppResult<()> {
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    if !path.is_absolute()
        || !allowed
            .iter()
            .any(|ext| ext.eq_ignore_ascii_case(extension))
        || !app.asset_protocol_scope().is_allowed(path)
        || !path.is_file()
    {
        return Err(AppError::invalid(
            "请通过文件选择器或拖放打开支持的本地文件",
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn read_subtitle(app: AppHandle, path: PathBuf) -> AppResult<String> {
    selected_file(&app, &path, &["srt", "vtt", "json"])?;
    if tokio::fs::metadata(&path).await?.len() > SUBTITLE_LIMIT {
        return Err(AppError::invalid("字幕文件不能超过 16 MB"));
    }
    tokio::fs::read_to_string(path)
        .await
        .map_err(|_| AppError::invalid("无法读取字幕，请使用 UTF-8 编码"))
}

#[tauri::command]
pub async fn save_subtitle(app: AppHandle, text: String) -> AppResult<bool> {
    let picked = app
        .dialog()
        .file()
        .add_filter("SRT 字幕", &["srt"])
        .set_file_name("双语字幕.srt")
        .blocking_save_file();
    let Some(file) = picked else { return Ok(false) };
    let path = file
        .into_path()
        .map_err(|_| AppError::invalid("请选择本地保存位置"))?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("srt"))
    {
        return Err(AppError::invalid("请使用 .srt 扩展名"));
    }
    write_atomic(&path, text.as_bytes())?;
    Ok(true)
}

#[tauri::command]
pub async fn model_options(player: State<'_, Player>) -> AppResult<Value> {
    let mut models = match Ollama::new(&player.settings.ollama) {
        Ok(client) => client.local_models().await.unwrap_or_default(),
        Err(_) => vec![],
    };
    models.retain(|name| name != crate::setup::MODEL);
    let ready = player.engine.ready();
    if ready {
        models.insert(0, crate::setup::MODEL.into());
    }
    let whisper = player.paths.whisper(&player.settings.whisper_size);
    let manual = ["model.bin", "tokenizer.json", "config.json"]
        .iter()
        .all(|name| whisper.join(name).is_file());
    Ok(
        json!({"models": models, "preferred": player.settings.translation_model,
        "whisper": whisper, "installed": ready || manual, "ready": ready,
        "engine": player.engine.program.is_file(), "manual": manual}),
    )
}

#[tauri::command]
pub async fn analyze_sentence(
    player: State<'_, Player>,
    transcript: Value,
    index: usize,
    model: String,
    language: String,
) -> AppResult<Value> {
    let rows = transcript["segments"]
        .as_array()
        .ok_or_else(|| AppError::invalid("缺少字幕"))?;
    if rows.len() > 5
        || index >= rows.len()
        || !matches!(language.as_str(), "en" | "zh")
        || rows.iter().any(|row| {
            ["text", "en", "zh"].iter().any(|key| {
                !row[key]
                    .as_str()
                    .is_some_and(|text| text.chars().count() <= 6000)
            })
        })
    {
        return Err(AppError::invalid("字幕内容或解析语言无效"));
    }
    if model == crate::setup::MODEL {
        let request = crate::lesson::request(&transcript, index, &model, &language);
        let lesson = player.engine.analyze(&request).await?;
        return Ok(json!({"lesson": lesson, "model": "Google Gemma 3 12B Q5_K_M", "language": language}));
    }
    let client = Ollama::new(&player.settings.ollama)?;
    client.verify_local(&model).await?;
    let lesson = crate::lesson::generate(&client, &transcript, index, &model, &language).await?;
    Ok(json!({"lesson": lesson, "model": model, "language": language}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Generation {
    path: PathBuf,
    model: String,
    language: String,
    retry: bool,
    segment_id: Option<u64>,
}

#[tauri::command]
pub async fn generate_subtitles(
    app: AppHandle,
    player: State<'_, Player>,
    request: Generation,
) -> AppResult<Value> {
    selected_file(&app, &request.path, &["mp4", "m4v", "mov", "webm"])?;
    if !valid_model(&request.model) || !matches!(request.language.as_str(), "auto" | "en" | "zh") {
        return Err(AppError::invalid("请选择本地翻译模型和有效语言"));
    }
    let mut session = player
        .session
        .try_lock()
        .map_err(|_| AppError::busy("正在处理另一个字幕任务"))?;
    let _reading = player
        .engine
        .access
        .try_read()
        .map_err(|_| AppError::busy("请等待模型安装完成"))?;
    let local = request.model == crate::setup::MODEL;
    if local && !player.engine.ready() {
        return Err(AppError::unavailable("请先在「本地 AI」中安装模型"));
    }
    let portable = player.engine.program.is_file();
    let runtime = if portable {
        WorkerRuntime {
            python: player.engine.program.clone(),
            script: PathBuf::new(),
            ffmpeg: PathBuf::new(),
            ffprobe: PathBuf::new(),
            ocr_helper: None,
            whisper: if player.engine.ready() {
                player.engine.directory.clone()
            } else {
                player.paths.whisper(&player.settings.whisper_size)
            },
            ollama: player.settings.ollama.clone(),
            device: if local {
                "cpu".into()
            } else {
                player.settings.device.clone()
            },
        }
    } else {
        player.runtime()?
    };
    if !request.retry && !runtime.whisper.join("model.bin").is_file() {
        return Err(AppError::unavailable("请先安装本地语音识别模型"));
    }
    let next = if request.retry {
        None
    } else {
        Some(Session {
            source: request.path.clone(),
            directory: tempfile::tempdir()?,
        })
    };
    let current = next
        .as_ref()
        .or(session.as_ref())
        .filter(|current| current.source == request.path)
        .ok_or_else(|| AppError::invalid("视频已变更，请重新生成字幕"))?;
    let job = Job {
        input: request.path.to_string_lossy().into_owned(),
        model: request.model,
        language: request.language,
        ..Default::default()
    };
    let plan = RunPlan {
        kind: if request.retry { "retry" } else { "subtitles" }.into(),
        retry_segment: request.segment_id,
        ..Default::default()
    };
    let mut args = worker::worker_args(&job, &plan, current.directory.path(), &runtime);
    if portable {
        args[0] = "--portable".into();
    }
    if local {
        args.extend(["--gguf".into(), player.engine.gguf().display().to_string()]);
    }
    args.push("--transcript-only".into());
    let cancel = Cancel::default();
    *player.active.lock().unwrap() = Some(cancel.clone());
    let result = worker::run(&runtime.python, &args, &cancel, |event| {
        let _ = app.emit("subtitle-progress", event);
    })
    .await;
    player.active.lock().unwrap().take();
    if matches!(result?, Outcome::Cancelled) {
        return Err(AppError::busy("已取消生成"));
    }
    let transcript = read_json_file(
        &current.directory.path().join("transcript.json"),
        SUBTITLE_LIMIT,
    )?
    .ok_or_else(|| AppError::internal("没有生成可读取的字幕"))?;
    if next.is_some() {
        *session = next;
    }
    Ok(transcript)
}

#[tauri::command]
pub fn cancel_generation(player: State<'_, Player>) {
    if let Some(cancel) = player.active.lock().unwrap().as_ref() {
        cancel.cancel();
    }
}
