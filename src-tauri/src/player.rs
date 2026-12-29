use crate::error::{AppError, AppResult};
use crate::inference;
use crate::lyrics::{self, LyricsModel};
use crate::music::{self, AudioLyricsFile, ImportMode, MusicTrack};
use crate::ollama::{valid_model, Ollama};
use crate::paths::AppPaths;
use crate::store::{read_json_file, write_atomic, Job, Settings};
use crate::transcript_cache::{self, Cache};
use crate::worker::{self, Cancel, Outcome, RunPlan, Translation, WorkerEvent, WorkerRuntime};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

const SUBTITLE_LIMIT: u64 = 16 * 1024 * 1024;
// Word timings in an eight-hour transcript can exceed the sidecar import limit.
const GENERATED_LIMIT: u64 = 48 * 1024 * 1024;

pub struct Player {
    pub engine: crate::setup::Engine,
    pub(crate) paths: AppPaths,
    settings: Settings,
    session: tokio::sync::Mutex<()>,
    load: Mutex<inference::PlaybackLoad>,
    restore: Mutex<Option<crate::data::Restore>>,
    analysis: tokio::sync::Mutex<()>,
    active: Mutex<Option<(String, PathBuf, Cancel)>>,
    music: Arc<Mutex<()>>,
}

impl Player {
    pub fn new(paths: AppPaths) -> Self {
        Self {
            engine: crate::setup::Engine::new(&paths),
            settings: Settings::load(&paths.config()),
            paths,
            session: tokio::sync::Mutex::new(()),
            load: Mutex::new(inference::PlaybackLoad::default()),
            restore: Mutex::new(None),
            analysis: tokio::sync::Mutex::new(()),
            active: Mutex::new(None),
            music: Arc::new(Mutex::new(())),
        }
    }

    pub fn stop_generation(&self) {
        if let Some((_, _, cancel)) = self.active.lock().unwrap().as_ref() {
            cancel.cancel();
        }
    }

    pub(crate) fn in_use(&self, path: &Path) -> bool {
        self.active.lock().unwrap().as_ref().is_some_and(|(_, current, _)| current == path)
    }

    pub(crate) fn transcript_cache(&self, path: &Path, track: Option<usize>) -> AppResult<Cache> {
        if let Some(index) = track {
            if let Some(folder) = crate::video_library::Roots::load(&self.paths)?.folder(path) {
                return Cache::library(&folder, path, index);
            }
        }
        let whisper = if self.engine.program.is_file() && self.engine.whisper_ready() {
            self.engine.directory.clone()
        } else {
            self.paths.whisper(&self.settings.whisper_size)
        };
        let mut files = vec![whisper.join("model.bin"), whisper.join("tokenizer.json"), whisper.join("config.json")];
        if let Some(mlx) = inference::mlx_directory(&self.paths.models()) {
            for name in ["config.json", "weights.safetensors", "weights.npz"] {
                files.push(mlx.join(name));
            }
        }
        if track.is_none() {
            files.push(self.paths.models().join("lyrics-model.json"));
            if let Some(model) = LyricsModel::load(&self.paths.models()) {
                files.push(model.directory.join("model.bin"));
                files.push(model.directory.join("tokenizer.json"));
                files.push(model.directory.join("config.json"));
            }
        }
        Cache::new(&self.paths.data, path, track, &files)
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

pub fn selected_video(app: &AppHandle, path: &Path) -> AppResult<()> {
    let extensions: Vec<&str> = serde_json::from_str(include_str!("../../src/learning/video-extensions.json"))?;
    selected_file(app, path, &extensions)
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
pub fn find_audio_lyrics(app: AppHandle, player: State<'_, Player>, path: PathBuf) -> AppResult<Option<AudioLyricsFile>> {
    let extensions: Vec<&str> = serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
    selected_file(&app, &path, &extensions)?;
    if let Some(file) = music::find_lyrics_sidecar(&path)? { return Ok(Some(file)); }
    let copy = crate::data::lyric_copy(&player.paths, &path)?;
    read_json_file(&copy, 96 << 20)?.map(serde_json::from_value).transpose().map_err(Into::into)
}

#[tauri::command]
pub async fn backup_data(app: AppHandle, player: State<'_, Player>, preferences: Value) -> AppResult<Option<usize>> {
    let Some(file) = app.dialog().file().add_filter("DaoWave 备份", &["zip"])
        .set_file_name("DaoWave-backup.zip").blocking_save_file() else { return Ok(None) };
    let target = file.into_path().map_err(|_| AppError::invalid("请选择本地保存位置"))?;
    let _guard = player.session.try_lock().map_err(|_| AppError::busy("请等待识别任务结束"))?;
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || crate::data::backup(&paths, &target, preferences))
        .await.map_err(|_| AppError::internal("备份任务中断"))?.map(Some)
}

#[tauri::command]
pub async fn restore_data(app: AppHandle, player: State<'_, Player>, replace: bool) -> AppResult<Option<Value>> {
    let Some(file) = app.dialog().file().add_filter("DaoWave 备份", &["zip"]).blocking_pick_file() else { return Ok(None) };
    let source = file.into_path().map_err(|_| AppError::invalid("请选择本地备份"))?;
    let _guard = player.session.try_lock().map_err(|_| AppError::busy("请等待识别任务结束"))?;
    let paths = player.paths.clone();
    let mut plan = tokio::task::spawn_blocking(move || crate::data::prepare(&paths, &source, replace))
        .await.map_err(|_| AppError::internal("读取备份中断"))??;
    let metadata = json!({"token":plan.token, "preferences":plan.preferences.take()});
    *player.restore.lock().unwrap() = Some(plan);
    Ok(Some(metadata))
}

#[tauri::command]
pub async fn finish_restore(player: State<'_, Player>, token: String, commit: bool) -> AppResult<Value> {
    let plan = player.restore.lock().unwrap().take_if(|p| p.token == token)
        .ok_or_else(|| AppError::invalid("恢复任务已失效"))?;
    if !commit { return Ok(Value::Null); }
    let _guard = player.session.try_lock().map_err(|_| AppError::busy("请等待识别任务结束"))?;
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || plan.publish(&paths))
        .await.map_err(|_| AppError::internal("恢复任务中断"))?
}

#[tauri::command]
pub async fn inspect_data(player: State<'_, Player>, protected: Vec<String>, clean: bool) -> AppResult<Value> {
    let _guard = if clean { Some(player.session.try_lock().map_err(|_| AppError::busy("请等待识别任务结束"))?) } else { None };
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || crate::data::inspect(&paths, &protected, clean))
        .await.map_err(|_| AppError::internal("检查媒体库时中断"))?
}

#[tauri::command]
pub fn list_music(app: AppHandle, player: State<'_, Player>) -> AppResult<Vec<MusicTrack>> {
    let _guard = player.music.lock().map_err(|_| AppError::internal("音乐歌单状态异常"))?;
    let mut tracks = music::music_tracks(&player.paths)?;
    tracks.retain(music::available);
    for track in tracks.iter().filter(|track| track.linked) {
        app.asset_protocol_scope().allow_file(&track.path)
            .map_err(|_| AppError::unavailable("无法打开引用的音乐文件"))?;
    }
    Ok(tracks)
}

#[tauri::command]
pub async fn import_music(
    app: AppHandle,
    player: State<'_, Player>,
    path: PathBuf,
    mode: ImportMode,
) -> AppResult<MusicTrack> {
    let paths = player.paths.clone();
    let music_lock = Arc::clone(&player.music);
    tokio::task::spawn_blocking(move || {
        let _guard = music_lock.lock().map_err(|_| AppError::internal("音乐歌单状态异常"))?;
        crate::media::selected_audio(&app, &path)?;
        music::import(&paths, &path, mode)
    })
    .await
    .map_err(|_| AppError::internal("音乐导入任务中断"))?
}

#[tauri::command]
pub fn music_deletion_files(player: State<'_, Player>, path: PathBuf) -> AppResult<Vec<String>> {
    let _guard = player.music.lock().map_err(|_| AppError::internal("音乐歌单状态异常"))?;
    music::deletion_files(&player.paths, &path)
}

#[tauri::command]
pub fn remove_music(
    player: State<'_, Player>,
    path: PathBuf,
    confirmed_files: Option<Vec<String>>,
) -> AppResult<()> {
    let _guard = player.music.lock().map_err(|_| AppError::internal("音乐歌单状态异常"))?;
    music::remove(&player.paths, &path, confirmed_files)
}

#[tauri::command]
pub async fn set_lyrics_model(
    app: AppHandle,
    player: State<'_, Player>,
    language: Option<String>,
) -> AppResult<()> {
    let choice = if let Some(code) = language {
        if !lyrics::valid_language(&code) {
            return Err(AppError::invalid("请选择第二个语音模型对应的歌词语言"));
        }
        let Some(folder) = app.dialog().file()
            .set_title("选择可信的本地 faster-whisper 模型目录")
            .blocking_pick_folder() else {
                return Ok(());
            };
        let directory = folder.into_path().map_err(|_| AppError::invalid("请选择本地模型目录"))?;
        Some((code, directory))
    } else {
        None
    };
    LyricsModel::save(&player.paths.models(), choice)
}

#[tauri::command]
pub async fn set_mlx_model(
    app: AppHandle,
    player: State<'_, Player>,
    enabled: bool,
) -> AppResult<bool> {
    let choice = if enabled {
        let Some(folder) = app.dialog().file()
            .set_title("选择可信的本地 MLX Whisper 模型目录")
            .blocking_pick_folder() else {
                return Ok(false);
            };
        Some(folder.into_path().map_err(|_| AppError::invalid("请选择本地模型目录"))?)
    } else {
        None
    };
    inference::save_mlx(&player.paths.models(), choice)?;
    Ok(true)
}

#[tauri::command]
pub async fn model_options(player: State<'_, Player>) -> AppResult<Value> {
    let mut ollama = match Ollama::new(&player.settings.ollama) {
        Ok(client) => client.local_models().await.unwrap_or_default(),
        Err(_) => vec![],
    };
    ollama.retain(|m| m["name"] != crate::setup::MODEL);
    let mut models: Vec<String> = ollama.iter().filter_map(|m| m["name"].as_str().map(str::to_owned)).collect();
    let ready = player.engine.ready();
    if player.engine.gemma_ready() {
        models.insert(0, crate::setup::MODEL.into());
    }
    let whisper = player.paths.whisper(&player.settings.whisper_size);
    let manual = ["model.bin", "tokenizer.json", "config.json"]
        .iter()
        .all(|name| whisper.join(name).is_file());
    let mlx = inference::mlx_directory(&player.paths.models());
    let size = |file: PathBuf| file.metadata().ok().map(|m| m.len());
    Ok(
        json!({"models": models, "preferred": player.settings.translation_model,
        "whisper": whisper, "installed": player.engine.whisper_ready() || manual, "ready": ready,
        "engine": player.engine.program.is_file(), "manual": manual,
        "inventory": player.engine.inventory(), "ollama": ollama,
        "lastUsage": player.engine.last_usage(),
        "manualBytes": size(whisper.join("model.bin")),
        "mlxBytes": mlx.as_ref().and_then(|dir| size(dir.join("weights.safetensors")).or_else(|| size(dir.join("weights.npz")))),
        "performance": inference::profile(),
        "mlxModel": mlx.and_then(|path| path.file_name().map(|name| name.to_string_lossy().into_owned())),
        "vocalsReady": player.engine.vocals_ready(),
        "lyricsModel": LyricsModel::load(&player.paths.models()).map(|model| model.info())}),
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
    let _analysis = player.analysis.lock().await;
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
    run_id: String,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    video_id: Option<String>,
    model: String,
    language: String,
    #[serde(default)]
    audio_track: Option<usize>,
    #[serde(default)]
    separate_vocals: bool,
    #[serde(default)]
    cpu_only: bool,
    #[serde(default)]
    serial_models: bool,
    #[serde(default)]
    recognizer: Option<String>,
    external_speech: Option<String>,
    external_translation: Option<String>,
    #[serde(default)]
    retry: bool,
    #[serde(default)]
    captions: bool,
    #[serde(default)]
    embedded: Option<u32>,
    #[serde(default)]
    segment_id: Option<u64>,
}

// Checkpoints include the file signature for retries. Only the transcript goes to the WebView.
fn public_transcript(mut data: Value) -> Value {
    if let Some(object) = data.as_object_mut() {
        object.remove("sourceKey");
        object.remove("translationModel");
        object.remove("requestedLanguage");
    }
    data
}

#[tauri::command]
pub async fn cached_transcript(
    app: AppHandle,
    player: State<'_, Player>,
    path: PathBuf,
    audio_track: Option<usize>,
    imported: Option<bool>,
    embedded: Option<u32>,
) -> AppResult<Option<Value>> {
    if audio_track.is_some() {
        selected_video(&app, &path)?;
    } else {
        crate::media::selected_audio(&app, &path)?;
    }
    let cache = player.transcript_cache(&path, audio_track)?;
    let cache = match embedded {
        Some(index) if audio_track.is_some() => cache.caption(Some(index)),
        _ => cache,
    };
    tokio::task::spawn_blocking(move || cache.for_display(imported).map(|value| value.map(public_transcript)))
        .await
        .map_err(|_| AppError::internal("读取字幕缓存失败"))?
}

#[tauri::command]
pub async fn save_video_subtitle(
    app: AppHandle, player: State<'_, Player>, path: PathBuf, audio_track: usize,
    mut transcript: Value, embedded: Option<u32>,
) -> AppResult<bool> {
    selected_video(&app, &path)?;

    let folder = crate::video_library::Roots::load(&player.paths)?.folder(&path)
        .ok_or_else(|| AppError::invalid("未找到视频库目录"))?;
    if !transcript["segments"].as_array().is_some_and(|rows| !rows.is_empty() && rows.len() <= 30000)
        || !transcript["language"].is_string() {
        return Err(AppError::invalid("字幕内容无效"));
    }
    transcript = public_transcript(transcript);
    transcript["imported"] = json!(true);
    tokio::task::spawn_blocking(move || {
        let cache = Cache::library(&folder, &path, audio_track)?;
        if let Some(index) = embedded {
            cache.caption(Some(index)).snapshot(&transcript, "auto")?;
            return Ok(false);
        }
        cache.save_import(&transcript)
    })
        .await.map_err(|_| AppError::internal("保存字幕失败"))?
}

#[tauri::command]
pub fn playback_load(player: State<'_, Player>, playing: bool) -> AppResult<()> {
    player.load.lock().unwrap().update(playing)
}

#[tauri::command]
pub async fn clear_transcript_cache(player: State<'_, Player>) -> AppResult<()> {
    let _session = player.session.try_lock().map_err(|_| AppError::busy("请等待识别任务结束"))?;
    transcript_cache::clear(&player.paths.data)
}

fn recover_transcript(path: &Path, updates: Vec<Translation>, notice: String) -> AppResult<Value> {
    let mut saved = read_json_file(path, GENERATED_LIMIT)?
        .ok_or_else(|| AppError::internal("没有可恢复的原文"))?;
    // The worker batches disk writes. Merge even the last few sentences seen
    // before a cancellation so that retrying won't discard or repeat them.
    for update in updates {
        transcript_cache::apply(&mut saved, update);
    }
    write_atomic(path, &serde_json::to_vec(&saved)?)?;
    saved["notice"] = notice.into();
    Ok(public_transcript(saved))
}

async fn generate_transcript(
    app: AppHandle,
    player: State<'_, Player>,
    mut request: Generation,
    audio_only: bool,
    on_progress: Channel<WorkerEvent>,
) -> AppResult<Value> {
    if audio_only {
        let extensions: Vec<&str> = serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
        selected_file(&app, &request.path, &extensions)?;
    } else if let Some(id) = &request.video_id {
        let item = crate::video_library::Roots::load(&player.paths)?.open(id)?;
        if item.path != request.path { return Err(AppError::invalid("视频已变化，请重新添加任务")); }
    } else {
        selected_video(&app, &request.path)?;
    }
    let valid_language = matches!(request.language.as_str(), "auto" | "mixed") || lyrics::valid_language(&request.language);
    if (!request.model.is_empty() && !valid_model(&request.model)) || !valid_language {
        return Err(AppError::invalid("请选择本地翻译模型和有效语言"));
    }
    let _session = player
        .session
        .try_lock()
        .map_err(|_| AppError::busy("正在处理另一个字幕任务"))?;
    let _reading = player
        .engine
        .access
        .try_read()
        .map_err(|_| AppError::busy("请等待模型安装完成"))?;
    let speech = !request.retry && request.external_speech.is_some();
    let translation = request.external_translation.is_some();
    let services = crate::ai_service::Session::new(&player.paths, audio_only,
        request.external_speech.as_deref().filter(|_| !request.retry), request.external_translation.as_deref())?;
    let local = !translation && request.model == crate::setup::MODEL;
    let translation_ready = !local || player.engine.gemma_ready();
    let whisper_ready = !speech && match request.recognizer.as_deref() {
        Some("manual") => false,
        None | Some("auto") => player.engine.whisper_ready(),
        Some("whisper") if player.engine.whisper_ready() || request.retry => true,
        _ => return Err(AppError::invalid("所选语音模型不可用，请在模型管理中心重新选择")),
    };
    if whisper_ready && !request.retry {
        player.engine.ensure_whisper_config()?;
    }
    let portable = player.engine.program.is_file();
    let runtime = if portable {
        WorkerRuntime {
            python: player.engine.program.clone(),
            script: PathBuf::new(),
            ffmpeg: PathBuf::new(),
            ffprobe: PathBuf::new(),
            ocr_helper: None,
            whisper: if whisper_ready {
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
    if !speech && !request.retry && !runtime.whisper.join("model.bin").is_file() {
        return Err(AppError::unavailable("请先安装本地语音识别模型"));
    }
    let track = (!audio_only).then_some(request.audio_track.unwrap_or(0));
    let library = player.transcript_cache(&request.path, track)?;
    let cache = if request.captions {
        if audio_only || !request.retry || request.video_id.is_none() {
            return Err(AppError::invalid("请从视频库选择已有字幕"));
        }
        library.caption(request.embedded)
    } else { library };
    let directory = tempfile::tempdir()?;
    let mlx = if !speech && matches!(request.recognizer.as_deref(), None | Some("auto")) {
        inference::mlx_directory(&player.paths.models())
    } else { None };
    inference::write_plan(directory.path(), request.cpu_only, mlx)?;
    let checkpoint = directory.path().join("subtitle-progress.json");
    let mut specialist = audio_only && !speech;
    if request.retry {
        let mut saved = cache.load()?.ok_or_else(|| AppError::invalid("媒体、音轨或语音模型已变更，请重新提取"))?;
        request.language = saved["requestedLanguage"].as_str().filter(|code| matches!(*code, "auto" | "mixed") || lyrics::valid_language(code))
            .unwrap_or("auto").to_string();
        specialist = audio_only && !saved["sourceKey"]["lyricsModel"].is_null();
        request.separate_vocals = saved["lyrics"]["separated"].as_bool().unwrap_or(false);
        // A validated, remuxed library entry keeps the original per-track
        // transcript. Refresh only file metadata, never its track or language.
        if request.video_id.is_some() && saved["sourceKey"].is_object() {
            let meta = request.path.metadata()?;
            let mtime = meta.modified()?.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            saved["sourceKey"]["file"] = json!(request.path.file_name().unwrap().to_string_lossy());
            saved["sourceKey"]["size"] = json!(meta.len());
            saved["sourceKey"]["mtime"] = json!(mtime.as_nanos() as u64);
        }
        write_atomic(&checkpoint, &serde_json::to_vec(&saved)?)?;
    }
    let job = Job {
        input: request.path.to_string_lossy().into_owned(),
        model: if translation { "external".into() } else if translation_ready {
            request.model
        } else {
            String::new()
        },
        language: request.language,
        ..Default::default()
    };
    let plan = RunPlan {
        kind: if request.retry { "retry" } else { "subtitles" }.into(),
        retry_segment: request.segment_id,
        ..Default::default()
    };
    let mut args = worker::worker_args(&job, &plan, directory.path(), &runtime);
    if portable {
        args[0] = "--portable".into();
    }
    if request.captions {
        args.push("--translate-captions".into());
    }
    if let Some(index) = request.audio_track.filter(|_| !audio_only) {
        args.extend(["--audio-track".into(), index.to_string()]);
    }
    if local && translation_ready {
        args.extend(["--gguf".into(), player.engine.gguf().display().to_string()]);
    }
    args.push("--transcript-only".into());
    if speech {
        args.extend(["--external-speech".into(), request.external_speech.clone().unwrap()]);
    }
    if translation { args.push("--external-translation".into()); }
    if let Some(id) = request.task_id.as_ref().filter(|_| !request.retry) {
        let journal = task_journal(&player.paths, id)?;
        std::fs::create_dir_all(journal.parent().unwrap())?;
        args.extend(["--speech-journal".into(), journal.display().to_string()]);
    }
    if audio_only {
        args.push("--audio-only".into());
        if request.separate_vocals {
            if !request.retry && !player.engine.vocals_ready() {
                return Err(AppError::unavailable("请先安装人声分离模型，或关闭人声分离"));
            }
            args.extend(["--vocals-model".into(), player.engine.vocals().display().to_string()]);
        }
        if specialist {
            if let Some(model) = LyricsModel::load(&player.paths.models()) {
                model.append_args(&mut args, &job.language);
            }
        }
    }
    inference::schedule(directory.path(), request.serial_models, &player.load)?;
    let cancel = Cancel::default();
    *player.active.lock().unwrap() = Some((request.run_id, request.path.clone(), cancel.clone()));
    let mut extracted = false;
    let mut source_key = None;
    let mut logging = false;
    let mut updates = Vec::new();
    let result = worker::run_connected(&runtime.python, &args, &cancel, services.enabled().then_some(&services), |mut event| {
        if event.stage == "extracted" {
            if let Ok(Some(mut data)) = read_json_file(&checkpoint, GENERATED_LIMIT) {
                if request.captions { data["imported"] = json!(true); }
                source_key = data.get("sourceKey").cloned();
                logging = cache.snapshot(&data, &job.language).is_ok();
                event.transcript = Some(public_transcript(data));
                extracted = true;
            }
        }
        if let Some(update) = &event.translation {
            if logging && cache.append(update).is_err() {
                logging = false;
            }
            updates.push(update.clone());
        }
        let _ = on_progress.send(event);
    })
    .await;
    player.active.lock().unwrap().take();
    player.load.lock().unwrap().detach();
    player.engine.record_usage(directory.path());
    let mut transcript = match result {
        Ok(Outcome::Finished) => read_json_file(
            &directory.path().join("transcript.json"),
            GENERATED_LIMIT,
        )?
        .ok_or_else(|| AppError::internal("没有生成可读取的字幕"))?,
        Ok(Outcome::Cancelled) if extracted => recover_transcript(
            &checkpoint,
            updates,
            "已停止翻译，保留原文和已完成的译文。".into(),
        )?,
        Ok(Outcome::Cancelled) => return Err(AppError::busy("已取消生成")),
        Err(error) if extracted => recover_transcript(&checkpoint, updates, error.message)?,
        Err(error) => return Err(error),
    };
    // Restore the small retry key without parsing a second full word timeline.
    // Chinese transcripts finish immediately with no translation checkpoint.
    if let Some(key) = source_key {
        transcript["sourceKey"] = key;
    }
    if request.captions { transcript["imported"] = json!(true); }
    let notice = transcript.as_object_mut().and_then(|data| data.remove("notice"));
    if cache.snapshot(&transcript, &job.language).is_err() {
        transcript["notice"] = "无法保存本地缓存，请在关闭前导出 SRT。".into();
    } else if let Some(notice) = notice {
        transcript["notice"] = notice;
    }
    if cache.has_import() { transcript["hasAlternate"] = json!(true); }
    Ok(public_transcript(transcript))
}

#[tauri::command]
pub async fn generate_subtitles(
    app: AppHandle,
    player: State<'_, Player>,
    request: Generation,
    on_progress: Channel<WorkerEvent>,
) -> AppResult<Value> {
    generate_transcript(app, player, request, false, on_progress).await
}

#[tauri::command]
pub async fn generate_lyrics(
    app: AppHandle,
    player: State<'_, Player>,
    request: Generation,
    on_progress: Channel<WorkerEvent>,
) -> AppResult<Value> {
    generate_transcript(app, player, request, true, on_progress).await
}

fn task_journal(paths: &AppPaths, id: &str) -> AppResult<PathBuf> {
    if !crate::paths::valid_job_id(id) { return Err(AppError::invalid("任务编号无效")); }
    Ok(paths.data.join("task-progress").join(format!("{id}.jsonl")))
}

#[tauri::command]
pub fn discard_task(player: State<'_, Player>, task_id: String) -> AppResult<()> {
    let file = task_journal(&player.paths, &task_id)?;
    for path in [&file, &file.with_extension("tmp")] {
        if path.try_exists()? { std::fs::remove_file(path)?; }
    }
    Ok(())
}

#[tauri::command]
pub async fn notify_task(app: AppHandle, message: String) {
    let Some(window) = app.get_webview_window("main") else { return };
    if window.is_focused().unwrap_or(true) { return; }
    let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
    #[cfg(windows)]
    {
        let _ = tauri_winrt_notification::Toast::new(&app.config().identifier)
            .title("DaoWave").text1(&message).show();
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSBundle, NSString, NSError};
        use objc2_user_notifications::{UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter};
        // UserNotifications requires a real application bundle. In development
        // the in-app toast and Dock attention still work.
        if NSBundle::mainBundle().bundleIdentifier().is_none() { return; }
        let handler = block2::RcBlock::new(move |allowed: objc2::runtime::Bool, _: *mut NSError| {
            if !allowed.as_bool() { return; }
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str("DaoWave"));
            content.setBody(&NSString::from_str(&message));
            let id = NSString::from_str(&uuid::Uuid::new_v4().to_string());
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
            UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, None);
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &handler);
    }
}

#[tauri::command]
pub fn cancel_generation(player: State<'_, Player>, run_id: String) -> bool {
    if let Some((id, _, cancel)) = player.active.lock().unwrap().as_ref() {
        if *id == run_id {
            cancel.cancel();
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_word_timeline_can_exceed_the_manual_import_limit() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("lecture.mp4");
        std::fs::write(&source, b"media").unwrap();
        let path = root.path().join("subtitle-progress.json");
        let text = "word ".repeat(50);
        let mut data = json!({"sourceKey": {"track": 0}, "segments": []});
        let rows = data["segments"].as_array_mut().unwrap();
        for id in 0..30000 {
            let start = f64::from(id) / 2.0;
            rows.push(json!({"id": id, "text": text, "en": text, "zh": "",
                "start": start, "end": start + 0.5, "translationStatus": "pending",
                "words": [{"text": "word", "start": start, "end": start + 0.1}]}));
        }
        write_atomic(&path, &serde_json::to_vec(&data).unwrap()).unwrap();
        drop(data);
        assert!(read_json_file(&path, SUBTITLE_LIMIT).is_err());
        let recovered = recover_transcript(&path, vec![], "已停止翻译".into()).unwrap();
        assert_eq!(recovered["segments"][29999]["id"], 29999);
        drop(recovered);
        let cache = Cache::new(root.path(), &source, Some(0), &[]).unwrap();
        let saved = read_json_file(&path, GENERATED_LIMIT).unwrap().unwrap();
        cache.snapshot(&saved, "auto").unwrap();
        drop(saved);
        let reopened = cache.load().unwrap().unwrap();
        assert_eq!(reopened["segments"][29999]["words"][0]["start"], 14999.5);
        assert_eq!(reopened["sourceKey"]["track"], 0);
    }

    #[test]
    fn cancelled_translation_retains_original_words_and_completed_sentences_for_retry() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("subtitle-progress.json");
        let checkpoint = json!({"sourceKey":{"track":1}, "translationModel":"test", "language":"ja",
            "segments":[{"id":0,"text":"こんにちは","words":[{"start":0.1}],"zh":"","translationStatus":"pending"},
                        {"id":1,"text":"また","zh":"","translationStatus":"pending"}]});
        write_atomic(&path, &serde_json::to_vec(&checkpoint).unwrap()).unwrap();
        let event: WorkerEvent = serde_json::from_value(json!({"stage":"translating",
            "translation":{"id":0,"zh":"你好","translationStatus":"translated","translationError":""}})).unwrap();
        let result =
            recover_transcript(&path, vec![event.translation.unwrap()], "已停止翻译".into())
                .unwrap();
        assert_eq!(result["segments"][0]["words"][0]["start"], 0.1);
        assert_eq!(result["segments"][0]["text"], "こんにちは");
        assert_eq!(result["segments"][0]["zh"], "你好");
        assert_eq!(result["segments"][1], checkpoint["segments"][1]);
        assert!(result.get("sourceKey").is_none());
        let saved = read_json_file(&path, SUBTITLE_LIMIT).unwrap().unwrap();
        assert_eq!(saved["segments"], result["segments"]);
        assert_eq!(saved["sourceKey"], checkpoint["sourceKey"]);
        assert!(saved.get("notice").is_none());
    }
}
