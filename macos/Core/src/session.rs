use crate::{
    deck::Deck,
    mpv::{Action, Decoder},
    paths::AppPaths,
    video_library::Roots,
    *,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use zeroize::Zeroizing;

#[derive(Default)]
pub struct Session {
    paths: Option<AppPaths>,
    active: Option<Playing>,
    unlocked: Option<Access>,
    pressure: pressure::Pressure,
    task: queue::Queue,
    restore: Option<data::Restore>,
    recording: std::sync::Weak<recording::Import>,
    renderer: Option<tokio::runtime::Runtime>,
}
struct Access {
    root: PathBuf,
    key: vault::Key,
    stamp: [u8; 32],
    epoch: u64,
}
impl Access {
    fn validate(&self) -> AppResult<()> {
        if self.epoch != EPOCH.load(Ordering::SeqCst) {
            Err(vault::locked())
        } else {
            Ok(())
        }
    }
}
enum Player {
    Video(Decoder),
    Music(Deck),
}
impl Player {
    fn outputs(&self) -> AppResult<Vec<(String, String)>> {
        match self {
            Self::Video(v) => v.outputs(),
            Self::Music(a) => a.outputs(),
        }
    }
    fn route(&self, id: &str) -> AppResult<()> {
        if !id.is_empty() && !self.outputs()?.iter().any(|(name, _)| name == id) {
            return Err(AppError::invalid("音频设备已断开，请重新选择"));
        }
        match self {
            Self::Video(v) => v.route(id),
            Self::Music(a) => a.route(id),
        }
    }
}
struct Playing {
    private: Option<vault::reader::Playback>,
    player: Player,
    source: Option<ai::Source>,
    saved: Instant,
    token: String,
    track: usize,
}
fn string<'a>(req: &'a Value, key: &str) -> AppResult<&'a str> {
    req[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::invalid("缺少参数"))
}
fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.)
}
fn equalizer(audio: &Deck, value: &Value) -> AppResult<()> {
    let eq: deck::Tone = serde_json::from_value(value.clone())?;
    eq.validate()?;
    audio.equalizer(eq.bands, eq.gain)
}

fn private_captions(docs: &Value, track: usize) -> Value {
    docs.get(format!("edited-{track}.json"))
        .or_else(|| captions::private_doc(docs, track))
        .or_else(|| docs.get(format!("subtitles-{track}.jsonl")))
        .or_else(|| docs.get(format!("captions-{track}.jsonl")))
        .or_else(|| docs.get("external").filter(|v| v["segments"].is_array()))
        .or_else(|| {
            docs.get("embedded.json")
                .filter(|v| v["segments"].is_array())
        })
        .cloned()
        .unwrap_or_default()
}

impl Playing {
    fn select_track(
        &mut self,
        paths: &AppPaths,
        access: Option<&Access>,
        index: usize,
    ) -> AppResult<Value> {
        let Player::Video(video) = &self.player else {
            return Err(mpv::failed());
        };
        let captions = if let Some(reader) = &self.private {
            let access = access.ok_or_else(vault::locked)?;
            access.validate()?;
            let docs = reader.movie()?.captions(&access.key)?;
            access.validate()?;
            video.control(Action::Track(index))?;
            private_captions(&docs, index)
        } else {
            let source = self.source.as_mut().ok_or_else(mpv::failed)?;
            let id = source
                .folder
                .as_ref()
                .and_then(|p| p.file_name()?.to_str())
                .ok_or_else(mpv::failed)?;
            let mut item = Roots::load(paths)?.open(id)?;
            if item.path != source.path {
                return Err(AppError::invalid("原片已变化，请重新打开"));
            }
            video.control(Action::Track(index))?;
            if let Err(e) = item.select_track(index) {
                let _ = video.control(Action::Track(self.track));
                return Err(e);
            }
            source.track = Some(index);
            source.captions(paths)
        };
        self.track = index;
        // Editors opened on the previous audio stream must not write here.
        self.token = uuid::Uuid::new_v4().to_string();
        Ok(json!({"track":index,"token":self.token,"captions":captions}))
    }

    fn control(&self, action: Action) -> AppResult<Value> {
        match &self.player {
            Player::Video(v) => v.control(action),
            Player::Music(a) => a.control(action),
        }
    }
    fn save(&mut self, status: &Value, access: Option<&Access>) -> AppResult<()> {
        if status["seeking"] == true {
            return Ok(());
        }
        let t = if status["ended"] == true {
            0.
        } else {
            number(&status["time"])
        };
        if let (Some(reader), Some(a)) = (&self.private, access) {
            reader.movie()?.prepare_progress(&a.key, a.stamp, t)?()?;
        } else if let Some(ai::Source {
            folder: Some(folder),
            path,
            ..
        }) = &self.source
        {
            video_library::position(folder.parent().ok_or_else(mpv::failed)?, path, t)?;
        }
        self.saved = Instant::now();
        Ok(())
    }
}
impl Session {
    pub fn reserve_recording(&mut self, req: &Value) -> AppResult<Arc<recording::Import>> {
        let paths = self.public_paths()?;
        if self.recording.upgrade().is_some() {
            return Err(AppError::busy("正在保存录像"));
        }
        let job = Arc::new(recording::Import {
            paths,
            name: string(req, "name")?.to_owned(),
        });
        self.recording = Arc::downgrade(&job);
        Ok(job)
    }

    pub fn public_paths(&self) -> AppResult<AppPaths> {
        if self.unlocked.is_some()
            || self.restore.is_some()
            || self.active.as_ref().is_some_and(|v| v.private.is_some())
        {
            return Err(vault::locked());
        }
        self.paths.clone().ok_or_else(mpv::failed)
    }
    #[cfg(target_os = "macos")]
    pub unsafe fn surface(
        &mut self,
        buffer: *mut std::ffi::c_void,
        force: bool,
    ) -> AppResult<bool> {
        let active = self.active.as_ref().ok_or_else(mpv::failed)?;
        let Player::Video(decoder) = &active.player else {
            return Err(mpv::failed());
        };
        if active.private.is_some() {
            return Err(vault::locked());
        }
        if self.renderer.is_none() {
            self.renderer = Some(
                tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build()?,
            );
        }
        self.renderer
            .as_ref()
            .ok_or_else(mpv::failed)?
            .block_on(decoder.draw_buffer(buffer, force))
    }
    pub fn pixels(&mut self, width: u32, height: u32, force: bool) -> Option<Vec<u8>> {
        let active = self.active.as_ref()?;
        if active.private.is_some() {
            self.access().ok()?;
        }
        let Player::Video(decoder) = &active.player else {
            return None;
        };
        if self.renderer.is_none() {
            self.renderer = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .ok();
        }
        self.renderer
            .as_ref()?
            .block_on(decoder.frame_rgbx(width, height, force))
            .ok()
    }
    fn stop(&mut self) -> AppResult<()> {
        self.pressure = Default::default();
        self.task.playing(false, false, false);
        if let Some(mut active) = self.active.take() {
            let status = active.control(Action::Status)?;
            active.save(&status, self.unlocked.as_ref())?;
        }
        Ok(())
    }
    fn access(&self) -> AppResult<&Access> {
        let a = self.unlocked.as_ref().ok_or_else(vault::locked)?;
        a.validate()?;
        Ok(a)
    }
    fn open(&mut self, paths: &AppPaths, req: &Value, host: Host) -> AppResult<Value> {
        self.stop()?;
        let mut source = None;
        let mut private = None;
        let mut position = 0.;
        let mut captions = Value::Null;
        let (player, mut info) = match string(req, "kind")? {
            "music" => {
                let path = PathBuf::from(string(req, "path")?);
                let audio = Deck::open(&path)?;
                let mut info = audio.metadata()?;
                info["lyrics"] = json!(management::lyrics(paths, &path));
                if let Some(eq) = req.get("equalizer") {
                    if let Err(e) = equalizer(&audio, eq) {
                        info["warning"] = json!(e.message);
                    }
                }
                source = Some(ai::Source {
                    path,
                    folder: None,
                    track: None,
                });
                (Player::Music(audio), info)
            }
            "vault" => {
                let a = self.access()?;
                let movie = Arc::new(vault::Movie::open(&a.root, string(req, "id")?, &a.key)?);
                position = movie.position(&a.key)?;
                let track = movie.meta.track;
                let docs = movie.captions(&a.key)?;
                captions = private_captions(&docs, track);
                let owner = vault::reader::Playback::new(movie, true);
                #[cfg(target_os = "macos")]
                let (decoder, info) = Decoder::private_display(owner.0.clone(), track, host)
                    .or_else(|_| Decoder::private(owner.0.clone(), track))?;
                #[cfg(not(target_os = "macos"))]
                let (decoder, info) = Decoder::private(owner.0.clone(), track)?;
                a.validate()?;
                private = Some(owner);
                (Player::Video(decoder), info)
            }
            "video" => {
                let item = Roots::load(paths)?.open(string(req, "id")?)?;
                #[cfg(target_os = "macos")]
                let gpu = if req["metal"] == true {
                    Decoder::metal(
                        &item.path,
                        item.track(),
                        req["edr"] == true && req["sampleBuffers"] != true,
                    )
                    .ok()
                } else {
                    None
                };
                #[cfg(target_os = "macos")]
                let (decoder, mut info) = if let Some(gpu) = gpu {
                    drop(host);
                    gpu
                } else if req["sampleBuffers"] == true {
                    drop(host);
                    Decoder::open(&item.path, item.track())?
                } else {
                    Decoder::display(&item.path, item.track(), host)
                        .or_else(|_| Decoder::open(&item.path, item.track()))?
                };
                #[cfg(not(target_os = "macos"))]
                let (decoder, mut info) = {
                    drop(host);
                    Decoder::open(&item.path, item.track())?
                };
                let track = info["track"].as_u64().unwrap_or(0) as usize;
                if item.folder.join("embedded.json").is_file() {
                    info["hasSubtitles"] = json!(true);
                }
                let row = item.info();
                position = number(&row["position"]);
                info["item"] = row;
                source = Some(ai::Source {
                    path: item.path,
                    folder: Some(item.folder),
                    track: Some(track),
                });
                (Player::Video(decoder), info)
            }
            _ => return Err(mpv::failed()),
        };
        if let Some(s) = &source {
            if let Some(device) = req["device"].as_str().filter(|s| !s.is_empty()) {
                // Apply the output while paused so a new item never starts on
                // the wrong speaker before switching to the selected one.
                player.route(device)?;
                info["device"] = json!(device);
            }
            captions = s.captions(paths)
        }
        info["captions"] = captions;
        let token = uuid::Uuid::new_v4().to_string();
        info["token"] = json!(token);
        let active = Playing {
            private,
            player,
            source,
            saved: Instant::now(),
            track: info["track"].as_u64().unwrap_or_default() as usize,
            token,
        };
        let target = req["startAt"]
            .as_f64()
            .filter(|v| req["kind"] == "video" && *v >= 0. && *v < number(&info["duration"]));
        if let Some(at) = target {
            active.control(Action::Seek(at))?;
        } else if position > 0. && position < number(&info["duration"]) - 1. {
            active.control(Action::Seek(position))?;
        }
        if let Some(speed) = req["speed"].as_f64().filter(|n| *n != 1.) {
            active.control(Action::Speed(speed))?;
        }
        active.control(Action::Volume(req["volume"].as_f64().unwrap_or(1.)))?;
        info["status"] = active.control(Action::Pause(false))?;
        self.task
            .playing(true, matches!(active.player, Player::Video(_)), false);
        self.active = Some(active);
        Ok(info)
    }
    fn transfer(
        &mut self,
        paths: &AppPaths,
        id: &str,
        encrypt: bool,
        password: Zeroizing<String>,
    ) -> AppResult<Value> {
        if self.task.busy() {
            return Err(AppError::busy("请先完成或取消队列中的任务"));
        }
        self.stop()?;
        let a = self.access()?;
        let check = |_| a.validate();
        if !encrypt {
            let (key, stamp) = vault::authenticate(&a.root, password, false)?;
            if stamp != a.stamp {
                return Err(vault::locked());
            }
            a.validate()?;
            let restore =
                vault::Movie::open(&a.root, id, &key)?.prepare_restore(paths, &key, check)?;
            restore.preserve_edits()?;
            a.validate()?;
            let result = restore.publish()?;
            return Ok(json!({"removed":result["removed"]}));
        }
        self.task.forget_finished();
        let item = Roots::load(paths)?.open(id)?;
        let source = vault::Source::new(paths, &item.path, Some(id))?;
        let pending = vault::stage(&a.root, source, &a.key, json!({}), check)?;
        {
            let owner = vault::reader::Playback::new(pending.movie.clone(), true);
            let (decoder, _) = Decoder::private(owner.0.clone(), pending.movie.meta.track)?;
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let mut frame = runtime.block_on(decoder.frame(160, 90, true))?;
            frame.zeroize();
        }
        a.validate()?;
        if !pending.commit(&a.root, a.stamp, check)? {
            return Err(AppError::unavailable(
                "加密副本已保存，原文件未能移除，请检查普通库",
            ));
        }
        Ok(Value::Null)
    }
    pub fn handle(&mut self, req: &mut Value, host: Host) -> AppResult<Value> {
        let op = string(req, "op")?.to_owned();
        if op == "init" {
            let data = PathBuf::from(string(req, "data")?);
            std::fs::create_dir_all(&data)?;
            if self.paths.is_some() {
                return Err(AppError::busy("已初始化"));
            }
            let paths = AppPaths::new(data, std::env::current_exe()?.parent().unwrap().to_owned());
            self.task.restore(&paths)?;
            self.paths = Some(paths);
            return Ok(Value::Null);
        }
        let paths = self
            .paths
            .clone()
            .ok_or_else(|| AppError::invalid("播放器尚未启动"))?;
        // The recording worker owns the sole strong reference until the
        // library transaction finishes, including on errors or early returns.
        if matches!(
            op.as_str(),
            "recordings" | "selectRoot" | "prepareRestore" | "cleanData"
        ) && self.recording.upgrade().is_some()
        {
            return Err(AppError::busy("请等待录像入库完成"));
        }
        if self.restore.is_some()
            && !matches!(op.as_str(), "finishRestore" | "quit" | "lock" | "task")
        {
            return Err(AppError::busy("请先确认或取消恢复"));
        }
        match op.as_str() {
            "inspectData" | "cleanData" | "exportData" | "prepareRestore" | "finishRestore" => {
                if self.active.is_some() || self.unlocked.is_some() || self.task.busy() {
                    return Err(AppError::busy(
                        "请先停止播放、锁定隐私库并完成或取消后台任务",
                    ));
                }
                match op.as_str() {
                    "inspectData" => management::inspect(&paths),
                    "cleanData" => management::clean(&paths),
                    "exportData" => management::export(
                        &paths,
                        Path::new(string(req, "path")?),
                        req["preferences"].clone(),
                    ),
                    "prepareRestore" => {
                        let plan = management::prepare(
                            &paths,
                            Path::new(string(req, "path")?),
                            req["replace"] == true,
                        )?;
                        let preview = plan.preview();
                        self.restore = Some(plan);
                        Ok(preview)
                    }
                    _ => {
                        let plan = self
                            .restore
                            .take()
                            .ok_or_else(|| AppError::invalid("请重新选择备份"))?;
                        if req["token"] != plan.token {
                            return Err(AppError::invalid("恢复请求已失效"));
                        }
                        if req["confirm"] == true {
                            plan.publish(&paths)
                        } else {
                            Ok(Value::Null)
                        }
                    }
                }
            }
            "recordings" => recording::pending(&self.public_paths()?),
            "playlists" => collection::edit(&paths, req),
            "musicLibrary" => Ok(json!({"music":music::music_tracks(&paths)?})),
            "library" | "videoLibrary" => {
                let roots = Roots::load(&paths)?;
                let mut result = json!({"videos": roots.catalog(req["force"]==true)?,
                    "destination":roots.destination(),"roots":roots.directories()});
                if op == "library" {
                    result["music"] = json!(music::music_tracks(&paths)?);
                }
                Ok(result)
            }
            "selectRoot" => {
                if self.task.busy() {
                    return Err(AppError::busy("请先完成或取消队列任务"));
                }
                let base = req["path"].as_str().map(PathBuf::from);
                if let Some(dir) = &base {
                    let canonical = dir.canonicalize()?;
                    if let Ok(vault) = vault::location::current(&paths) {
                        if canonical.starts_with(vault.canonicalize().unwrap_or(vault)) {
                            return Err(AppError::invalid("视频库不能放入隐私库"));
                        }
                    }
                }
                Roots::select(&paths, base)?;
                Ok(Value::Null)
            }
            "changeVideo" => {
                let id = string(req, "id")?;
                let roots = Roots::load(&paths)?;
                if self.task.uses_video(id) {
                    return Err(AppError::busy("请先完成或取消此视频的任务"));
                }
                if self
                    .active
                    .as_ref()
                    .and_then(|p| p.source.as_ref())
                    .and_then(|s| s.folder.as_ref())
                    .and_then(|d| d.file_name()?.to_str())
                    == Some(id)
                {
                    return Err(AppError::busy("请先停止正在播放的这部视频"));
                }
                roots.change(id, string(req, "signature")?, &req["change"])?;
                Ok(Value::Null)
            }
            "bookmark" | "study" | "speech" => {
                let source = self
                    .active
                    .as_ref()
                    .filter(|a| req["token"] == a.token)
                    .and_then(|a| a.source.as_ref())
                    .filter(|s| s.folder.is_some() && s.track.is_some())
                    .ok_or_else(|| AppError::invalid("仅支持正在播放的普通视频"))?;
                if op == "bookmark" {
                    return study::toggle(source, &paths, req);
                }
                if op == "speech" {
                    let doc = source
                        .cache(&paths)?
                        .load()?
                        .filter(|v| v["imported"] != true)
                        .ok_or_else(|| {
                            AppError::invalid("请先在当前音轨完成本地语音识别，再导入字幕校时。")
                        })?;
                    return Ok(doc);
                }
                if self.task.busy() {
                    return Err(AppError::busy("请先完成后台任务，再使用本地学习功能"));
                }
                let status = ai::status(&paths);
                if status["gemma"] != true || status["engine"] != true {
                    return Err(AppError::invalid("请在本地 AI 安装配套引擎和 Gemma 模型"));
                }
                Ok(
                    json!({"program":ai::program(&paths),"model":paths.models().join("learning-v1").join(models::GEMMA)}),
                )
            }
            "saveCues" | "resetCues" => {
                let active = self
                    .active
                    .as_ref()
                    .filter(|a| req["token"] == a.token)
                    .ok_or_else(|| AppError::invalid("播放内容已切换，请重新打开编辑器"))?;
                let s = active.source.as_ref().ok_or_else(vault::locked)?;
                if self.task.uses_source(s) {
                    return Err(AppError::busy("请先完成或取消该媒体的识别任务"));
                }
                if op == "saveCues" {
                    editing::save(s, &paths, &req["segments"])?
                } else {
                    editing::reset(s, &paths)?
                }
                Ok(s.captions(&paths))
            }
            "songFile" => {
                let old = string(req, "path")?;
                let source = ai::Source {
                    path: old.into(),
                    folder: None,
                    track: None,
                };
                if self.task.uses_source(&source) {
                    return Err(AppError::busy("请先完成或取消这首歌曲的识别任务"));
                }
                if let Some(Playing {
                    player: Player::Music(deck),
                    ..
                }) = &self.active
                {
                    if deck.uses(&source.path)? {
                        return Err(AppError::busy("歌曲正在播放或预载，请先停止播放"));
                    }
                }
                collection::manage(&paths, old, req)
            }
            "linkBatch" => {
                let files: Vec<PathBuf> = serde_json::from_value(req["files"].take())?;
                Ok(json!({"tracks": music::link_batch(&paths, &files)?}))
            }
            "link" => Ok(serde_json::to_value(music::import(
                &paths,
                Path::new(string(req, "path")?),
                music::ImportMode::Link,
            )?)?),
            "open" => self.open(&paths, req, host),
            "lock" | "quit" => {
                self.restore = None;
                if op == "quit" {
                    self.task.shutdown()
                }
                let result = self.stop();
                self.unlocked = None;
                result.map(|_| Value::Null)
            }
            "stop" => self.stop().map(|_| Value::Null),
            "storage" => vault::location::status(&paths),
            "moveVault" | "reconnectVault" => {
                if self.active.is_some() || self.unlocked.is_some() || self.task.busy() {
                    return Err(AppError::busy(
                        "请先停止播放、锁定隐私库并完成或取消后台任务",
                    ));
                }
                let Value::String(secret) = req["password"].take() else {
                    return Err(vault::locked());
                };
                let password = Zeroizing::new(secret);
                let picked = req["path"].as_str().map(PathBuf::from);
                let removed = if op == "reconnectVault" {
                    vault::location::reconnect(
                        &paths,
                        picked.ok_or_else(vault::locked)?,
                        password,
                    )?;
                    true
                } else {
                    if picked.is_none() && req["reset"] != true {
                        return Err(AppError::invalid("请选择新位置"));
                    }
                    vault::location::relocate(&paths, picked, password, false, |_| Ok(()))?
                };
                Ok(json!({"removed":removed}))
            }
            "vaultInfo" => {
                let root = vault::location::current(&paths)?;
                let exists = vault::initialized(&root)?;
                let binding = if exists {
                    Some(vault::credential_id(&root)?)
                } else {
                    None
                };
                Ok(json!({"exists":exists, "binding":binding}))
            }
            "unlock" => {
                let epoch = req["epoch"].as_u64().ok_or_else(vault::locked)?;
                if epoch != EPOCH.load(Ordering::SeqCst) {
                    return Err(vault::locked());
                }
                let Value::String(password) = req["password"].take() else {
                    return Err(vault::locked());
                };
                let password = Zeroizing::new(password);
                let root = vault::location::current(&paths)?;
                if req.get("binding").is_some() && req["setup"] == true {
                    return Err(vault::locked());
                }
                let (key, stamp) = vault::authenticate(&root, password, req["setup"] == true)?;
                // Compare the very header that was authenticated, even if
                // a removable drive was swapped during the OS prompt.
                if let Some(binding) = req.get("binding") {
                    if binding != &vault::credential_stamp(stamp) {
                        return Err(vault::locked());
                    }
                }
                let a = Access {
                    root,
                    key,
                    stamp,
                    epoch,
                };
                a.validate()?;
                let rows = vault::list(&a.root, &a.key)?;
                a.validate()?;
                self.unlocked = Some(a);
                Ok(rows)
            }
            "vault" => {
                let a = self.access()?;
                vault::list(&a.root, &a.key)
            }
            "encrypt" | "restore" => {
                let password = match req["password"].take() {
                    Value::String(p) => p,
                    _ => String::new(),
                };
                self.transfer(
                    &paths,
                    string(req, "id")?,
                    op == "encrypt",
                    Zeroizing::new(password),
                )
            }
            "engine" => {
                if self.task.busy() {
                    return Err(AppError::busy("引擎正在使用"));
                }
                ai::install_engine(&paths, Path::new(string(req, "path")?))?;
                Ok(Value::Null)
            }
            "removeModel" | "bindMlx" => {
                if self.task.busy() {
                    return Err(AppError::busy("请完成或取消队列任务后再更改模型"));
                }
                if op == "removeModel" {
                    models::remove(&paths, string(req, "model")?)?;
                } else {
                    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
                        return Err(AppError::invalid("MLX 需要 Apple Silicon"));
                    }
                    let value = if req["unbind"] == true {
                        None
                    } else {
                        Some(PathBuf::from(string(req, "path")?))
                    };
                    inference::save_mlx(&paths.models(), value)?;
                }
                Ok(self.task.status(&paths))
            }
            "task" => Ok(self.task.status(&paths)),
            "queue" => self.task.command(&paths, req),
            "scan" | "choose" | "retry" | "generate" => {
                let active = self
                    .active
                    .as_ref()
                    .filter(|p| req["token"] == p.token)
                    .ok_or_else(|| AppError::invalid("播放内容已切换"))?;
                let source = active.source.as_ref().ok_or_else(vault::locked)?;
                if op == "scan"
                    && (captions::selection(source).is_some()
                        || self.task.uses_source(source)
                        || !ai::program(&paths).is_file()
                            && !source
                                .folder
                                .as_ref()
                                .is_some_and(|p| p.join("embedded.json").is_file()))
                {
                    return Ok(json!({"count":0}));
                }
                if op == "choose" && editing::read(source, &paths)?.is_some() {
                    return Err(AppError::busy("请先还原校对稿，再选择字幕轨道"));
                }
                self.task.submit(&paths, req, Some(source))
            }
            "install" | "imports" => self.task.submit(
                &paths,
                req,
                self.active.as_ref().and_then(|a| a.source.as_ref()),
            ),
            "captions" => {
                let active = self.active.as_ref().ok_or_else(mpv::failed)?;
                if req.get("token").is_some_and(|v| v != &active.token) {
                    return Err(AppError::invalid("播放内容已切换"));
                }
                let s = active.source.as_ref().ok_or_else(vault::locked)?;
                if req.get("cursor").is_some() {
                    Ok(self.task.view(&paths, s, req))
                } else {
                    Ok(s.captions(&paths))
                }
            }
            "audioPlan" | "repeatRange" | "equalizer" | "outputs" | "route" => {
                let active = self
                    .active
                    .as_ref()
                    .filter(|p| req["token"] == p.token)
                    .ok_or_else(mpv::failed)?;
                if op == "repeatRange" {
                    let range: Option<[f64; 2]> = serde_json::from_value(req["range"].take())?;
                    match &active.player {
                        Player::Music(a) => a.repeat_range(range)?,
                        Player::Video(v) => v.repeat_range(range)?,
                    }
                } else if op == "outputs" || op == "route" {
                    if active.private.is_some() {
                        return Err(vault::locked());
                    }
                    if op == "outputs" {
                        return Ok(json!({"devices":active.player.outputs()?.into_iter()
                            .map(|(id,name)|json!({"id":id,"name":name})).collect::<Vec<_>>()}));
                    }
                    active
                        .player
                        .route(req["device"].as_str().ok_or_else(mpv::failed)?)?;
                } else {
                    let Player::Music(audio) = &active.player else {
                        return Err(mpv::failed());
                    };
                    if op == "audioPlan" {
                        audio.plan(&paths, req)?;
                    } else {
                        equalizer(audio, req)?;
                    }
                }
                Ok(Value::Null)
            }
            "control" => {
                let action: Action = serde_json::from_value(req["action"].take())?;
                let active = self.active.as_mut().ok_or_else(mpv::failed)?;
                if req.get("token").is_some_and(|v| v != &active.token) {
                    return Err(AppError::invalid("播放内容已切换"));
                }
                if let Action::Track(index) = action {
                    return active.select_track(&paths, self.unlocked.as_ref(), index);
                }
                if matches!(action, Action::Statistics | Action::Picture { .. }) {
                    return active.control(action);
                }
                let force = matches!(action, Action::Pause(true));
                let mut status = active.control(action)?;
                let playing = status["paused"] == false && status["ended"] != true;
                let video = matches!(active.player, Player::Video(_));
                let stressed = playing
                    && video
                    && self.pressure.sample(
                        Instant::now(),
                        number(&status["dropped"]) as u64,
                        status["seeking"] == true,
                    );
                if !playing {
                    self.pressure = Default::default();
                }
                self.task.playing(playing, video, stressed);
                status["protecting"] = json!(stressed);
                if let Some(info) = status.get_mut("handoff") {
                    let path = PathBuf::from(string(info, "path")?);
                    let source = ai::Source {
                        path,
                        folder: None,
                        track: None,
                    };
                    info["lyrics"] = json!(management::lyrics(&paths, &source.path));
                    info["captions"] = source.captions(&paths);
                    active.source = Some(source);
                    active.token = uuid::Uuid::new_v4().to_string();
                    info["token"] = json!(active.token);
                }
                if force || active.saved.elapsed().as_secs() >= 5 {
                    active.save(&status, self.unlocked.as_ref())?
                }
                Ok(status)
            }
            _ => Err(AppError::invalid("不支持的操作")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn call(session: &mut Session, mut req: Value) -> AppResult<Value> {
        session.handle(
            &mut req,
            Host {
                id: 0,
                release: None,
            },
        )
    }

    #[test]
    fn saving_recording_keeps_playback_available_and_protects_the_destination() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        call(&mut s, json!({"op":"init","data":dir.path()})).unwrap();
        let req = json!({"name":"录像 2026-10-20 09.01.00 ABCD1234.mov"});
        let import = s.reserve_recording(&req).unwrap();
        assert!(s.reserve_recording(&req).is_err());
        for op in ["recordings", "selectRoot", "prepareRestore", "cleanData"] {
            assert!(call(&mut s, json!({"op":op}))
                .unwrap_err()
                .message
                .contains("录像"));
        }
        call(&mut s, json!({"op":"videoLibrary"})).unwrap();
        call(&mut s, json!({"op":"stop"})).unwrap();
        assert!(import.save().is_err());
        drop(import);
        assert!(s.reserve_recording(&req).is_ok());
        call(&mut s, json!({"op":"recordings"})).unwrap();
    }

    #[test]
    fn locked_sessions_cannot_reopen_or_generate() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        call(&mut s, json!({"op":"init","data":dir.path()})).unwrap();
        let epoch = EPOCH.load(Ordering::SeqCst);
        let request =
            json!({"op":"unlock","epoch":epoch,"setup":true,"password":"test-passphrase"});
        call(&mut s, request.clone()).unwrap();
        assert!(call(&mut s, json!({"op":"vault"})).is_ok());
        assert!(call(&mut s, json!({"op":"recordings"})).is_err());
        assert!(s
            .reserve_recording(&json!({"name":"录像 2026-10-20 09.01.00 ABCD1234.mov"}))
            .is_err());
        assert!(!dir.path().join("recordings").exists());
        for op in ["cleanData", "inspectData", "exportData", "prepareRestore"] {
            assert!(call(&mut s, json!({"op":op})).is_err());
        }
        assert!(call(&mut s, json!({"op":"restore","id":"invalid"})).is_err());
        dao_revoke();
        assert!(call(&mut s, json!({"op":"vault"})).is_err());
        call(&mut s, json!({"op":"lock"})).unwrap();
        assert!(call(&mut s, request).is_err());
        assert!(call(&mut s, json!({"op":"generate"})).is_err());
        assert!(s.unlocked.is_none());
    }

    #[test]
    fn ffi_releases_host_on_malformed_request() {
        static RELEASED: AtomicU64 = AtomicU64::new(0);
        extern "C" fn release(id: usize) {
            RELEASED.store(id as u64, Ordering::SeqCst);
        }
        unsafe {
            let ptr = dao_call(c"{".as_ptr(), 49, Some(release));
            let reply: Value = serde_json::from_slice(CStr::from_ptr(ptr).to_bytes()).unwrap();
            dao_free(ptr);
            assert!(reply["error"].is_string());
        }
        assert_eq!(RELEASED.load(Ordering::SeqCst), 49);
    }

    #[test]
    fn library_and_linked_music_share_existing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        let audio = dir.path().join("音乐.mp3");
        std::fs::write(&audio, b"sample").unwrap();
        call(&mut s, json!({"op":"init","data":dir.path().join("app")})).unwrap();
        call(&mut s, json!({"op":"link","path":audio})).unwrap();
        let library = call(&mut s, json!({"op":"library"})).unwrap();
        assert_eq!(
            library["music"][0]["path"],
            json!(audio.canonicalize().unwrap())
        );
        assert!(audio.exists());
    }

    #[test]
    fn song_file_operations_keep_playlists_repairs_and_deletion_in_sync() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        let song = dir.path().join("习作.flac");
        fs::write(&song, b"music").unwrap();
        fs::write(song.with_extension("lrc"), "words").unwrap();
        call(&mut s, json!({"op":"init","data":dir.path().join("app")})).unwrap();
        let song = call(&mut s, json!({"op":"link","path":song})).unwrap()["path"].clone();
        call(
            &mut s,
            json!({"op":"playlists","action":"create","value":"mix"}),
        )
        .unwrap();
        call(
            &mut s,
            json!({"op":"playlists","action":"add","name":"mix","value":song}),
        )
        .unwrap();
        let list = json!({"op":"playlists","action":"list"});
        assert!(call(
            &mut s,
            json!({"op":"songFile","path":song,"action":"files"})
        )
        .is_err());
        let copied = call(&mut s, json!({"op":"songFile","path":song,"action":"copy"})).unwrap();
        let old = PathBuf::from(copied["track"]["path"].as_str().unwrap());
        assert!(old.exists() && old.with_extension("lrc").exists());
        assert!(Path::new(song.as_str().unwrap()).exists());
        assert_eq!(
            call(&mut s, list.clone()).unwrap()["lists"][0]["paths"],
            json!([old])
        );
        let new = old.with_file_name("renamed.flac");
        fs::rename(&old, &new).unwrap();
        let tracks = call(&mut s, json!({"op":"musicLibrary"})).unwrap();
        assert_eq!(tracks["music"][0]["path"], json!(old));
        assert!(call(
            &mut s,
            json!({"op":"songFile","path":old,"action":"locate","file":old.with_extension("lrc")})
        )
        .is_err());
        let repaired = call(
            &mut s,
            json!({"op":"songFile","path":old,"action":"locate","file":new}),
        )
        .unwrap();
        assert_eq!(repaired["track"]["linked"], false);
        assert_eq!(
            call(&mut s, list.clone()).unwrap()["lists"][0]["paths"],
            json!([new])
        );
        let files = call(&mut s, json!({"op":"songFile","path":new,"action":"files"})).unwrap()
            ["files"]
            .clone();
        fs::write(new.with_extension("lrc"), "changed").unwrap();
        assert!(call(
            &mut s,
            json!({"op":"songFile","path":new,"action":"delete","files":files})
        )
        .is_err());
        assert!(new.exists());
        assert_eq!(
            call(&mut s, list.clone()).unwrap()["lists"][0]["paths"],
            json!([new])
        );
        let files = call(&mut s, json!({"op":"songFile","path":new,"action":"files"})).unwrap()
            ["files"]
            .clone();
        call(
            &mut s,
            json!({"op":"songFile","path":new,"action":"delete","files":files}),
        )
        .unwrap();
        assert!(!new.exists() && !new.with_extension("lrc").exists());
        assert_eq!(call(&mut s, list).unwrap()["lists"][0]["paths"], json!([]));
        assert!(Path::new(song.as_str().unwrap()).exists());
    }

    #[test]
    fn move_rolls_back_on_bad_playlist_then_preserves_edits() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        let song = dir.path().join("a.wav");
        fs::write(&song, b"audio").unwrap();
        call(&mut s, json!({"op":"init","data":dir.path().join("data")})).unwrap();
        let original = call(&mut s, json!({"op":"link","path":song})).unwrap()["path"].clone();
        let paths = s.paths.clone().unwrap();
        let mut src = ai::Source {
            path: song.clone(),
            folder: None,
            track: None,
        };
        editing::save(
            &src,
            &paths,
            &json!([{"start":0,"end":1,"text":"改","zh":""}]),
        )
        .unwrap();
        src.cache(&paths)
            .unwrap()
            .snapshot(&json!({"segments":[{"text":"original","zh":"原稿"}]}), "en")
            .unwrap();
        let lists = paths.music().join("playlists.json");
        fs::write(&lists, b"broken").unwrap();
        let request = json!({"op":"songFile","path":original,"action":"move"});
        assert!(call(&mut s, request.clone()).is_err());
        assert!(song.exists());
        fs::write(&lists, b"[]").unwrap();
        let entry = call(&mut s, request).unwrap();
        let path = PathBuf::from(entry["track"]["path"].as_str().unwrap());
        assert!(path.exists() && !song.exists());
        src.path = path.clone();
        let cache = src.cache(&paths).unwrap().load().unwrap().unwrap();
        assert_eq!(cache["requestedLanguage"], "en");
        assert_eq!(cache["segments"][0]["zh"], "原稿");
        assert_eq!(
            editing::read(&src, &paths).unwrap().unwrap()["segments"][0]["text"],
            "改"
        );
        call(
            &mut s,
            json!({"op":"songFile","path":path,"action":"forget"}),
        )
        .unwrap();
        assert!(path.exists());
        assert!(music::music_tracks(&paths).unwrap().is_empty());
    }

    #[test]
    fn finder_music_batch_is_atomic_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        let a = dir.path().join("one.mp3");
        let b = dir.path().join("two.FLAC");
        let video = dir.path().join("other.mp4");
        for file in [&a, &b, &video] {
            std::fs::write(file, b"sample").unwrap();
        }
        call(&mut s, json!({"op":"init","data":dir.path().join("app")})).unwrap();
        for files in [
            json!([]),
            json!([a, video]),
            json!([a, "relative.mp3"]),
            json!([a, dir.path().join("missing.mp3")]),
        ] {
            assert!(call(&mut s, json!({"op":"linkBatch","files":files})).is_err());
            assert_eq!(
                call(&mut s, json!({"op":"library"})).unwrap()["music"],
                json!([])
            );
        }
        for _ in 0..2 {
            let linked = call(&mut s, json!({"op":"linkBatch","files":[b,a,b]})).unwrap();
            assert_eq!(linked["tracks"][0]["name"], "two.FLAC");
            assert_eq!(linked["tracks"][1]["name"], "one.mp3");
            assert_eq!(linked["tracks"].as_array().unwrap().len(), 2);
            assert_eq!(
                call(&mut s, json!({"op":"library"})).unwrap()["music"],
                linked["tracks"]
            );
        }
        assert!(a.exists() && b.exists() && video.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn audio_effects_are_validated_and_tied_to_current_playback() {
        let Some(sample) = std::env::var_os("DAOWAVE_TAG_SAMPLE") else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        call(&mut s, json!({"op":"init","data":temp.path()})).unwrap();
        let a = call(
            &mut s,
            json!({"op":"open","kind":"music","path":PathBuf::from(sample),"volume":0.0}),
        )
        .unwrap();
        let token = &a["token"];
        call(
            &mut s,
            json!({"op":"control","action":{"type":"pause","value":true}}),
        )
        .unwrap();
        let mut eq =
            json!({"op":"equalizer","token":token,"bands":[3,2,1,0,0,0,0,0,0,0],"gain":-2});
        call(&mut s, eq.clone()).unwrap();
        eq["bands"][0] = json!(13);
        assert!(call(&mut s, eq).is_err());
        assert!(call(
            &mut s,
            json!({"op":"route","token":token,"device":"invalid-device"})
        )
        .is_err());
        call(
            &mut s,
            json!({"op":"control","action":{"type":"speed","value":1.5}}),
        )
        .unwrap();
        let stats = call(
            &mut s,
            json!({"op":"control","action":{"type":"statistics"}}),
        )
        .unwrap();
        assert_eq!(stats["speed"], 1.5);
        assert!(number(&stats["sampleRate"]) > 0.);
        assert!(call(
            &mut s,
            json!({"op":"repeatRange","range":[1,0],"token":token})
        )
        .is_err());
        assert!(call(
            &mut s,
            json!({"op":"repeatRange","range":[0,1],"token":"old"})
        )
        .is_err());
        call(
            &mut s,
            json!({"op":"repeatRange","range":[0,1],"token":token}),
        )
        .unwrap();
        call(
            &mut s,
            json!({"op":"repeatRange","range":null,"token":token}),
        )
        .unwrap();
        call(&mut s, json!({"op":"stop"})).unwrap();
    }

    #[test]
    fn locked_vault_can_be_moved_and_reconnected_from_settings() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().join("data"), temp.path().into());
        let mut s = Session::default();
        call(&mut s, json!({"op":"init","data":paths.data})).unwrap();
        let password = "test-passphrase";
        vault::authenticate(
            &vault::location::current(&paths).unwrap(),
            Zeroizing::new(password.into()),
            true,
        )
        .unwrap();
        let drive = temp.path().join("external");
        std::fs::create_dir_all(&drive).unwrap();
        let request = json!({"op":"moveVault","path":drive,"password":password});
        call(&mut s, request).unwrap();
        let status = call(&mut s, json!({"op":"storage"})).unwrap();
        assert_eq!(status["custom"], true);
        let target = temp.path().join("renamed");
        std::fs::rename(status["path"].as_str().unwrap(), &target).unwrap();
        assert_eq!(
            call(&mut s, json!({"op":"storage"})).unwrap()["online"],
            false
        );
        call(
            &mut s,
            json!({"op":"reconnectVault","path":target,"password":password}),
        )
        .unwrap();
        assert_eq!(
            call(&mut s, json!({"op":"storage"})).unwrap()["online"],
            true
        );
    }

    // Optional fixture directory contains the portable worker, ffmpeg and
    // a two-track English / Chinese MKV. No Whisper or Gemma is installed.
    #[test]
    fn native_caption_queue_reopens_and_switches_tracks() {
        let Some(runtime) = std::env::var_os("DAOWAVE_CAPTION_RUNTIME") else {
            return;
        };
        let runtime = PathBuf::from(runtime);
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        let input = dir.path().join("probe.mkv");
        std::fs::copy(runtime.join("multi.mkv"), &input).unwrap();
        call(&mut s, json!({"op":"init","data":dir.path().join("data")})).unwrap();
        s.paths.as_mut().unwrap().runtime = runtime;
        fn wait(s: &mut Session) -> Value {
            let start = Instant::now();
            loop {
                let status = call(s, json!({"op":"task"})).unwrap();
                if status["running"] == false {
                    assert_eq!(status["finished"][0]["state"], "completed", "{status}");
                    return status["finished"][0].clone();
                }
                assert!(start.elapsed().as_secs() < 20);
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        call(&mut s, json!({"op":"imports","files":[input]})).unwrap();
        let open = json!({"op":"open","kind":"video","id":wait(&mut s)["video"],"volume":0.0});
        let first = call(&mut s, open.clone()).unwrap();
        assert_eq!(first["hasSubtitles"], true);
        call(&mut s, json!({"op":"scan","token":first["token"]})).unwrap();
        wait(&mut s);
        let doc = call(&mut s, json!({"op":"captions"})).unwrap();
        assert_eq!(doc["selected"], 102);
        assert_eq!(doc["segments"][0]["zh"], "测试句");
        assert_eq!(doc["partial"], false);
        call(
            &mut s,
            json!({"op":"choose","choice":100,"token":first["token"]}),
        )
        .unwrap();
        wait(&mut s);
        let next = call(&mut s, open).unwrap();
        assert_eq!(next["captions"]["selected"], 100);
        assert_eq!(next["captions"]["partial"], true);
        assert!(call(&mut s, json!({"op":"retry","token":first["token"]})).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn real_decoder_import_and_progress() {
        let Some(sample) = std::env::var_os("DAOWAVE_MPV_SAMPLE") else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        let file = dir.path().join("视频.mkv");
        std::fs::copy(sample, &file).unwrap();
        call(&mut s, json!({"op":"init","data":dir.path().join("data")})).unwrap();
        call(&mut s, json!({"op":"imports","files":[file]})).unwrap();
        let start = Instant::now();
        let job = loop {
            let status = call(&mut s, json!({"op":"task"})).unwrap();
            if status["running"] == false {
                break status["finished"][0].clone();
            }
            assert!(start.elapsed().as_secs() < 15);
            std::thread::sleep(std::time::Duration::from_millis(25));
        };
        assert_eq!(job["state"], "completed", "{job}");
        let info = call(
            &mut s,
            json!({"op":"open","kind":"video","id":job["video"],"volume":0.0}),
        )
        .unwrap();
        let segments = json!([{"start":0,"end":1,"text":"sample","zh":"示例"}]);
        assert!(call(
            &mut s,
            json!({"op":"saveCues","token":"stale","segments":segments})
        )
        .is_err());
        let saved = call(
            &mut s,
            json!({"op":"saveCues","token":info["token"],"segments":segments}),
        )
        .unwrap();
        assert_eq!(saved["segments"][0]["zh"], "示例");
        let reset = call(&mut s, json!({"op":"resetCues","token":info["token"]})).unwrap();
        assert_ne!(reset["edited"], true);
        assert!(number(&info["width"]) > 0.);
        assert!(!file.exists());
        assert_eq!(s.pixels(160, 90, true).unwrap().len(), 160 * 90 * 4);
        let id = &info["item"]["id"];
        let stats = call(
            &mut s,
            json!({"op":"control","action":{"type":"statistics"}}),
        )
        .unwrap();
        assert!(number(&stats["width"]) > 0.);
        assert!(number(&stats["fps"]) > 0.);
        let first = &info["token"];
        let outputs = call(&mut s, json!({"op":"outputs","token":first})).unwrap();
        assert!(outputs["devices"].is_array());
        assert!(call(
            &mut s,
            json!({"op":"route","device":"missing","token":first})
        )
        .is_err());
        assert!(call(&mut s, json!({"op":"route","device":"","token":"stale"})).is_err());
        call(&mut s, json!({"op":"route","device":"","token":first})).unwrap();
        let original = call(&mut s, json!({"op":"library"})).unwrap()["videos"][0].clone();
        assert_eq!(original["track"], 0);
        call(
            &mut s,
            json!({"op":"repeatRange","range":[0,1],"token":first}),
        )
        .unwrap();
        call(
            &mut s,
            json!({"op":"repeatRange","range":null,"token":first}),
        )
        .unwrap();
        if info["tracks"].as_array().unwrap().len() > 1 {
            let changed = call(
                &mut s,
                json!({"op":"control","token":first,"action":{"type":"track","value":1}}),
            )
            .unwrap();
            assert_ne!(&changed["token"], first);
            let changed_row = call(&mut s, json!({"op":"library"})).unwrap()["videos"][0].clone();
            assert_eq!(changed_row["track"], 1);
            assert!(call(
                &mut s,
                json!({"op":"saveCues","token":first,"segments":segments})
            )
            .is_err());
            call(
                &mut s,
                json!({"op":"saveCues","token":changed["token"],"segments":segments}),
            )
            .unwrap();
            let back = call(&mut s,json!({"op":"control","token":changed["token"],"action":{"type":"track","value":0}})).unwrap();
            assert_ne!(back["captions"]["edited"], true);
        }
        call(
            &mut s,
            json!({"op":"control","action":{"type":"pause","value":true}}),
        )
        .unwrap();
        call(
            &mut s,
            json!({"op":"control","action":{"type":"seek","value":1.0}}),
        )
        .unwrap();
        for _ in 0..50 {
            let status = call(&mut s, json!({"op":"control","action":{"type":"status"}})).unwrap();
            if status["seeking"] == false && number(&status["time"]) > 0.5 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        call(&mut s, json!({"op":"stop"})).unwrap();
        let row = call(&mut s, json!({"op":"library"})).unwrap()["videos"][0].clone();
        assert_eq!(&row["id"], id);
        assert!(number(&row["position"]) > 0.5);
    }

    #[test]
    fn gapless_updates_lyrics_and_expires_previous_token_without_reopening() {
        let Some(sample) = std::env::var_os("DAOWAVE_TAG_SAMPLE") else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.mp3");
        let second = temp.path().join("second.mp3");
        std::fs::copy(&sample, &first).unwrap();
        std::fs::copy(&sample, &second).unwrap();
        std::fs::write(second.with_extension("lrc"), "[00:00]second").unwrap();
        let mut s = Session::default();
        call(&mut s, json!({"op":"init","data":temp.path().join("data")})).unwrap();
        let second = call(&mut s, json!({"op":"link","path":second})).unwrap()["path"].clone();
        let info = call(
            &mut s,
            json!({"op":"open","path":first,"kind":"music","volume":0.}),
        )
        .unwrap();
        let mut plan = json!({"op":"audioPlan","token":info["token"],"transition":"gapless","seconds":3,"normalization":"off","next":first});
        assert!(call(&mut s, plan.clone()).is_err());
        plan["next"] = second.clone();
        plan["nextEqualizer"] = json!({"bands":[18,0,0,0,0,0,0,0,0,0],"gain":0});
        assert!(call(&mut s, plan.clone()).is_err());
        plan["nextEqualizer"]["bands"][0] = json!(3);
        call(&mut s, plan.clone()).unwrap();
        assert!(call(
            &mut s,
            json!({"op":"songFile","action":"forget","path":second})
        )
        .is_err());
        let deadline = Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let status = call(&mut s, json!({"op":"control","action":{"type":"status"}})).unwrap();
            if status["handoff"].is_object() {
                assert_eq!(status["handoff"]["path"], second);
                assert_eq!(status["handoff"]["lyrics"]["content"], "[00:00]second");
                assert_ne!(status["handoff"]["token"], info["token"]);
                assert_eq!(status["ended"], false);
                assert!(call(&mut s, plan).is_err());
                assert!(call(&mut s, json!({"op":"resetCues","token":info["token"]})).is_err());
                break;
            }
            assert!(Instant::now() < deadline, "{status}");
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        call(&mut s, json!({"op":"stop"})).unwrap();
    }
}
