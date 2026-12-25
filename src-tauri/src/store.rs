//! 任务清单和配置的持久化。写盘一律先写临时文件再 rename，断电也不会留下半个文件。
//! Job 字段和 learn-site 旧版一致（camelCase），前端和 pipeline.py 的约定不变。
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const RUNNING_STATES: [&str; 6] = ["queued", "extracting", "transcribing", "translating", "encoding", "muxing"];
pub const SETTLED_STATES: [&str; 5] = ["ready", "complete", "error", "cancelled", "interrupted"];

pub fn is_running(state: &str) -> bool { RUNNING_STATES.contains(&state) }
pub fn is_settled(state: &str) -> bool { SETTLED_STATES.contains(&state) }

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub total: u64,
    pub translated: u64,
    pub failed: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Playback {
    pub file: String,
    pub content_type: String,
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AudioOptions {
    pub keep: Vec<i64>,
    pub selected: Option<i64>,
    pub channel: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedOptions {
    pub track: i64,
    pub companion: Option<i64>,
    pub language: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OcrOptions {
    pub language: String,
    pub interval: f64,
    pub crop: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub name: String,
    pub input: String,
    pub language: String,
    #[serde(default)]
    pub model: String,
    #[serde(default = "default_display")]
    pub subtitle_display: String,
    #[serde(default = "yes")]
    pub embed_subtitles: bool,
    pub kind: String,
    pub created_at: String,
    pub state: String,
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts: Option<Counts>,
    #[serde(default)]
    pub playable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback: Option<Playback>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_options: Option<AudioOptions>,
    #[serde(default)]
    pub edited_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded: Option<EmbeddedOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr: Option<OcrOptions>,
    /// 视频时长（秒），导入时由 ffprobe 写入，给视频库显示
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    #[serde(default)]
    pub thumbnail: bool,
}

fn default_display() -> String { "bilingual".into() }
fn yes() -> bool { true }

/// 写临时文件并 fsync 后 rename 覆盖目标
pub fn write_atomic(path: &Path, bytes: &[u8]) -> AppResult<()> {
    use std::io::Write;
    let dir = path.parent().ok_or_else(|| AppError::internal("目标路径无效"))?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let temp = dir.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
    {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(error.into());
    }
    Ok(())
}

/// 读小型 JSON（任务目录里的字幕、解析缓存等），拒绝符号链接和超过上限的文件
pub fn read_json_file(path: &Path, limit: u64) -> AppResult<Option<Value>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !meta.is_file() { return Ok(None); }
    if meta.len() > limit { return Err(AppError::invalid("字幕数据过大")); }
    Ok(Some(serde_json::from_slice(&std::fs::read(path)?)?))
}

/// 任务清单。顺序即最近使用顺序（最后一项最新），和旧版 Map 的插入顺序一致。
pub struct JobStore {
    path: PathBuf,
    jobs: Vec<Job>,
    /// 启动时发现清单损坏并已备份到这里，设置页会提示
    pub recovered_from: Option<PathBuf>,
}

impl JobStore {
    pub fn open(path: PathBuf) -> AppResult<Self> {
        let mut store = Self { path, jobs: Vec::new(), recovered_from: None };
        let bytes = match std::fs::read(&store.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(store),
            Err(error) => return Err(error.into()),
        };
        match serde_json::from_slice::<Vec<Value>>(&bytes) {
            Ok(items) => {
                for item in items {
                    let Ok(mut job) = serde_json::from_value::<Job>(item) else { continue };
                    if !crate::paths::valid_job_id(&job.id) { continue; }
                    if is_running(&job.state) {
                        job.state = "interrupted".into();
                        job.detail = "应用已重启，处理被中断；可以重新生成字幕".into();
                    }
                    store.jobs.push(job);
                }
            }
            Err(_) => {
                // 空文件或损坏：原样备份后从空清单开始，不让整个应用打不开
                let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let backup = store.path.with_file_name(format!("index.json.corrupt-{stamp}"));
                std::fs::rename(&store.path, &backup)?;
                store.recovered_from = Some(backup);
            }
        }
        Ok(store)
    }

    pub fn persist(&self) -> AppResult<()> {
        let mut bytes = serde_json::to_vec(&self.jobs)?;
        bytes.push(b'\n');
        write_atomic(&self.path, &bytes)
    }

    pub fn get(&self, id: &str) -> Option<&Job> { self.jobs.iter().find(|job| job.id == id) }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Job> { self.jobs.iter_mut().find(|job| job.id == id) }

    /// 最近使用的在前
    pub fn list(&self) -> Vec<Job> { self.jobs.iter().rev().cloned().collect() }

    pub fn insert(&mut self, job: Job) { self.jobs.push(job); }

    /// 重新处理旧视频时把它移到最近
    pub fn touch(&mut self, id: &str) {
        if let Some(index) = self.jobs.iter().position(|job| job.id == id) {
            let job = self.jobs.remove(index);
            self.jobs.push(job);
        }
    }

    pub fn remove(&mut self, id: &str) -> Option<Job> {
        let index = self.jobs.iter().position(|job| job.id == id)?;
        Some(self.jobs.remove(index))
    }
}

/// 用户可改的设置。可执行文件路径不在这里：它们只来自安装包，前端无法指定要运行的程序。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// 使用的 Ollama 地址：系统已运行的实例（11434）或应用自带的实例（11435）
    pub ollama: String,
    /// true 表示由应用自己启动和关闭 Ollama
    #[serde(default)]
    pub managed_ollama: bool,
    #[serde(default)]
    pub translation_model: String,
    #[serde(default = "default_whisper")]
    pub whisper_size: String,
    #[serde(default = "default_device")]
    pub device: String,
    #[serde(default)]
    pub setup_complete: bool,
}

fn default_whisper() -> String { "medium".into() }
fn default_device() -> String { "cpu".into() }

impl Default for Settings {
    fn default() -> Self {
        Self {
            ollama: "http://127.0.0.1:11434".into(),
            managed_ollama: false,
            translation_model: String::new(),
            whisper_size: default_whisper(),
            device: default_device(),
            setup_complete: false,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }
    pub fn save(&self, path: &Path) -> AppResult<()> {
        write_atomic(path, &serde_json::to_vec_pretty(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, state: &str) -> Job {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": "a.mp4", "input": "source.mp4", "language": "auto", "kind": "subtitles",
            "createdAt": "2026-01-01T00:00:00Z", "state": state
        })).unwrap()
    }

    #[test]
    fn empty_or_corrupt_index_is_backed_up_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.json");
        std::fs::write(&path, b"").unwrap();
        let store = JobStore::open(path.clone()).unwrap();
        assert!(store.list().is_empty());
        let backup = store.recovered_from.clone().unwrap();
        assert!(backup.exists() && !path.exists());
        store.persist().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]\n");
    }

    #[test]
    fn running_jobs_become_interrupted_and_bad_ids_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.json");
        let id = uuid::Uuid::new_v4().to_string();
        let items = vec![job(&id, "translating"), job("../escape", "complete")];
        std::fs::write(&path, serde_json::to_vec(&items).unwrap()).unwrap();
        let store = JobStore::open(path).unwrap();
        let jobs = store.list();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].state, "interrupted");
    }

    #[test]
    fn persist_round_trips_and_touch_reorders() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.json");
        let (a, b) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
        let mut store = JobStore::open(path.clone()).unwrap();
        store.insert(job(&a, "complete"));
        store.insert(job(&b, "ready"));
        store.touch(&a);
        store.persist().unwrap();
        let reopened = JobStore::open(path).unwrap();
        assert_eq!(reopened.list().iter().map(|j| j.id.clone()).collect::<Vec<_>>(), vec![a, b]);
        assert!(std::fs::read_dir(dir.path()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
    }

    #[test]
    fn settings_fall_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
    }
}
