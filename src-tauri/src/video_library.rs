//! A library item is published only after the WebView has decoded video.
//! Keep one source for every audio track, plus reusable compatibility versions.
use crate::error::{AppError, AppResult};
use crate::paths::valid_job_id;
use crate::store::{read_json_file, write_atomic};
use crate::transcript_cache::playback_id;
use same_file::Handle;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize)]
struct Record {
    name: String,
    signature: String,
    track: usize,
    duration: f64,
    updated: u64,
}

struct Pending {
    directory: tempfile::TempDir,
    original: PathBuf,
    handle: Handle,
    staged: Handle,
    signature: String,
}

pub struct Item {
    pub path: PathBuf,
    pub folder: PathBuf,
    record: Record,
    pending: Option<Pending>,
}

fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn valid_name(name: &str) -> bool {
    let file = Path::new(name);
    let ext = file.extension().and_then(|v| v.to_str()).unwrap_or("");
    let types: Vec<String> =
        serde_json::from_str(include_str!("../../src/learning/video-extensions.json")).unwrap();
    file.file_name().is_some_and(|v| v == name) && types.iter().any(|v| v.eq_ignore_ascii_case(ext))
}

pub fn folder_for(root: &Path, path: &Path) -> Option<PathBuf> {
    let source = path.parent()?;
    let folder = source.parent()?;
    (folder.parent()? == root
        && valid_job_id(folder.file_name()?.to_str()?)
        && source.file_name()? == "source"
        && directory(folder)
        && directory(source)
        && regular(path))
    .then(|| folder.to_owned())
}

fn stage_file(source: &Path, target: &Path) -> AppResult<()> {
    let meta = fs::metadata(source)?;
    if fs::hard_link(source, target).is_err() {
        // Across volumes the original remains untouched until the copy is
        // complete, durable and confirmed playable.
        let mut input = fs::File::open(source)?;
        let mut output = fs::File::create_new(target)?;
        if std::io::copy(&mut input, &mut output)? != meta.len() {
            return Err(AppError::invalid("复制视频不完整，原文件已保留"));
        }
        output.set_modified(meta.modified()?)?;
        output.sync_all()?;
    }
    Ok(())
}

impl Item {
    pub fn stage(root: &Path, original: &Path) -> AppResult<Self> {
        fs::create_dir_all(root)?;
        if original.canonicalize()?.starts_with(root.canonicalize()?) {
            if let Some(folder) = folder_for(root, original) {
                let item = Self::open(root, folder.file_name().unwrap().to_str().unwrap())?;
                if item.path == original {
                    return Ok(item);
                }
            }
            return Err(AppError::invalid("请直接从视频库打开此视频"));
        }
        let name = original.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if !valid_name(name) || !regular(original) {
            return Err(AppError::invalid("请选择有效的本地视频原文件"));
        }
        let handle = Handle::from_path(original)?;
        let signature = playback_id(original)?;
        let id = uuid::Uuid::new_v4().to_string();
        let directory = tempfile::Builder::new()
            .prefix(&id)
            .rand_bytes(0)
            .tempdir_in(root)?;
        let folder = directory.path().to_owned();
        fs::create_dir(folder.join("source"))?;
        let path = folder.join("source").join(name);
        stage_file(original, &path)?;
        let staged = Handle::from_path(&path)?;
        let record = Record {
            name: name.to_owned(),
            signature: playback_id(&path)?,
            track: 0,
            duration: 0.,
            updated: 0,
        };
        Ok(Self {
            path,
            folder,
            record,
            pending: Some(Pending {
                directory,
                original: original.into(),
                handle,
                staged,
                signature,
            }),
        })
    }

    pub fn open(root: &Path, id: &str) -> AppResult<Self> {
        let folder = root.join(id);
        if !valid_job_id(id) || !directory(&folder) {
            return Err(AppError::invalid("视频库条目无效"));
        }
        let mut record: Record = serde_json::from_value(
            read_json_file(&folder.join("video.json"), 16384)?
                .ok_or_else(|| AppError::not_found("未找到视频库记录"))?,
        )?;
        let path = folder.join("source").join(&record.name);
        if !valid_name(&record.name)
            || folder_for(root, &path).is_none()
            || playback_id(&path)? != record.signature
        {
            return Err(AppError::invalid("视频原片已被移动或替换"));
        }
        if record.track != 0 && !regular(&folder.join(format!("compatible-{}.mp4", record.track))) {
            record.track = 0;
        }
        Ok(Self {
            path,
            folder,
            record,
            pending: None,
        })
    }

    pub fn track(&self) -> usize {
        self.record.track
    }

    pub fn compatible(&self, track: usize) -> Option<PathBuf> {
        let path = self.folder.join(format!("compatible-{track}.mp4"));
        regular(&path).then_some(path)
    }

    pub fn commit(
        &mut self,
        preview: Option<&Path>,
        track: usize,
        duration: f64,
    ) -> AppResult<Value> {
        if !duration.is_finite()
            || duration <= 0.
            || !regular(&self.path)
            || playback_id(&self.path)? != self.record.signature
        {
            return Err(AppError::invalid("视频内容已变化或时长无效，未移动原文件"));
        }
        if let Some(output) = preview {
            if !regular(output) {
                return Err(AppError::invalid("未能保存兼容视频，原文件已保留"));
            }
            let link = output.with_file_name(format!("{}.mp4", uuid::Uuid::new_v4()));
            stage_file(output, &link)?;
            fs::rename(link, self.folder.join(format!("compatible-{track}.mp4")))?;
        }
        self.record.duration = duration;
        self.record.track = track;
        self.record.updated = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        write_atomic(
            &self.folder.join("video.json"),
            &serde_json::to_vec(&self.record)?,
        )?;
        let mut notice = None;
        if let Some(pending) = self.pending.take() {
            // From here on, dropping the session must never remove library files.
            let _ = pending.directory.keep();
            let unchanged = regular(&pending.original)
                && Handle::from_path(&self.path).is_ok_and(|h| h == pending.staged)
                && Handle::from_path(&pending.original).is_ok_and(|h| h == pending.handle)
                && playback_id(&pending.original).is_ok_and(|key| key == pending.signature);
            if !unchanged || fs::remove_file(&pending.original).is_err() {
                notice = Some("视频已入库。原路径的文件已变化或无法移除，已保留。");
            }
        }
        let mut info = self.info();
        info["notice"] = json!(notice);
        Ok(info)
    }

    pub fn info(&self) -> Value {
        let track = self.track();
        let position = read_json_file(&self.folder.join("position.json"), 1024)
            .ok()
            .flatten()
            .and_then(|p| p.as_f64())
            .unwrap_or(0.);
        json!({
            "id": self.folder.file_name().unwrap().to_str(), "path": self.path,
            "name": self.record.name, "updated": self.record.updated, "track": track,
            "duration": self.record.duration, "position": position,
            "positionKey": self.record.signature,
            "previousKey": self.pending.as_ref().map(|p| &p.signature),
            "converted": self.compatible(track).is_some(),
            "subtitles": regular(&self.folder.join(format!("subtitles-{track}.jsonl")))
                || regular(&self.folder.join(format!("subtitles-{track}.imported.jsonl")))
        })
    }
}

pub fn position(root: &Path, path: &Path, time: f64) -> AppResult<()> {
    let folder = folder_for(root, path).ok_or_else(|| AppError::invalid("视频未入库"))?;
    if !time.is_finite() || time < 0. {
        return Err(AppError::invalid("播放位置无效"));
    }
    write_atomic(&folder.join("position.json"), &serde_json::to_vec(&time)?)
}

pub fn list(root: &Path) -> AppResult<Vec<Value>> {
    if !root.try_exists()? {
        return Ok(vec![]);
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if let Ok(item) = Item::open(root, &entry.file_name().to_string_lossy()) {
            entries.push(item.info());
        }
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e["updated"].as_u64()));
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript_cache::Cache;

    #[test]
    fn importing_subtitles_preserves_translations_and_selection() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("a.mp4");
        fs::write(&original, "media").unwrap();
        let cache = Cache::library(dir.path(), &original, 1).unwrap();
        let generated =
            json!({"language":"en","segments":[{"zh":"已翻译","translationStatus":"translated"}]});
        cache.snapshot(&generated, "en").unwrap();
        assert!(cache
            .save_import(&json!({"imported":true,"language":"zh","segments":[{"text":"导入字幕"}]}))
            .unwrap());
        assert_eq!(cache.for_display(None).unwrap().unwrap()["imported"], true);
        assert_eq!(
            cache.for_display(Some(false)).unwrap().unwrap()["hasAlternate"],
            true
        );
        assert_eq!(
            cache.for_display(None).unwrap().unwrap()["segments"][0]["zh"],
            "已翻译"
        );
        assert_eq!(
            cache.for_display(Some(true)).unwrap().unwrap()["segments"][0]["text"],
            "导入字幕"
        );
        cache.snapshot(&generated, "en").unwrap();
        assert_eq!(
            cache.for_display(None).unwrap().unwrap()["segments"][0]["zh"],
            "已翻译"
        );
    }

    #[test]
    fn only_confirmed_videos_move_and_same_names_do_not_collide() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("videos");
        let original = dir.path().join("电影 1.mp4");
        fs::write(&original, "one").unwrap();
        let pending = Item::stage(&root, &original).unwrap();
        assert!(original.exists());
        assert!(list(&root).unwrap().is_empty());
        drop(pending);
        assert!(original.exists());
        for content in ["one", "two"] {
            fs::write(&original, content).unwrap();
            let mut item = Item::stage(&root, &original).unwrap();
            let info = item.commit(None, 0, 150.).unwrap();
            assert!(!original.exists());
            assert_eq!(info["converted"], false);
            let entry = Item::open(&root, info["id"].as_str().unwrap()).unwrap();
            assert_eq!(fs::read_to_string(&entry.path).unwrap(), content);
            assert_eq!(Item::stage(&root, &entry.path).unwrap().path, entry.path);
        }
        let entries = list(&root).unwrap();
        assert_eq!(entries.len(), 2);
        assert_ne!(entries[0]["path"], entries[1]["path"]);
        assert!(Item::open(&root, "../").is_err());
        assert!(position(&root, &original, 1.).is_err());
    }

    #[test]
    fn failed_conversion_and_replaced_original_are_never_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("videos");
        let original = dir.path().join("test.mkv");
        fs::write(&original, "source").unwrap();
        let mut item = Item::stage(&root, &original).unwrap();
        assert!(item
            .commit(Some(&dir.path().join("missing.mp4")), 0, 24.)
            .is_err());
        assert!(original.exists());
        assert!(list(&root).unwrap().is_empty());
        fs::rename(&original, dir.path().join("moved.mkv")).unwrap();
        fs::write(&original, "new").unwrap();
        assert!(item.commit(None, 0, 24.).unwrap()["notice"].is_string());
        assert_eq!(fs::read_to_string(original).unwrap(), "new");
        assert_eq!(fs::read_to_string(item.path).unwrap(), "source");
    }

    #[test]
    fn compatibility_position_and_per_track_transcripts_survive_reopen_and_cache_clear() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("videos");
        let original = dir.path().join("clip.mkv");
        fs::write(&original, "multiple audio tracks").unwrap();
        let mut item = Item::stage(&root, &original).unwrap();
        let target = item.folder.join("preview.mp4");
        fs::write(&target, "converted").unwrap();
        let info = item.commit(Some(&target), 1, 90.).unwrap();
        fs::remove_file(target).unwrap();
        position(&root, &item.path, 42.25).unwrap();
        for track in [0, 1] {
            let cache = Cache::library(&item.folder, &item.path, track).unwrap();
            cache.snapshot(&json!({"imported":track == 0, "language":"mixed",
                "segments":[{"id":0, "text":"Hi", "zh":format!("译文{track}"),"translationStatus":"translated"}]}), "mixed").unwrap();
        }
        drop(item);
        crate::transcript_cache::clear(dir.path()).unwrap();
        let restored = Item::open(&root, info["id"].as_str().unwrap()).unwrap();
        assert_eq!(restored.track(), 1);
        assert_eq!(restored.info()["position"], 42.25);
        assert_eq!(restored.info()["subtitles"], true);
        assert!(restored.compatible(0).is_none());
        assert_eq!(
            fs::read_to_string(restored.compatible(1).unwrap()).unwrap(),
            "converted"
        );
        assert_eq!(
            fs::read_to_string(&restored.path).unwrap(),
            "multiple audio tracks"
        );
        for track in [0, 1] {
            let cache = Cache::library(&restored.folder, &restored.path, track).unwrap();
            let data = cache.load().unwrap().unwrap();
            assert_eq!(data["segments"][0]["zh"], format!("译文{track}"));
            assert_eq!(data["imported"], track == 0);
        }
    }
}
