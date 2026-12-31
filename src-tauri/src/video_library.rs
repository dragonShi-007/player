//! A library item is published only after the WebView has decoded video.
//! Persist one playable file, with the audio tracks in their original order.
use crate::error::{AppError, AppResult};
use crate::paths::{valid_job_id, AppPaths};
use crate::store::{read_json_file, write_atomic};
use crate::transcript_cache::{playback_id, playback_id_at};
#[path = "video_catalog.rs"]
pub mod catalog;

use same_file::Handle;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    name: String,
    #[serde(default)]
    title: Option<String>,
    signature: String,
    // Playback history and backups keep their original key across renames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sample: Option<String>,
    #[serde(default)]
    converted: bool,
    #[serde(default)]
    cache_signature: Option<String>,
    #[serde(default)]
    organization: catalog::Organization,
    #[serde(default)]
    deleted_at: u64,
    #[serde(default)]
    source_len: u64,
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

pub(crate) fn valid_name(name: &str) -> bool {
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

// Choosing a new destination never moves or forgets existing libraries.
pub struct Roots(Vec<PathBuf>);

impl Roots {
    pub fn load(paths: &AppPaths) -> AppResult<Self> {
        let stored = read_json_file(&paths.data.join("video-roots.json"), 128 * 1024)?;
        let mut roots: Vec<PathBuf> = stored
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        roots.retain(|path| path.is_absolute());
        if !roots.contains(&paths.videos()) {
            roots.push(paths.videos());
        }
        Ok(Self(roots))
    }

    pub fn select(paths: &AppPaths, picked: Option<PathBuf>) -> AppResult<()> {
        let mut roots = Self::load(paths)?;
        let path = match picked {
            Some(base) if base.is_absolute() && directory(&base) => base.join("Player Videos"),
            Some(_) => return Err(AppError::invalid("请选择有效的本机目录")),
            None => paths.videos(),
        };
        fs::create_dir_all(&path)?;
        if !directory(&path) {
            return Err(AppError::invalid("视频库必须是普通目录"));
        }
        let test = tempfile::NamedTempFile::new_in(&path)?;
        test.close()?;
        let canonical = path.canonicalize()?;
        roots
            .0
            .retain(|root| root != &path && root.canonicalize().ok().as_ref() != Some(&canonical));
        roots.0.insert(0, path);
        let bytes = serde_json::to_vec(&roots.0)?;
        if bytes.len() > 128 * 1024 {
            return Err(AppError::invalid("视频库目录数量过多"));
        }
        write_atomic(&paths.data.join("video-roots.json"), &bytes)
    }

    pub fn directories(&self) -> &[PathBuf] { &self.0 }

    pub fn destination(&self) -> &Path {
        &self.0[0]
    }

    pub fn folder(&self, path: &Path) -> Option<PathBuf> {
        self.0.iter().find_map(|root| folder_for(root, path))
    }

    pub fn open(&self, id: &str) -> AppResult<Item> {
        if !valid_job_id(id) {
            return Err(AppError::invalid("视频编号无效"));
        }
        let root = self
            .0
            .iter()
            .find(|p| directory(p) && directory(&p.join(id)))
            .ok_or_else(|| AppError::not_found("未找到视频，请检查视频库目录或外接磁盘"))?;
        Item::open(root, id)
    }

    pub fn stage(&self, paths: &AppPaths, path: &Path) -> AppResult<Item> {
        self.stage_for_playback(paths, path, false)
    }

    pub fn stage_for_playback(
        &self,
        paths: &AppPaths,
        path: &Path,
        resume_conversion: bool,
    ) -> AppResult<Item> {
        self.stage_reporting(paths, path, resume_conversion, &mut |_, _| Ok(()))
    }

    pub fn stage_reporting(
        &self,
        paths: &AppPaths,
        path: &Path,
        resume_conversion: bool,
        progress: &mut dyn FnMut(u64, u64) -> AppResult<()>,
    ) -> AppResult<Item> {
        let real = path.canonicalize()?;
        for root in &self.0 {
            if root.canonicalize().is_ok_and(|p| real.starts_with(p)) {
                return Item::stage(root, path);
            }
        }
        if self.destination() != paths.videos() && !directory(self.destination()) {
            return Err(AppError::unavailable(
                "目标视频库不可用，请检查外接磁盘或更换保存目录",
            ));
        }
        // Stage Matroska like other direct formats. On the same volume this
        // is just a hard link. The original survives until the first frame.
        let external = resume_conversion
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mkv"));
        Item::stage_with_progress(self.destination(), path, external, progress)
    }

    pub fn unavailable(&self, paths: &AppPaths) -> AppResult<Vec<String>> {
        let mut names = Vec::new();
        for root in &self.0 {
            if !directory(root) {
                if root != &paths.videos() {
                    names.push(format!("视频库未连接 · {}", root.display()));
                }
                continue;
            }
            for entry in fs::read_dir(root)? {
                let entry = entry?;
                let id = entry.file_name().to_string_lossy().into_owned();
                if valid_job_id(&id) && entry.file_type()?.is_dir()
                    && entry.path().join("video.json").is_file() && Item::open_record(root, &id, true).is_err()
                {
                    names.push(format!("视频 · {}", entry.path().display()));
                }
            }
        }
        Ok(names)
    }

    pub fn entries(&self) -> AppResult<Vec<Value>> {
        let mut items = Vec::new();
        for root in &self.0 {
            if directory(root) {
                items.extend(list(root)?);
            }
        }
        items.sort_by_key(|v| std::cmp::Reverse(v["updated"].as_u64()));
        Ok(items)
    }
}

// Only files owned by the player count towards an item or may be deleted.
pub(crate) fn owned_sidecar(name: &str) -> bool {
    let numbered = |prefix: &str, suffix: &str| {
        name.strip_prefix(prefix)
            .and_then(|part| part.strip_suffix(suffix))
            .is_some_and(|n| n.parse::<u32>().is_ok())
    };
    matches!(
        name,
        "video.json" | "position.json" | "legacy-edits.json" | "companions.json" | "embedded.json" | "embedded-empty.json"
    ) || numbered("study-", ".json")
        || numbered("edited-", ".json")
        || numbered("selection-", ".json")
        || numbered("captions-", ".jsonl")
        || numbered("compatible-", ".mp4")
        || [".jsonl", ".imported.jsonl", ".choice.json"]
            .iter()
            .any(|s| numbered("subtitles-", s))
}

pub(crate) fn sidecars(folder: &Path) -> AppResult<Vec<PathBuf>> {
    let mut paths = vec![];
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.file_name().to_str().is_some_and(owned_sidecar) {
            paths.push(entry.path());
        }
    }
    Ok(paths)
}

fn stage_file(source: &Path, target: &Path) -> AppResult<()> {
    copy_reporting(source, target, true, &mut |_, _| Ok(()))
}

fn copy_reporting(
    source: &Path,
    target: &Path,
    link: bool,
    progress: &mut dyn FnMut(u64, u64) -> AppResult<()>,
) -> AppResult<()> {
    use std::io::{Read, Write};
    let meta = fs::metadata(source)?;
    if !link || fs::hard_link(source, target).is_err() {
        // Across volumes the original remains untouched until the copy is
        // complete, durable and confirmed playable.
        let mut input = fs::File::open(source)?;
        let mut output = fs::File::create_new(target)?;
        let mut buffer = vec![0; 1024 * 1024];
        let mut total = 0;
        loop {
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count])?;
            total += count as u64;
            progress(total, meta.len())?;
        }
        if total != meta.len() {
            return Err(AppError::invalid("复制视频不完整，原文件已保留"));
        }
        output.set_modified(meta.modified()?)?;
        output.sync_all()?;
    }
    Ok(())
}

// Sample at most 12 KiB at publication and on rename, never on a normal list.
// In particular, do not read a multi-gigabyte MKV just to rebuild its index.
fn media_sample(path: &Path) -> AppResult<String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Seek, SeekFrom};

    let mut file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut hash = Sha256::new();
    let mut bytes = [0u8; 4096];
    let len = size.min(bytes.len() as u64) as usize;
    let last = size - len as u64;
    for offset in [0, last / 2, last] {
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut bytes[..len])?;
        hash.update(&bytes[..len]);
        if last == 0 {
            break;
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn renamed_source(source: &Path, record: &Record) -> AppResult<(String, String)> {
    let old = source.join(&record.name);
    let original = source.canonicalize()?.join(&record.name);
    let mut found = None;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let Ok(name) = entry.file_name().into_string() else { continue };
        if path == old
            || !entry.file_type()?.is_file()
            || !valid_name(&name)
            || playback_id_at(&original, &path)? != record.signature
        {
            continue;
        }
        // On a case-insensitive volume a case-only rename can still resolve
        // through the old spelling. Never adopt a sibling over a replacement.
        if old.try_exists()? && !same_file::is_same_file(&old, &path)? {
            continue;
        }
        let sample = media_sample(&path)?;
        if record.sample.as_ref().is_some_and(|saved| saved != &sample) {
            continue;
        }
        if found.is_some() {
            return Err(AppError::invalid("有多个文件匹配原片，请恢复原文件名后重试"));
        }
        found = Some((name, sample));
    }
    found.ok_or_else(|| AppError::invalid("视频原片已被移动或替换"))
}

impl Item {
    pub fn stage(root: &Path, original: &Path) -> AppResult<Self> {
        Self::stage_input(root, original, false)
    }

    fn stage_input(root: &Path, original: &Path, remux: bool) -> AppResult<Self> {
        Self::stage_with_progress(root, original, remux, &mut |_, _| Ok(()))
    }

    fn stage_with_progress(root: &Path, original: &Path, remux: bool, progress: &mut dyn FnMut(u64,u64) -> AppResult<()>) -> AppResult<Self> {
        fs::create_dir_all(root)?;
        if !directory(root) {
            return Err(AppError::invalid("无效的视频库目录"));
        }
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
        let path = if remux {
            original.to_path_buf()
        } else {
            let path = folder.join("source").join(name);
            copy_reporting(original, &path, true, progress)?;
            path
        };
        let staged = Handle::from_path(&path)?;
        let record = Record {
            name: name.to_owned(),
            title: None,
            signature: playback_id(&path)?,
            history_key: None,
            sample: None,
            converted: false,
            cache_signature: None,
            organization: Default::default(),
            deleted_at: 0,
            source_len: 0,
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
        Self::open_record(root, id, false)
    }

    fn open_record(root: &Path, id: &str, include_deleted: bool) -> AppResult<Self> {
        let folder = root.join(id);
        if !valid_job_id(id) || !directory(root) || !directory(&folder) {
            return Err(AppError::invalid("视频库条目无效"));
        }
        let manifest = folder.join("video.json");
        let saved = read_json_file(&manifest, 16384)?
            .ok_or_else(|| AppError::not_found("未找到视频库记录"))?;
        let mut record: Record = serde_json::from_value(saved.clone())?;
        if record.deleted_at != 0 && !include_deleted {
            return Err(AppError::not_found("视频已在回收站"));
        }
        let source = folder.join("source");
        if !valid_name(&record.name) || !directory(&source) {
            return Err(AppError::invalid("视频库原片目录或文件名无效"));
        }
        let mut path = source.join(&record.name);
        if !regular(&path) || playback_id(&path)? != record.signature {
            if path.symlink_metadata().is_ok_and(|meta| !meta.is_file()) {
                return Err(AppError::invalid("视频原片已被替换"));
            }
            if record.deleted_at != 0 {
                return Err(AppError::invalid("回收站原件已发生变化"));
            }
            let (name, sample) = renamed_source(&source, &record)?;
            let candidate = source.join(&name);
            let signature = playback_id(&candidate)?;
            if folder_for(root, &candidate).is_none()
                || playback_id_at(&source.canonicalize()?.join(&record.name), &candidate)? != record.signature
            {
                return Err(AppError::invalid("视频已发生变化，请刷新视频库"));
            }
            // A second list or poster request may already have repaired this entry.
            let current = read_json_file(&manifest, 16384)?
                .ok_or_else(|| AppError::not_found("视频库记录已移除"))?;
            if current == saved {
                record.history_key.get_or_insert(record.signature);
                record.signature = signature;
                record.sample = Some(sample);
                record.name = name;
                record.title = None;
                write_atomic(&manifest, &serde_json::to_vec(&record)?)?;
            } else if current["name"] == name && current["signature"] == signature {
                record = serde_json::from_value(current)?;
            } else {
                return Err(AppError::busy("视频库记录已更新，请刷新视频库"));
            }
            path = candidate;
        }
        if record.track > 255 {
            record.track = 0;
        }
        Ok(Self {
            path,
            folder,
            record,
            pending: None,
        })
    }

    pub fn duration(&self) -> f64 { self.record.duration }

    pub fn requires_remux(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.original == self.path)
    }

    pub fn track(&self) -> usize {
        self.record.track
    }

    pub fn select_track(&mut self, track: usize) -> AppResult<()> {
        if self.pending.is_some() || track > 255 || playback_id(&self.path)? != self.record.signature {
            return Err(AppError::invalid("视频已变化或音轨无效"));
        }
        let mut next = self.record.clone();
        next.track = track;
        write_atomic(&self.folder.join("video.json"), &serde_json::to_vec(&next)?)?;
        self.record = next;
        catalog::invalidate(&self.folder);
        Ok(())
    }

    pub fn legacy(&self) -> bool {
        !self.record.converted
            && sidecars(&self.folder).is_ok_and(|files| {
                files
                    .iter()
                    .any(|path| path.extension().is_some_and(|e| e == "mp4"))
            })
    }

    pub fn delete(self, signature: &str) -> AppResult<()> {
        if self.pending.is_some()
            || self.record.signature != signature
            || playback_id(&self.path)? != signature
        {
            return Err(AppError::invalid("视频已发生变化，请刷新后再删除"));
        }
        let files = sidecars(&self.folder)?;
        fs::remove_file(&self.path)?;
        for file in files {
            fs::remove_file(file)?;
        }
        // Unexpected files, directories and symlinks are deliberately left alone.
        let _ = fs::remove_dir(self.folder.join("source"));
        catalog::invalidate(&self.folder);
        let _ = fs::remove_dir(self.folder);
        Ok(())
    }

    pub fn caption_signature(&self) -> AppResult<String> {
        match &self.record.cache_signature {
            Some(key) => Ok(key.clone()),
            None => crate::transcript_cache::media_signature(&self.path),
        }
    }

    pub fn commit_preserving_subtitles(
        &mut self,
        preview: Option<&Path>,
        track: usize,
        duration: f64,
    ) -> AppResult<Value> {
        if self.pending.is_none() {
            let mut info = self.info();
            info["notice"] = json!("部分内封字幕无法保存，本次使用临时兼容版，库中原片已保留。");
            return Ok(info);
        }
        self.publish(preview, track, duration, true)
    }

    pub fn commit(
        &mut self,
        preview: Option<&Path>,
        track: usize,
        duration: f64,
    ) -> AppResult<Value> {
        self.publish(preview, track, duration, false)
    }

    fn publish(
        &mut self,
        preview: Option<&Path>,
        track: usize,
        duration: f64,
        keep_original: bool,
    ) -> AppResult<Value> {
        if !duration.is_finite()
            || duration <= 0.
            || !regular(&self.path)
            || playback_id(&self.path)? != self.record.signature
        {
            return Err(AppError::invalid("视频内容已变化或时长无效，未移动原文件"));
        }
        let external = self.requires_remux();
        if external && preview.is_none() {
            return Err(AppError::invalid("MKV 尚未生成可播放版本，原文件已保留"));
        }
        let old_path = self.path.clone();
        let old_signature = self.record.signature.clone();
        let mut next: Record = self.record.clone();
        let mut replacement = None;
        if let Some(output) = preview {
            if !regular(output) {
                return Err(AppError::invalid("未能保存兼容视频，原文件已保留"));
            }
            // Never overwrite the current source. Publish the manifest atomically
            // before removing either the staged input or the external original.
            next.title.get_or_insert_with(|| self.record.name.clone());
            let stem = self.path.file_stem().unwrap().to_string_lossy();
            let base = format!("{stem}.mp4");
            next.name = if self.folder.join("source").join(&base).try_exists()? {
                format!("{}.mp4", uuid::Uuid::new_v4())
            } else {
                base
            };
            let dest = self.folder.join("source").join(&next.name);
            if next.cache_signature.is_none() {
                next.cache_signature = Some(crate::transcript_cache::media_signature(&self.path)?);
            }
            stage_file(output, &dest)?;
            next.signature = match playback_id(&dest) {
                Ok(signature) => signature,
                Err(error) => {
                    let _ = fs::remove_file(&dest);
                    return Err(error);
                }
            };
            next.converted = true;
            next.history_key = None;
            next.sample = None;
            replacement = Some(dest);
        }
        if next.sample.is_none() {
            next.sample = media_sample(replacement.as_ref().unwrap_or(&self.path)).ok();
        }
        next.source_len = replacement.as_ref().unwrap_or(&self.path).metadata()?.len();
        if next.cache_signature.is_none() { next.cache_signature = crate::transcript_cache::media_signature(&self.path).ok(); }
        next.duration = duration;
        next.track = track;
        next.updated = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        if let Err(error) =
            write_atomic(&self.folder.join("video.json"), &serde_json::to_vec(&next)?)
        {
            if let Some(path) = replacement {
                let _ = fs::remove_file(path);
            }
            return Err(error);
        }
        self.record = next;
        catalog::invalidate(&self.folder);
        let mut notice = None;
        if let Some(pending) = self.pending.take() {
            let _ = pending.directory.keep();
            let unchanged = regular(&pending.original)
                && Handle::from_path(&old_path).is_ok_and(|h| h == pending.staged)
                && Handle::from_path(&pending.original).is_ok_and(|h| h == pending.handle)
                && playback_id(&pending.original).is_ok_and(|key| key == pending.signature);
            if keep_original {
                notice = Some("兼容版已入库。部分内封字幕无法保存，原路径的文件已保留。");
            } else if !unchanged || fs::remove_file(&pending.original).is_err() {
                notice = Some("视频已入库。原路径的文件已变化或无法移除，已保留。");
            }
        }
        if let Some(path) = replacement {
            self.path = path;
            // For an external input the pending block above is the only
            // place allowed to remove the original, including on scan failure.
            if !external && (playback_id(&old_path).ok().as_ref() != Some(&old_signature)
                || fs::remove_file(&old_path).is_err())
            {
                notice = Some("新版已入库，旧版被占用或已更改，未能移除。");
            }
            for file in sidecars(&self.folder).unwrap_or_default() {
                if file.extension().is_some_and(|e| e == "mp4") && fs::remove_file(file).is_err() {
                    notice = Some("旧版兼容文件被占用，未能移除。");
                }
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
        let size = |path: &Path| path.metadata().map_or(0, |m| m.len());
        let bytes = size(&self.path)
            + sidecars(&self.folder)
                .unwrap_or_default()
                .iter()
                .map(|p| size(p))
                .sum::<u64>();
        json!({
            "bytes": bytes, "mediaBytes": size(&self.path), "requiresRemux": self.requires_remux(),
            "id": self.folder.file_name().unwrap().to_str(), "path": self.path,
            "name": self.record.title.as_ref().unwrap_or(&self.record.name), "updated": self.record.updated, "track": track,
            "duration": self.record.duration, "position": position,
            "positionKey": self.record.history_key.as_ref().unwrap_or(&self.record.signature),
            "fileSignature": self.record.signature, "filename": self.record.name,
            "organization": self.record.organization, "deletedAt": self.record.deleted_at,
            "previousKey": self.pending.as_ref().map(|p| &p.signature),
            "converted": self.record.converted, "legacy": self.legacy(),
            "subtitles": regular(&self.folder.join(format!("subtitles-{track}.jsonl")))
                || regular(&self.folder.join("embedded.json"))
                || regular(&self.folder.join("companions.json"))
                || regular(&self.folder.join(format!("subtitles-{track}.imported.jsonl")))
        })
    }
}

pub fn position(root: &Path, path: &Path, time: f64) -> AppResult<()> {
    let folder = folder_for(root, path).ok_or_else(|| AppError::invalid("视频未入库"))?;
    if !time.is_finite() || time < 0. {
        return Err(AppError::invalid("播放位置无效"));
    }
    write_atomic(&folder.join("position.json"), &serde_json::to_vec(&time)?)?;
    catalog::invalidate(&folder);
    Ok(())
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
    fn renamed_legacy_video_reappears_with_history_and_current_delete_guard() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("app"), dir.path().join("runtime"));
        let roots = Roots::load(&paths).unwrap();
        let original = dir.path().join("原片 01.mp4");
        fs::write(&original, "one").unwrap();
        let mut item = roots.stage(&paths, &original).unwrap();
        let before = item.commit(None, 1, 90.).unwrap();
        let id = before["id"].as_str().unwrap();
        let manifest = item.folder.join("video.json");
        let mut legacy = read_json_file(&manifest, 16384).unwrap().unwrap();
        legacy.as_object_mut().unwrap().remove("sample");
        write_atomic(&manifest, &serde_json::to_vec(&legacy).unwrap()).unwrap();
        position(roots.destination(), &item.path, 26.5).unwrap();
        let new = item.path.with_file_name("新名字 02.mp4");
        fs::rename(&item.path, &new).unwrap();
        let other = new.with_file_name("unrelated.mp4");
        fs::write(&other, "other movie").unwrap();

        let entries = roots.entries().unwrap();
        assert_eq!(entries.len(), 1);
        let info = &entries[0];
        assert_eq!(info["path"], json!(new));
        assert_eq!(info["name"], "新名字 02.mp4");
        assert_eq!(info["position"], 26.5);
        for field in ["id", "updated", "duration", "track", "positionKey"] {
            assert_eq!(info[field], before[field]);
        }
        assert!(roots.unavailable(&paths).unwrap().is_empty());
        let stored = read_json_file(&manifest, 16384).unwrap().unwrap();
        assert_eq!(stored["name"], info["name"]);
        assert_eq!(stored["signature"], playback_id(&new).unwrap());
        assert!(stored["sample"].is_string());
        assert!(roots.open(id).unwrap().delete(before["fileSignature"].as_str().unwrap()).is_err());
        assert!(new.is_file());
        let again = new.with_file_name("第三次.mp4");
        fs::rename(&new, &again).unwrap();
        let reopened = roots.stage(&paths, &again).unwrap();
        assert_eq!(reopened.info()["positionKey"], before["positionKey"]);
        let current = reopened.info();
        reopened.delete(current["fileSignature"].as_str().unwrap()).unwrap();
        assert!(!again.exists());
        assert_eq!(fs::read_to_string(other).unwrap(), "other movie");
    }

    #[test]
    fn renamed_conversion_retains_translated_captions_and_updates_title() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("videos");
        let original = dir.path().join("old.mkv");
        fs::write(&original, "source").unwrap();
        let mut item = Item::stage(&root, &original).unwrap();
        Cache::library(&item.folder, &item.path, 1).unwrap()
            .snapshot(&json!({"segments":[{"text":"Hello","zh":"你好"}]}), "auto").unwrap();
        let preview = dir.path().join("preview.mp4");
        fs::write(&preview, "converted video").unwrap();
        let before = item.commit(Some(&preview), 1, 60.).unwrap();
        let new = item.path.with_file_name("重命名.mp4");
        fs::rename(&item.path, &new).unwrap();
        let restored = Item::open(&root, before["id"].as_str().unwrap()).unwrap();
        assert_eq!(restored.info()["name"], "重命名.mp4");
        assert_eq!(restored.info()["converted"], true);
        assert_eq!(restored.caption_signature().unwrap(), item.caption_signature().unwrap());
        let cache = Cache::library(&restored.folder, &new, 1).unwrap();
        assert_eq!(cache.load().unwrap().unwrap()["segments"][0]["zh"], "你好");
    }

    #[test]
    fn rename_does_not_adopt_ambiguous_or_substituted_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("videos");
        let original = dir.path().join("original.mp4");
        fs::write(&original, "first").unwrap();
        let mut item = Item::stage(&root, &original).unwrap();
        let before = item.commit(None, 0, 20.).unwrap();
        let id = before["id"].as_str().unwrap();
        let manifest = item.folder.join("video.json");
        let saved = fs::read(&manifest).unwrap();
        let new = item.path.with_file_name("renamed.mp4");
        let other = item.path.with_file_name("other.mp4");
        fs::rename(&item.path, &new).unwrap();
        fs::hard_link(&new, &other).unwrap();
        assert!(Item::open(&root, id).is_err());
        fs::remove_file(&other).unwrap();
        fs::write(&item.path, "replacement").unwrap();
        assert!(Item::open(&root, id).is_err());
        fs::remove_file(&item.path).unwrap();
        let modified = new.metadata().unwrap().modified().unwrap();
        fs::write(&new, "other").unwrap();
        fs::File::options().write(true).open(&new).unwrap().set_modified(modified).unwrap();
        assert!(Item::open(&root, id).is_err());
        assert_eq!(fs::read(&manifest).unwrap(), saved);
        assert_eq!(fs::read_to_string(&new).unwrap(), "other");
    }

    #[cfg(unix)]
    #[test]
    fn rename_never_follows_a_link_outside_source() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("videos");
        let original = dir.path().join("test.mp4");
        fs::write(&original, "original").unwrap();
        let mut item = Item::stage(&root, &original).unwrap();
        let before = item.commit(None, 0, 10.).unwrap();
        fs::rename(&item.path, &original).unwrap();
        std::os::unix::fs::symlink(&original, item.path.with_file_name("alias.mp4")).unwrap();
        assert!(Item::open(&root, before["id"].as_str().unwrap()).is_err());
        assert_eq!(fs::read_to_string(&original).unwrap(), "original");
    }

    #[cfg(unix)]
    #[test]
    fn direct_mkv_keeps_the_source_stream_and_selected_track() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("data"), dir.path().join("runtime"));
        let roots = Roots::load(&paths).unwrap();
        let file = dir.path().join("clip.MKV");
        let size = 26_u64 << 30;
        fs::File::create(&file).unwrap().set_len(size).unwrap();
        let mut item = roots.stage(&paths, &file).unwrap();
        assert!(!item.requires_remux());
        let handle = Handle::from_path(&file).unwrap();
        assert_eq!(Handle::from_path(&item.path).unwrap(), handle);
        let info = item.commit(None, 1, 625.).unwrap();
        assert!(!file.exists());
        let renamed = item.path.with_file_name("大文件.mkv");
        fs::rename(&item.path, &renamed).unwrap();
        let entry = roots.open(info["id"].as_str().unwrap()).unwrap();
        assert_eq!(entry.path, renamed);
        assert_eq!(Handle::from_path(&entry.path).unwrap(), handle);
        assert_eq!(entry.info()["mediaBytes"], size);
        assert_eq!(entry.info()["converted"], false);
        assert_eq!(entry.track(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn large_external_mkv_is_not_copied_and_cannot_be_published_as_raw_input() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("large.mkv");
        let root = dir.path().join("library");
        let size = 26_u64 << 30;
        fs::File::create(&original).unwrap().set_len(size).unwrap();
        let mut item = Item::stage_input(&root, &original, true).unwrap();
        assert_eq!(item.info()["bytes"], size);
        assert_eq!(item.info()["requiresRemux"], true);
        assert_eq!(fs::read_dir(item.folder.join("source")).unwrap().count(), 0);
        assert!(item.commit(None, 0, 60.).is_err());
        let folder = item.folder.clone();
        drop(item);
        assert!(!folder.exists());
        assert_eq!(original.metadata().unwrap().len(), size);
        let mut item = Item::stage_input(&root, &original, true).unwrap();
        let output = item.folder.join("preview.mp4");
        fs::write(&output, "verified").unwrap();
        let info = item.commit_preserving_subtitles(Some(&output), 0, 60.).unwrap();
        assert_eq!(info["requiresRemux"], false);
        assert_eq!(original.metadata().unwrap().len(), size);
        assert_eq!(fs::read(&item.path).unwrap(), b"verified");
    }

    #[test]
    fn remux_removes_only_the_matching_external_source_after_publication() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("library");
        let original = dir.path().join("movie.mkv");
        fs::write(&original, "input").unwrap();
        let mut item = Item::stage_input(&root, &original, true).unwrap();
        let output = item.folder.join("preview.mp4");
        fs::write(&output, "verified").unwrap();
        let info = item.commit(Some(&output), 0, 60.).unwrap();
        assert!(!original.exists());
        assert!(info["notice"].is_null());
        assert_eq!(fs::read(&item.path).unwrap(), b"verified");
    }

    #[test]
    fn embedded_tracks_survive_conversion_and_do_not_replace_imports() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("library");
        let original = dir.path().join("multi.mkv");
        fs::write(&original, "source").unwrap();
        let mut item = Item::stage(&root, &original).unwrap();
        let signature = item.caption_signature().unwrap();
        let cache = Cache::library(&item.folder, &item.path, 0).unwrap();
        fs::write(item.folder.join("embedded.json"), b"{}").unwrap();
        cache
            .save_import(&json!({"imported":true,"segments":[{"text":"sidecar"}]}))
            .unwrap();
        cache
            .caption(Some(102))
            .snapshot(
                &json!({"version":3, "imported":true,
            "segments":[{"id":0,"zh":"原译文","translationStatus":"translated"}]}),
                "auto",
            )
            .unwrap();
        let output = dir.path().join("converted.mp4");
        fs::write(&output, "converted").unwrap();
        item.commit(Some(&output), 0, 20.).unwrap();
        assert_eq!(item.caption_signature().unwrap(), signature);
        let data = Cache::library(&item.folder, &item.path, 0).unwrap();
        assert_eq!(
            data.for_display(None).unwrap().unwrap()["segments"][0]["text"],
            "sidecar"
        );
        assert!(data.caption(Some(100)).load().unwrap().is_none());
        assert_eq!(
            data.caption(Some(102)).load().unwrap().unwrap()["segments"][0]["zh"],
            "原译文"
        );
        let folder = item.folder.clone();
        let key = playback_id(&item.path).unwrap();
        item.delete(&key).unwrap();
        assert!(!folder.exists());
    }

    #[test]
    fn unsaved_subtitles_keep_original_outside_library() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("library");
        let original = dir.path().join("images.mkv");
        fs::write(&original, "image subtitles").unwrap();
        let mut item = Item::stage(&root, &original).unwrap();
        let output = dir.path().join("converted.mp4");
        fs::write(&output, "converted").unwrap();
        let result = item
            .commit_preserving_subtitles(Some(&output), 0, 10.)
            .unwrap();
        assert!(result["notice"].is_string());
        assert_eq!(fs::read(&original).unwrap(), b"image subtitles");
        assert_eq!(fs::read(&item.path).unwrap(), b"converted");
        assert_eq!(fs::read_dir(item.folder.join("source")).unwrap().count(), 1);
    }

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
    fn destination_persists_and_deletion_is_scoped_to_confirmed_files() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("app"), dir.path().join("runtime"));
        let original = dir.path().join("sample.mp4");
        fs::write(&original, "one").unwrap();
        let mut first = Roots::load(&paths)
            .unwrap()
            .stage(&paths, &original)
            .unwrap();
        first.commit(None, 0, 8.).unwrap();
        let disk = dir.path().join("custom");
        fs::create_dir_all(&disk).unwrap();
        Roots::select(&paths, Some(disk.clone())).unwrap();
        let roots = Roots::load(&paths).unwrap();
        assert_eq!(roots.destination(), disk.join("Player Videos"));
        fs::write(&original, "two").unwrap();
        let mut second = roots.stage(&paths, &original).unwrap();
        let result = second.commit(None, 0, 8.).unwrap();
        assert!(second.path.starts_with(&disk));
        let id = result["id"].as_str().unwrap();
        let signature = result["positionKey"].as_str().unwrap();
        let note = second.folder.join("notes.txt");
        fs::write(&note, "never delete").unwrap();
        let size = result["bytes"].as_u64().unwrap();
        fs::write(second.folder.join("subtitles-0.jsonl"), b"abc").unwrap();
        assert_eq!(second.info()["bytes"], size + 3);
        assert!(roots.open(id).unwrap().delete("outdated").is_err());
        assert!(second.path.is_file());
        Roots::select(&paths, None).unwrap();
        let roots = Roots::load(&paths).unwrap();
        assert_eq!(roots.destination(), paths.videos());
        assert_eq!(roots.entries().unwrap().len(), 2);
        roots.open(id).unwrap().delete(signature).unwrap();
        assert!(note.exists());
        assert!(!second.path.exists());
        assert!(!second.folder.join("subtitles-0.jsonl").exists());
        assert_eq!(roots.entries().unwrap().len(), 1);
        assert!(first.path.exists());
    }

    #[test]
    fn replacing_unplayable_source_keeps_earlier_captions_and_cleans_legacy_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("videos");
        let original = dir.path().join("original.mkv");
        fs::write(&original, "bad codec").unwrap();
        let mut item = Item::stage(&root, &original).unwrap();
        let old = item.path.clone();
        let cache = Cache::library(&item.folder, &old, 1).unwrap();
        cache
            .snapshot(&json!({"segments":[{"text":"before","zh":"之前"}]}), "auto")
            .unwrap();
        let legacy = item.folder.join("compatible-1.mp4");
        fs::write(&legacy, "old").unwrap();
        let output = dir.path().join("preview.mp4");
        fs::write(&output, "valid mp4, two tracks").unwrap();
        let record = item.commit(Some(&output), 0, 10.).unwrap();
        assert!(!original.exists() && !old.exists() && !legacy.exists());
        assert!(item.path.is_file());
        assert_eq!(record["converted"], true);
        let cache = Cache::library(&item.folder, &item.path, 1).unwrap();
        assert_eq!(cache.load().unwrap().unwrap()["segments"][0]["zh"], "之前");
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
        assert!(restored.record.converted);
        assert_eq!(fs::read_to_string(&restored.path).unwrap(), "converted");
        assert_eq!(
            fs::read_dir(restored.folder.join("source"))
                .unwrap()
                .count(),
            1
        );
        assert_eq!(restored.info()["name"], "clip.mkv");
        for track in [0, 1] {
            let cache = Cache::library(&restored.folder, &restored.path, track).unwrap();
            let data = cache.load().unwrap().unwrap();
            assert_eq!(data["segments"][0]["zh"], format!("译文{track}"));
            assert_eq!(data["imported"], track == 0);
        }
    }
}
