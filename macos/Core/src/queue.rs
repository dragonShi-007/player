// Only unfinished work is journaled. Jobs never own a vault handle or key.
// The runner takes one immutable job at a time, outside the playback lock.
use crate::{paths::AppPaths, video_library::Roots, worker::Cancel, *};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    thread::JoinHandle,
    time::Instant,
};

#[derive(Clone, Serialize, Deserialize, PartialEq)]
enum Work {
    Model(String),
    Video {
        id: String,
        track: usize,
        signature: String,
    },
    Song {
        path: PathBuf,
        signature: String,
    },
    Import {
        path: PathBuf,
        signature: String,
    },
}
#[derive(Clone, Serialize, Deserialize)]
struct Job {
    id: String,
    work: Work,
    #[serde(default)]
    options: Value,
}
impl Job {
    fn new(work: Work) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            work,
            options: Value::Null,
        }
    }
    fn directory(&self, paths: &AppPaths) -> PathBuf {
        paths.data.join("native-work").join(&self.id)
    }
    fn cleanup(&self, paths: &AppPaths) -> AppResult<()> {
        let dir = self.directory(paths);
        match fs::remove_dir_all(dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    fn title(&self, paths: &AppPaths) -> String {
        let path = match &self.work {
            Work::Model(name) => {
                return match name.as_str() {
                    "whisper" => "安装 Whisper",
                    "vocals" => "安装 UVR 人声分离",
                    _ => "安装 Gemma",
                }
                .into()
            }
            Work::Video { id, .. } => Roots::load(paths)
                .and_then(|r| r.record_path(id))
                .unwrap_or_default(),
            Work::Song { path, .. } | Work::Import { path, .. } => path.clone(),
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let kind = match self.options["op"].as_str() {
            Some("scan") => "读取内封字幕",
            Some("choose") => "切换字幕轨道",
            Some("retry") => "补译",
            _ => match self.work {
                Work::Import { .. } => "移入视频",
                Work::Song { .. } => "识别歌词",
                _ => "生成字幕",
            },
        };
        format!("{kind} · {name}")
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Queued,
    Running,
    Pausing,
    Paused,
    Cancelling,
    Committing,
}
impl Stage {
    fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Pausing => "pausing",
            Self::Paused => "paused",
            Self::Cancelling => "cancelling",
            Self::Committing => "committing",
        }
    }
}
struct Entry {
    job: Job,
    title: String,
    stage: Stage,
    detail: String,
    percent: f64,
    cancel: Cancel,
}
impl Entry {
    fn new(job: Job, paths: &AppPaths, stage: Stage) -> Self {
        Self {
            title: job.title(paths),
            job,
            stage,
            detail: String::new(),
            percent: 0.,
            cancel: Cancel::default(),
        }
    }
}
#[derive(Default)]
struct State {
    entries: Vec<Entry>,
    load: Arc<Mutex<inference::PlaybackLoad>>,
    stream: live::Stream,
    finished: Vec<Value>,
    revision: u64,
    serial: u64,
    completed: u64,
    failed: u64,
    library: u64,
    active: bool,
    quit: bool,
    error: String,
}
impl State {
    fn persist(&self, paths: &AppPaths) -> AppResult<()> {
        let jobs: Vec<_> = self.entries.iter().map(|e| &e.job).collect();
        let data = serde_json::to_vec(&jobs)?;
        if data.len() > 8 << 20 {
            return Err(AppError::invalid("任务过多，请分批添加"));
        }
        store::write_atomic(&paths.data.join("native-queue.json"), &data)
    }
    fn finish(&mut self, i: usize, state: &str, detail: &str, item: &str) {
        let entry = self.entries.remove(i);
        self.serial += 1;
        self.completed += u64::from(state == "completed");
        self.failed += u64::from(state == "failed");
        if matches!(entry.job.work, Work::Import { .. }) && state == "completed" {
            self.library += 1;
        }
        self.finished.insert(
            0,
            json!({"id":entry.job.id,"title":entry.title,"state":state,"detail":detail,
              "serial":self.serial,"video":item}),
        );
        self.finished.truncate(30);
    }
}
#[derive(Default)]
pub struct Queue {
    state: Arc<Mutex<State>>,
    thread: Option<JoinHandle<()>>,
}

impl Queue {
    pub fn restore(&mut self, paths: &AppPaths) -> AppResult<()> {
        let file = paths.data.join("native-queue.json");
        if self.read_queue(paths, &file).is_err() {
            let backup = paths
                .data
                .join(format!("native-queue-{}.invalid", uuid::Uuid::new_v4()));
            fs::rename(file, backup)?;
            self.state.lock().unwrap().error =
                "队列记录损坏，已备份到数据目录。请重新添加任务。".into();
        }
        Ok(())
    }
    fn read_queue(&mut self, paths: &AppPaths, file: &Path) -> AppResult<()> {
        let Some(doc) = store::read_json_file(file, 8 << 20)? else {
            return Ok(());
        };
        let jobs: Vec<Job> = serde_json::from_value(doc)?;
        let mut seen = std::collections::HashSet::new();
        if jobs.len() > 1000
            || jobs
                .iter()
                .any(|j| !paths::valid_job_id(&j.id) || !seen.insert(&j.id))
        {
            return Err(AppError::invalid("任务记录不完整，请检查数据目录"));
        }
        self.state.lock().unwrap().entries = jobs
            .into_iter()
            .map(|job| Entry::new(job, paths, Stage::Paused))
            .collect();
        Ok(())
    }
    pub fn playing(&self, playing: bool, video: bool, stressed: bool) {
        let load = self.state.lock().unwrap().load.clone();
        let mut control = load.lock().unwrap();
        if control.stressed != stressed || control.busy != video || control.active() != playing {
            control.stressed = stressed;
            control.busy = video;
            let _ = control.update(playing);
        }
    }
    pub fn view(&self, paths: &AppPaths, s: &ai::Source, req: &Value) -> Value {
        let delta = self.state.lock().unwrap().stream.read(s, req);
        if let Some(mut patch) = delta {
            if patch["reset"] == true && patch["translating"] == true {
                patch["base"] = s.captions(paths)
            }
            return patch;
        }
        s.captions(paths)
    }
    pub fn busy(&self) -> bool {
        !self.state.lock().unwrap().entries.is_empty()
    }
    pub fn uses_video(&self, id: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .entries
            .iter()
            .any(|e| matches!(&e.job.work, Work::Video{id:other,..} if other==id))
    }
    pub fn uses_source(&self, s: &ai::Source) -> bool {
        self.state
            .lock()
            .unwrap()
            .entries
            .iter()
            .any(|e| match &e.job.work {
                Work::Video { id, .. } => {
                    s.folder.as_ref().and_then(|p| p.file_name()?.to_str()) == Some(id.as_str())
                }
                Work::Song { path, .. } => *path == s.path,
                _ => false,
            })
    }
    pub fn status(&self, paths: &AppPaths) -> Value {
        let mut doc = ai::status(paths);
        let s = self.state.lock().unwrap();
        doc["running"] = json!(s.entries.iter().any(|e| e.stage != Stage::Paused));
        doc["pending"] = json!(!s.entries.is_empty());
        doc["revision"] = json!(s.revision);
        doc["serial"] = json!(s.serial);
        // A large batch may complete more jobs than the 30-row history
        // retains between UI polls. Never send task titles to the OS.
        doc["completed"] = json!(s.completed);
        doc["failed"] = json!(s.failed);
        doc["library"] = json!(s.library);
        doc["detail"] = json!(s.error);
        doc["jobs"] = s
            .entries
            .iter()
            .map(|e| {
                let mut row = json!({"id":e.job.id,"title":e.title,"state":e.stage.name(),
                "detail":e.detail,"percent":e.percent});
                if let Work::Import { path, .. } = &e.job.work {
                    row["importPath"] = json!(path);
                }
                row
            })
            .collect::<Vec<_>>()
            .into();
        doc["finished"] = json!(s.finished);
        doc
    }
    pub fn shutdown(&mut self) {
        {
            let mut s = self.state.lock().unwrap();
            s.quit = true;
            for e in &mut s.entries {
                if e.stage == Stage::Running {
                    e.stage = Stage::Pausing;
                    e.cancel.cancel()
                }
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
    fn wake(&mut self, paths: &AppPaths) -> AppResult<()> {
        let mut state = self.state.lock().unwrap();
        if state.active || state.quit || !state.entries.iter().any(|e| e.stage == Stage::Queued) {
            return Ok(());
        }
        let shared = self.state.clone();
        let paths = paths.clone();
        self.thread = Some(
            std::thread::Builder::new()
                .name("dao-queue".into())
                .spawn(move || run(paths, shared))?,
        );
        state.active = true;
        Ok(())
    }
    pub fn command(&mut self, paths: &AppPaths, req: &Value) -> AppResult<Value> {
        let mut state = self.state.lock().unwrap();
        let action = req["action"].as_str().unwrap_or("");
        if action == "clear" {
            state.finished.clear();
            return Ok(Value::Null);
        }
        let i = state
            .entries
            .iter()
            .position(|e| req["id"] == e.job.id)
            .ok_or_else(|| AppError::invalid("任务已经结束"))?;
        let e = &mut state.entries[i];
        match (action, e.stage) {
            ("pause", Stage::Queued) => e.stage = Stage::Paused,
            ("resume", Stage::Paused) => {
                e.stage = Stage::Queued;
                e.cancel = Cancel::default();
                e.detail.clear();
            }
            ("pause", Stage::Running) | ("cancel", Stage::Running | Stage::Pausing) => {
                e.stage = if action == "pause" {
                    Stage::Pausing
                } else {
                    Stage::Cancelling
                };
                e.cancel.cancel();
            }
            ("cancel", Stage::Queued | Stage::Paused) => {
                e.job.cleanup(paths)?;
                state.finish(i, "cancelled", "已取消", "");
                state.persist(paths)?;
            }
            _ => return Err(AppError::busy("任务状态已改变，请刷新后重试")),
        }
        drop(state);
        self.wake(paths)?;
        Ok(Value::Null)
    }
    pub fn submit(
        &mut self,
        paths: &AppPaths,
        req: &Value,
        source: Option<&ai::Source>,
    ) -> AppResult<Value> {
        let mut batch = vec![];
        match req["op"].as_str() {
            Some("install") => {
                let Some(name @ ("whisper" | "gemma" | "vocals")) = req["model"].as_str() else {
                    return Err(AppError::invalid("未知模型"));
                };
                batch.push(Work::Model(name.into()));
            }
            Some("generate" | "scan" | "choose" | "retry") => {
                let s = source.ok_or_else(|| AppError::invalid("仅支持普通库视频和音乐"))?;
                let signature = transcript_cache::playback_id(&s.path)?;
                batch.push(if let Some(folder) = &s.folder {
                    let id = folder
                        .file_name()
                        .and_then(|n| n.to_str())
                        .ok_or_else(mpv::failed)?
                        .to_owned();
                    Work::Video {
                        id,
                        track: s.track.unwrap_or(0),
                        signature,
                    }
                } else {
                    Work::Song {
                        path: s.path.clone(),
                        signature,
                    }
                });
            }
            Some("imports") => {
                let files = req["files"].as_array().ok_or_else(mpv::failed)?;
                if files.is_empty() || files.len() > 1000 {
                    return Err(AppError::invalid("请选择 1 至 1000 个视频文件"));
                }
                for file in files {
                    let path = PathBuf::from(file.as_str().unwrap_or_default());
                    let signature = transcript_cache::playback_id(&path)?;
                    batch.push(Work::Import { path, signature });
                }
            }
            _ => return Err(AppError::invalid("任务类型无效")),
        }
        let mut entries = vec![];
        for work in batch {
            let mut job = Job::new(work);
            job.options = json!({"op":req["op"],"choice":req["choice"],"segment":req["segment"],
                "language":req["language"],"vocals":req["vocals"],"enhance":req["enhance"],
                "soundFilter":req["soundFilter"],
                "cpu":req["cpu"],"parallel":req["parallel"],"original":req["original"],"offline":req["offline"],"mirror":req["mirror"]});
            if req["op"] == "generate" {
                models::language(&job.options)?;
            }
            entries.push(Entry::new(job, paths, Stage::Queued));
        }
        let mut s = self.state.lock().unwrap();
        let before = s.entries.len();
        for e in entries {
            if !s.entries.iter().any(|other| {
                other.job.work == e.job.work && other.job.options["op"] == e.job.options["op"]
            }) {
                s.entries.push(e)
            }
        }
        if before == s.entries.len() {
            return Err(AppError::busy("任务已在队列中"));
        }
        if s.entries.len() > 1000 {
            s.entries.truncate(before);
            return Err(AppError::invalid("队列最多保留 1000 项任务"));
        }
        if let Err(e) = s.persist(paths) {
            s.entries.truncate(before);
            return Err(e);
        }
        s.error.clear();
        let result = json!({"id":s.entries[before].job.id,"count":s.entries.len()-before});
        drop(s);
        self.wake(paths)?;
        Ok(result)
    }
    pub fn forget_finished(&self) {
        self.state.lock().unwrap().finished.clear();
    }
}

fn run(paths: AppPaths, shared: Arc<Mutex<State>>) {
    loop {
        let (job, cancel) = {
            let mut s = shared.lock().unwrap();
            if s.quit {
                s.active = false;
                return;
            }
            let Some(entry) = s.entries.iter_mut().find(|e| e.stage == Stage::Queued) else {
                s.active = false;
                return;
            };
            entry.stage = Stage::Running;
            entry.detail = "正在准备…".into();
            (entry.job.clone(), entry.cancel.clone())
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            execute(&paths, &job, &cancel, &shared)
        }))
        .unwrap_or_else(|_| Err(AppError::internal("任务中断")));
        let mut s = shared.lock().unwrap();
        let i = s.entries.iter().position(|e| e.job.id == job.id).unwrap();
        if matches!(job.work, Work::Video { .. } | Work::Song { .. }) {
            s.stream.clear();
            s.revision += 1;
        }
        if s.entries[i].stage == Stage::Pausing && result.is_err() {
            s.entries[i].stage = Stage::Paused;
            s.entries[i].detail = "继续时会重新校验文件".into();
            continue;
        }
        if job.cleanup(&paths).is_err() {
            s.entries[i].stage = Stage::Paused;
            s.entries[i].detail = "清理未完成，请检查磁盘后取消任务".into();
            continue;
        }
        match result {
            Ok((detail, id)) => s.finish(i, "completed", &detail, &id),
            Err(_) if cancel.is_cancelled() => s.finish(i, "cancelled", "已取消", ""),
            Err(err) => s.finish(i, "failed", &err.message, ""),
        }
        if let Err(e) = s.persist(&paths) {
            s.error = e.message
        }
    }
}

// A container header or a nonzero file size alone doesn't prove playability.
pub fn inspect_video(path: &Path) -> AppResult<Value> {
    let (decoder, info) = mpv::Decoder::probe(path)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    let pixels = rt.block_on(decoder.frame(160, 90, true))?;
    if pixels.len() != 160 * 90 * 4 {
        return Err(mpv::failed());
    }
    Ok(info)
}

fn verify(path: &Path, signature: &str) -> AppResult<()> {
    if !path.is_absolute()
        || !path.symlink_metadata()?.is_file()
        || transcript_cache::playback_id(path)? != signature
    {
        return Err(AppError::invalid("源文件已变化，请重新添加任务"));
    }
    Ok(())
}
fn execute(
    paths: &AppPaths,
    job: &Job,
    cancel: &Cancel,
    shared: &Mutex<State>,
) -> AppResult<(String, String)> {
    let update = |detail: &str, percent: f64, changed: bool| {
        let mut s = shared.lock().unwrap();
        if let Some(e) = s.entries.iter_mut().find(|e| e.job.id == job.id) {
            if !detail.is_empty() {
                e.detail = detail.into()
            }
            e.percent = percent.clamp(0., 100.);
            if changed {
                s.revision += 1;
            }
        }
    };
    let check = || {
        if cancel.is_cancelled() {
            Err(AppError::busy("已停止"))
        } else {
            Ok(())
        }
    };
    check()?;
    let mut model = None;
    let source = match &job.work {
        Work::Video {
            id,
            track,
            signature,
        } => {
            let item = Roots::load(paths)?.open(id)?;
            verify(&item.path, signature)?;
            Some(ai::Source {
                path: item.path,
                folder: Some(item.folder),
                track: Some(*track),
            })
        }
        Work::Song { path, signature } => {
            if !music::music_tracks(paths)?
                .iter()
                .any(|t| t.path == *path && music::available(t))
            {
                return Err(AppError::invalid("歌曲已从音乐库移除"));
            }
            verify(path, signature)?;
            Some(ai::Source {
                path: path.clone(),
                folder: None,
                track: None,
            })
        }
        Work::Model(name) => {
            model = Some(name.as_str());
            None
        }
        Work::Import { path, signature } => {
            if !path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(video_library::valid_name)
            {
                return Err(AppError::invalid("文件类型不支持"));
            }
            verify(path, signature)?;
            let roots = Roots::load(paths)?;
            let real = path.canonicalize()?;
            if roots
                .directories()
                .iter()
                .chain([&paths.data])
                .any(|dir| real.starts_with(dir.canonicalize().unwrap_or_else(|_| dir.clone())))
                || vault::location::current(paths)
                    .is_ok_and(|dir| real.starts_with(dir.canonicalize().unwrap_or(dir)))
            {
                return Err(AppError::invalid("不能从播放器的存储目录重复移入"));
            }
            let start = Instant::now();
            let report = |detail: &str, done: u64, total: u64| {
                check()?;
                let seconds = start.elapsed().as_secs_f64().max(0.001);
                let speed = done as f64 / seconds;
                let remaining = total.saturating_sub(done) as f64 / speed.max(1.);
                update(
                    &format!(
                        "{detail} · {:.1} MB/s · 约 {:.0} 秒",
                        speed / 1e6,
                        remaining
                    ),
                    90. * done as f64 / total.max(1) as f64,
                    false,
                );
                Ok(())
            };
            if let Some(item) =
                roots.duplicate(path, &mut |n, total| report("比对重复文件", n, total))?
            {
                check()?;
                return Ok((
                    "已在库中，保留原文件".into(),
                    item.info()["id"].as_str().unwrap().into(),
                ));
            }
            check()?;
            let mut item = roots.stage_reporting(paths, path, false, &mut |n, total| {
                report("正在复制", n, total)
            })?;
            check()?;
            update("验证首帧", 95., false);
            let info = inspect_video(&item.path)?;
            verify(path, signature)?;
            {
                let mut s = shared.lock().unwrap();
                check()?;
                s.entries
                    .iter_mut()
                    .find(|e| e.job.id == job.id)
                    .unwrap()
                    .stage = Stage::Committing;
            }
            let row = item.commit(
                None,
                info["track"].as_u64().unwrap_or_default() as usize,
                info["duration"].as_f64().ok_or_else(mpv::failed)?,
            )?;
            return Ok((
                row["notice"].as_str().unwrap_or("已移入视频库").into(),
                row["id"].as_str().unwrap().into(),
            ));
        }
    };
    let folder = job.directory(paths);
    fs::create_dir_all(&folder)?;
    let mut draft = None;
    let cache = match job.options["op"].as_str() {
        Some("scan" | "choose") => {
            let s = source.as_ref().ok_or_else(mpv::failed)?;
            let choice = if job.options["op"] == "choose" {
                Some(
                    job.options["choice"]
                        .as_u64()
                        .and_then(|v| u32::try_from(v).ok())
                        .ok_or_else(mpv::failed)?,
                )
            } else {
                None
            };
            update("正在读取内封文字字幕", 5., false);
            let target = captions::scan(paths, s, &folder, cancel, choice)?;
            update("已读取字幕", 50., true);
            if target.is_none()
                || ai::status(paths)["gemma"] != true
                || job.options["original"] == true
            {
                return Ok(("已检查内封字幕".into(), String::new()));
            }
            target
        }
        Some("retry") => {
            let s = source.as_ref().ok_or_else(mpv::failed)?;
            draft = editing::read(s, paths)?;
            Some(if let Some(original) = &draft {
                captions::draft_log(s, &folder, original)?
            } else {
                captions::retry(s, paths)?
            })
        }
        _ => None,
    };
    check()?;
    let load = shared.lock().unwrap().load.clone();
    let result = ai::run(
        paths,
        source.as_ref(),
        model,
        cache,
        &job.options,
        &folder,
        cancel,
        &load,
        update,
        |event| {
            if let Some(s) = &source {
                let mut state = shared.lock().unwrap();
                if state.stream.push(s, event) {
                    state.revision += 1;
                }
            }
        },
    );
    load.lock().unwrap().detach();
    if let (Some(original), Some(s)) = (&draft, &source) {
        captions::merge_draft(s, paths, &folder, original)?
    }
    result?;
    Ok(("任务已完成".into(), String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wait(queue: &Queue, paths: &AppPaths, until: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let status = queue.status(paths);
            if until(&status) {
                return status;
            }
            assert!(start.elapsed().as_secs() < 15, "{status}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn restored_jobs_wait_for_consent_and_revalidate_inputs() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().join("data"), temp.path().into());
        let path = temp.path().join("video.mkv");
        fs::write(&path, b"original").unwrap();
        let job = Job::new(Work::Import {
            signature: transcript_cache::playback_id(&path).unwrap(),
            path: path.clone(),
        });
        let file = paths.data.join("native-queue.json");
        store::write_atomic(&file, &serde_json::to_vec(&vec![&job]).unwrap()).unwrap();
        let mut queue = Queue::default();
        queue.restore(&paths).unwrap();
        let status = queue.status(&paths);
        assert_eq!(status["jobs"][0]["state"], "paused");
        assert_eq!(status["jobs"][0]["importPath"], json!(path));
        assert_eq!(status["running"], false);
        fs::write(&path, b"changed").unwrap();
        queue
            .command(&paths, &json!({"action":"resume","id":job.id}))
            .unwrap();
        let done = wait(&queue, &paths, |s| s["pending"] == false);
        assert_eq!(done["finished"][0]["state"], "failed");
        assert_eq!(fs::read(&path).unwrap(), b"changed");
        assert_eq!(fs::read(&file).unwrap(), b"[]");
        queue.shutdown();
    }

    #[test]
    fn malformed_job_id_never_becomes_a_cleanup_path() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().join("data"), temp.path().into());
        let mut job = Job::new(Work::Model("whisper".into()));
        job.id = "../music".into();
        let file = paths.data.join("native-queue.json");
        store::write_atomic(&file, &serde_json::to_vec(&vec![&job]).unwrap()).unwrap();
        let mut queue = Queue::default();
        queue.restore(&paths).unwrap();
        assert!(!queue.busy());
        assert!(!file.exists());
        assert!(queue
            .command(&paths, &json!({"action":"cancel","id":job.id}))
            .is_err());
        assert!(queue.status(&paths)["detail"]
            .as_str()
            .unwrap()
            .contains("备份"));
    }

    #[cfg(unix)]
    #[test]
    fn pause_releases_worker_and_cancel_removes_checkpoints() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().join("data"), temp.path().into());
        let engine = paths.runtime.join("learning-engine");
        fs::write(
            &engine,
            r#"#!/bin/sh
if [ "$6" = whisper ] && [ ! -f "$0.go" ]; then
    touch "$0.started"
    exec sleep 30
fi
exit 0
"#,
        )
        .unwrap();
        fs::set_permissions(&engine, fs::Permissions::from_mode(0o700)).unwrap();
        let mut queue = Queue::default();
        let request = json!({"op":"install","model":"whisper"});
        let a = queue.submit(&paths, &request, None).unwrap();
        wait(&queue, &paths, |_| {
            engine.with_extension("started").exists()
        });
        assert!(queue.submit(&paths, &request, None).is_err());
        queue
            .submit(&paths, &json!({"op":"install","model":"gemma"}), None)
            .unwrap();
        queue
            .command(&paths, &json!({"action":"pause","id":a["id"]}))
            .unwrap();
        let done = wait(&queue, &paths, |s| s["running"] == false);
        assert_eq!(done["jobs"][0]["state"], "paused");
        assert_eq!(done["finished"][0]["state"], "completed");
        fs::write(engine.with_extension("go"), b"").unwrap();
        queue
            .command(&paths, &json!({"action":"resume","id":a["id"]}))
            .unwrap();
        let done = wait(&queue, &paths, |s| s["pending"] == false);
        assert_eq!(done["finished"][0]["id"], a["id"]);
        assert_eq!(done["finished"][0]["state"], "completed");
        fs::remove_file(engine.with_extension("go")).unwrap();
        fs::remove_file(engine.with_extension("started")).unwrap();
        let b = queue.submit(&paths, &request, None).unwrap();
        wait(&queue, &paths, |_| {
            engine.with_extension("started").exists()
        });
        let dir = paths
            .data
            .join("native-work")
            .join(b["id"].as_str().unwrap());
        assert!(dir.exists());
        queue
            .command(&paths, &json!({"action":"cancel","id":b["id"]}))
            .unwrap();
        let done = wait(&queue, &paths, |s| s["pending"] == false);
        assert_eq!(done["finished"][0]["state"], "cancelled");
        assert!(!dir.exists());
        queue.shutdown();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_verified_unique_videos_move() {
        let Some(sample) = std::env::var_os("DAOWAVE_MPV_SAMPLE") else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().join("data"), temp.path().into());
        let a = temp.path().join("first.mkv");
        let b = temp.path().join("second.mkv");
        let c = temp.path().join("broken.mkv");
        fs::copy(sample, &a).unwrap();
        fs::copy(&a, &b).unwrap();
        fs::write(&c, b"broken").unwrap();
        let mut queue = Queue::default();
        queue
            .submit(&paths, &json!({"op":"imports","files":[a,b,c]}), None)
            .unwrap();
        let done = wait(&queue, &paths, |s| s["pending"] == false);
        assert_eq!(done["finished"][2]["state"], "completed", "{done}");
        assert_eq!(done["finished"][1]["video"], done["finished"][2]["video"]);
        assert_eq!(done["finished"][0]["state"], "failed");
        assert_eq!(done["completed"], 2);
        assert_eq!(done["failed"], 1);
        assert!(!a.exists() && b.exists() && c.exists());
        assert_eq!(Roots::load(&paths).unwrap().catalog(true).unwrap().len(), 1);
        queue.shutdown();
    }
}
