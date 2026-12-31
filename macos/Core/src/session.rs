use crate::{
    mpv::{audio::Audio, Action, Decoder},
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
    task: queue::Queue,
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
    Music(Audio),
}
struct Playing {
    private: Option<vault::reader::Playback>,
    player: Player,
    source: Option<ai::Source>,
    saved: Instant,
    token: String,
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
impl Playing {
    fn control(&self, action: Action) -> AppResult<Value> {
        match &self.player {
            Player::Video(v) => v.control(action),
            Player::Music(a) => {
                match action {
                    Action::Pause(p) => a.pause(p)?,
                    Action::Seek(t) if t >= 0. => a.seek(t)?,
                    Action::Volume(v) if (0.0..=1.).contains(&v) => {
                        a.volume((v * 100.).round() as i32)?
                    }
                    Action::Status => (),
                    _ => return Err(AppError::invalid("无效的音频操作")),
                }
                let state = a.state();
                Ok(json!({"time":a.position(),"paused":state!=3,"ended":state==6}))
            }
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
            .block_on(decoder.frame(width, height, force))
            .ok()
    }
    fn stop(&mut self) -> AppResult<()> {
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
                let audio = Audio::open(&path, false, "")?;
                let info = json!({"duration":audio.duration(),"artist":audio.tag("artist"),"lyrics":music::find_lyrics_sidecar(&path).ok().flatten()});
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
                captions = docs
                    .get(format!("edited-{track}.json"))
                    .or_else(|| docs.get(format!("subtitles-{track}.jsonl")))
                    .or_else(|| {
                        docs.as_object()?
                            .values()
                            .find(|v| v["segments"].is_array())
                    })
                    .cloned()
                    .unwrap_or_default();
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
                let (decoder, mut info) = Decoder::display(&item.path, item.track(), host)
                    .or_else(|_| Decoder::open(&item.path, item.track()))?;
                #[cfg(not(target_os = "macos"))]
                let (decoder, mut info) = {
                    drop(host);
                    Decoder::open(&item.path, item.track())?
                };
                let track = info["track"].as_u64().unwrap_or(0) as usize;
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
            token,
        };
        if position > 0. && position < number(&info["duration"]) - 1. {
            active.control(Action::Seek(position))?;
        }
        active.control(Action::Volume(req["volume"].as_f64().unwrap_or(1.)))?;
        info["status"] = active.control(Action::Pause(false))?;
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
        match op.as_str() {
            "playlists" => collection::edit(&paths, req),
            "library" => {
                let roots = Roots::load(&paths)?;
                Ok(
                    json!({"videos":roots.catalog(req["force"]==true)?,"music":music::music_tracks(&paths)?,
                    "destination":roots.destination(),"roots":roots.directories()}),
                )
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
            "link" => Ok(serde_json::to_value(music::import(
                &paths,
                Path::new(string(req, "path")?),
                music::ImportMode::Link,
            )?)?),
            "open" => self.open(&paths, req, host),
            "lock" | "quit" => {
                if op == "quit" {
                    self.task.shutdown()
                }
                let result = self.stop();
                self.unlocked = None;
                result.map(|_| Value::Null)
            }
            "stop" => self.stop().map(|_| Value::Null),
            "vaultInfo" => {
                Ok(json!({"exists":vault::initialized(&vault::location::current(&paths)?)?}))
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
                let (key, stamp) = vault::authenticate(&root, password, req["setup"] == true)?;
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
            "task" => Ok(self.task.status(&paths)),
            "queue" => self.task.command(&paths, req),
            "install" | "generate" | "imports" => self.task.submit(
                &paths,
                req,
                self.active.as_ref().and_then(|a| a.source.as_ref()),
            ),
            "captions" => Ok(self
                .active
                .as_ref()
                .and_then(|p| p.source.as_ref())
                .map(|s| s.captions(&paths))
                .unwrap_or_default()),
            "control" => {
                let action: Action = serde_json::from_value(req["action"].take())?;
                let active = self.active.as_mut().ok_or_else(mpv::failed)?;
                let force = matches!(action, Action::Pause(true));
                let status = active.control(action)?;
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
    fn locked_sessions_cannot_reopen_or_generate() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        call(&mut s, json!({"op":"init","data":dir.path()})).unwrap();
        let epoch = EPOCH.load(Ordering::SeqCst);
        let request =
            json!({"op":"unlock","epoch":epoch,"setup":true,"password":"test-passphrase"});
        call(&mut s, request.clone()).unwrap();
        assert!(call(&mut s, json!({"op":"vault"})).is_ok());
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
}
