//! One local snapshot per media path and audio track. Append each completed
//! sentence before displaying it. A fresh snapshot replaces the log on completion.
use crate::error::{AppError, AppResult};
use crate::store::{read_json_file, write_atomic};
use crate::worker::Translation;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

// Includes the initial snapshot and the appended per-sentence updates.
const MAX_LOG: u64 = 96 * 1024 * 1024;
const DIRECTORY: &str = "transcripts-v1";

pub struct Cache {
    file: PathBuf,
    signature: String,
    library: bool,
    legacy_lyrics: Option<(Sha256, PathBuf)>,
}

fn update_signature(digest: &mut Sha256, path: &Path) -> AppResult<()> {
    let metadata = path.metadata()?;
    let modified = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    digest.update(metadata.len().to_le_bytes());
    digest.update(modified.as_nanos().to_le_bytes());
    Ok(())
}

pub fn media_signature(source: &Path) -> AppResult<String> {
    let mut digest = Sha256::new();
    update_signature(&mut digest, source)?;
    Ok(format!("{:x}", digest.finalize()))
}

pub fn playback_id(source: &Path) -> AppResult<String> {
    let source = source.canonicalize()?;
    playback_id_at(&source, &source)
}

// Reconstruct the stored key after a rename, using the old absolute path
// and the candidate's length and modification time. Never open the old name.
pub(crate) fn playback_id_at(canonical: &Path, source: &Path) -> AppResult<String> {
    let mut digest = Sha256::new();
    digest.update(canonical.as_os_str().as_encoded_bytes());
    update_signature(&mut digest, source)?;
    Ok(format!("{:x}", digest.finalize()))
}

pub fn apply(saved: &mut Value, update: Translation) {
    let Some(row) = saved
        .get_mut("segments")
        .and_then(|rows| rows.get_mut(update.id))
    else {
        return;
    };
    if row.get("id").and_then(Value::as_u64) != Some(update.id as u64) {
        return;
    }
    row["zh"] = update.zh.into();
    row["translationStatus"] = update.translation_status.into();
    row["translationError"] = update.translation_error.into();
}

fn cache_path(root: &Path, source: &Path, track: Option<usize>) -> PathBuf {
    let mut identity = Sha256::new();
    identity.update(source.as_os_str().as_encoded_bytes());
    identity.update([0]);
    identity.update(track.map_or(u64::MAX, |i| i as u64).to_le_bytes());
    root.join(DIRECTORY)
        .join(format!("{:x}.jsonl", identity.finalize()))
}

// Older video transcripts used path-and-track keys before the library had its
// own sidecars. Restrict migration to the exact source, never the audio cache.
pub(crate) fn video_logs(root: &Path, source: &Path) -> AppResult<Vec<(usize, PathBuf)>> {
    let folder = root.join(DIRECTORY);
    if !folder.try_exists()? {
        return Ok(vec![]);
    }
    if !folder.symlink_metadata()?.is_dir() {
        return Err(AppError::invalid("字幕缓存目录无效"));
    }
    let path = source.canonicalize()?;
    let mut files = vec![];
    for track in 0..64 {
        let file = cache_path(root, &path, Some(track));
        if file.try_exists()? {
            files.push((track, file))
        }
    }
    Ok(files)
}

impl Cache {
    // A library transcript belongs to the source and track, independent of
    // which models are currently installed. Keep the incremental retry log.
    pub fn library(folder: &Path, source: &Path, track: usize) -> AppResult<Self> {
        // Conversion replaces the file but preserves track order. A confirmed
        // replacement inherits the old cache identity, unrelated changes do not.
        let record = read_json_file(&folder.join("video.json"), 16384)?.unwrap_or_default();
        let signature = match record["cache_signature"].as_str() {
            Some(signature) if record["signature"] == playback_id(source)? => signature.to_owned(),
            _ => media_signature(source)?,
        };
        Ok(Self {
            file: folder.join(format!("subtitles-{track}.jsonl")),
            signature,
            library: true,
            legacy_lyrics: None,
        })
    }

    pub fn new(
        root: &Path,
        source: &Path,
        track: Option<usize>,
        models: &[PathBuf],
    ) -> AppResult<Self> {
        let source = source.canonicalize()?;
        let file = cache_path(root, &source, track);
        let mut digest = Sha256::new();
        update_signature(&mut digest, &source)?;
        for model in models {
            Self::hash_model(&mut digest, model)?;
        }
        Ok(Self {
            file,
            legacy_lyrics: track.is_none().then(|| {
                (
                    digest.clone(),
                    root.join("models").join("lyrics-model.json"),
                )
            }),
            signature: format!("{:x}", digest.finalize()),
            library: false,
        })
    }

    // Transfers have a verified source key before the file moves. After a
    // Finder rename, try the former location only with the current signature.
    pub(crate) fn carry_song(
        &self,
        root: &Path,
        old: &Path,
        previous: Option<Self>,
    ) -> AppResult<()> {
        if self.library || self.legacy_lyrics.is_none() || self.load()?.is_some() {
            return Ok(());
        }
        let source = previous.unwrap_or_else(|| Self {
            file: cache_path(root, old, None),
            signature: self.signature.clone(),
            library: false,
            legacy_lyrics: self.legacy_lyrics.clone(),
        });
        if let Some(doc) = source.load()? {
            let language = doc["requestedLanguage"].as_str().unwrap_or("auto");
            self.snapshot(&doc, language)?;
        }
        Ok(())
    }

    fn hash_model(digest: &mut Sha256, path: &Path) -> AppResult<()> {
        digest.update(path.as_os_str().as_encoded_bytes());
        digest.update([0]);
        if path.is_file() {
            update_signature(digest, path)?;
        }
        Ok(())
    }

    // Older audio logs hashed the binding path even when no model was bound.
    // Only consult its metadata on a cache miss. New writes use the current key.
    fn legacy_signature(&self) -> Option<String> {
        let (mut digest, config) = self.legacy_lyrics.clone()?;
        Self::hash_model(&mut digest, &config).ok()?;
        if let Some(value) = read_json_file(&config, 64 * 1024).ok().flatten() {
            if let Some(directory) = value["directory"]
                .as_str()
                .map(Path::new)
                .filter(|p| p.is_absolute())
            {
                for name in ["model.bin", "tokenizer.json", "config.json"] {
                    Self::hash_model(&mut digest, &directory.join(name)).ok()?;
                }
            }
        }
        Some(format!("{:x}", digest.finalize()))
    }

    pub fn caption(&self, index: Option<u32>) -> Self {
        match index {
            Some(index) => Self {
                file: self.file.with_file_name(format!("captions-{index}.jsonl")),
                signature: self.signature.clone(),
                library: false,
                legacy_lyrics: None,
            },
            None => self.imported(),
        }
    }

    fn imported(&self) -> Self {
        Self {
            file: self.file.with_extension("imported.jsonl"),
            signature: self.signature.clone(),
            library: false,
            legacy_lyrics: None,
        }
    }

    pub fn has_import(&self) -> bool {
        self.library && self.imported().file.is_file()
    }

    fn select_import(&self, enabled: bool) -> AppResult<()> {
        write_atomic(
            &self.file.with_extension("choice.json"),
            &serde_json::to_vec(&enabled)?,
        )
    }

    pub fn save_import(&self, data: &Value) -> AppResult<bool> {
        self.imported().snapshot(data, "auto")?;
        self.select_import(true)?;
        Ok(self.file.is_file())
    }

    // An imported subtitle must not overwrite the generated translation or
    // its retry checkpoint. Only the display choice is shared.
    pub fn for_display(&self, choice: Option<bool>) -> AppResult<Option<Value>> {
        if !self.has_import() {
            return self.load();
        }
        let selected = choice.unwrap_or_else(|| {
            read_json_file(&self.file.with_extension("choice.json"), 16)
                .ok()
                .flatten()
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        });
        let imported = self.imported();
        let (first, other) = if selected {
            (&imported, self)
        } else {
            (self, &imported)
        };
        let Some(mut data) = first.load()? else {
            return other.load();
        };
        if choice.is_some() {
            self.select_import(selected)?;
        }
        data["hasAlternate"] = json!(other.file.is_file());
        Ok(Some(data))
    }

    pub fn snapshot(&self, data: &Value, requested: &str) -> AppResult<()> {
        let mut bytes = serde_json::to_vec(&(&self.signature, requested, data))?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_LOG {
            return Err(AppError::invalid("识别结果超过缓存上限"));
        }
        write_atomic(&self.file, &bytes)?;
        if self.has_import() {
            self.select_import(false)?;
        }
        Ok(())
    }

    pub fn append(&self, update: &Translation) -> AppResult<()> {
        let mut line = serde_json::to_vec(update)?;
        line.push(b'\n');
        fs::OpenOptions::new()
            .append(true)
            .open(&self.file)?
            .write_all(&line)?;
        Ok(())
    }

    pub fn load(&self) -> AppResult<Option<Value>> {
        let meta = match fs::symlink_metadata(&self.file) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if !meta.is_file() || meta.len() > MAX_LOG {
            return Ok(None);
        }
        let bytes = fs::read(&self.file)?;
        // A process may have stopped partway through the last line.
        let mut lines = bytes
            .split_inclusive(|&b| b == b'\n')
            .filter(|line| line.ends_with(b"\n"));
        let Some(first) = lines.next() else {
            return Ok(None);
        };
        let Ok((signature, requested, mut data)) =
            serde_json::from_slice::<(String, String, Value)>(first)
        else {
            return Ok(None);
        };
        if !data["segments"].is_array()
            || (signature != self.signature
                && self.legacy_signature().as_deref() != Some(&signature))
        {
            return Ok(None);
        }
        for line in lines {
            if let Ok(update) = serde_json::from_slice(line) {
                apply(&mut data, update);
            }
        }
        data["requestedLanguage"] = json!(requested);
        data["partial"] = json!(
            (data["imported"] != true || data["version"] == 3)
                && data["segments"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["translationStatus"] != "translated")
        );
        Ok(Some(data))
    }
}

pub fn clear(root: &Path) -> AppResult<()> {
    let folder = root.join(DIRECTORY);
    if !folder.try_exists()? {
        return Ok(());
    }
    if !fs::symlink_metadata(&folder)?.is_dir() {
        return Err(AppError::invalid("缓存目录无效"));
    }
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(key) = name.to_str().and_then(|name| name.strip_suffix(".jsonl")) else {
            continue;
        };
        if key.len() == 64
            && key.bytes().all(|c| c.is_ascii_hexdigit())
            && entry.file_type()?.is_file()
        {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_positions_distinguish_same_name_and_replaced_media() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("片段 1.mp4");
        let other = root.path().join("folder/片段 1.mp4");
        fs::create_dir(other.parent().unwrap()).unwrap();
        fs::write(&source, "first").unwrap();
        fs::hard_link(&source, &other).unwrap();
        let key = playback_id(&source).unwrap();
        assert_eq!(key, playback_id(&source).unwrap());
        assert_ne!(key, playback_id(&other).unwrap());
        fs::write(&source, "replacement").unwrap();
        assert_ne!(key, playback_id(&source).unwrap());
    }

    #[test]
    fn reopen_after_interruption_recovers_only_complete_sentences() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("中文 #1.mp4");
        fs::write(&file, "video").unwrap();
        let open = || Cache::new(root.path(), &file, Some(0), &[]).unwrap();
        let cache = open();
        cache
            .snapshot(
                &json!({"language":"ja", "sourceKey":{"track":0}, "segments":[
            {"id":0,"text":"甲","words":[{"start":1}],"translationStatus":"pending"},
            {"id":1,"text":"乙","translationStatus":"pending"}]}),
                "auto",
            )
            .unwrap();
        cache
            .append(&Translation {
                id: 0,
                zh: "第一句".into(),
                translation_status: "translated".into(),
                translation_error: String::new(),
            })
            .unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&cache.file)
            .unwrap()
            .write_all(b"{\"id\":1")
            .unwrap();
        let restored = open().load().unwrap().unwrap();
        assert_eq!(restored["requestedLanguage"], "auto");
        assert_eq!(restored["sourceKey"]["track"], 0);
        assert_eq!(restored["segments"][0]["words"][0]["start"], 1);
        assert_eq!(restored["segments"][0]["zh"], "第一句");
        assert_eq!(restored["segments"][1]["translationStatus"], "pending");
        assert_eq!(restored["partial"], true);
        let other = cache.file.with_file_name("other.jsonl");
        fs::write(&other, "unrelated").unwrap();
        clear(root.path()).unwrap();
        assert!(other.exists() && file.exists());
        assert!(open().load().unwrap().is_none());
    }

    #[test]
    fn old_lyrics_survive_upgrade_without_weakening_source_checks() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("song.wav");
        let config = root.path().join("models").join("lyrics-model.json");
        fs::write(&file, "audio").unwrap();
        let open = |paths: &[PathBuf]| Cache::new(root.path(), &file, None, paths).unwrap();
        let data = json!({"segments":[{"id":0,"zh":"歌词","translationStatus":"translated"}]});
        let mut old = vec![config.clone()];
        open(&old).snapshot(&data, "auto").unwrap();
        assert_eq!(
            open(&[]).load().unwrap().unwrap()["segments"],
            data["segments"]
        );
        fs::create_dir(config.parent().unwrap()).unwrap();
        fs::write(
            &config,
            json!({"directory":root.path(),"language":"ja"}).to_string(),
        )
        .unwrap();
        for name in ["model.bin", "tokenizer.json", "config.json"] {
            let path = root.path().join(name);
            fs::write(&path, "test").unwrap();
            old.push(path);
        }
        open(&old).snapshot(&data, "auto").unwrap();
        assert_eq!(
            open(&[]).load().unwrap().unwrap()["segments"],
            data["segments"]
        );
        open(&[]).snapshot(&data, "auto").unwrap();
        fs::write(&config, "null").unwrap();
        assert!(open(&[]).load().unwrap().is_some());
        fs::write(&file, "replacement").unwrap();
        assert!(open(&[]).load().unwrap().is_none());
    }

    #[test]
    fn source_changes_model_changes_and_other_tracks_do_not_match() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("song.mkv");
        let model = root.path().join("model.bin");
        fs::write(&file, "A").unwrap();
        fs::write(&model, "model").unwrap();
        let open = |path: &Path, track| {
            Cache::new(root.path(), path, track, std::slice::from_ref(&model)).unwrap()
        };
        let cache = open(&file, Some(1));
        cache
            .snapshot(
                &json!({"segments":[{"id":0,"translationStatus":"translated"}]}),
                "zh",
            )
            .unwrap();
        assert_eq!(
            open(&file, Some(1)).load().unwrap().unwrap()["partial"],
            false
        );
        assert!(open(&file, Some(0)).load().unwrap().is_none());
        assert!(open(&file, None).load().unwrap().is_none());
        let other = root.path().join("other/song.mkv");
        fs::create_dir(other.parent().unwrap()).unwrap();
        fs::hard_link(&file, &other).unwrap();
        assert!(open(&other, Some(1)).load().unwrap().is_none());
        fs::write(&model, "different model").unwrap();
        assert!(open(&file, Some(1)).load().unwrap().is_none());
        open(&file, Some(1))
            .snapshot(&json!({"segments":[]}), "auto")
            .unwrap();
        fs::write(&file, "new contents").unwrap();
        assert!(open(&file, Some(1)).load().unwrap().is_none());
    }
}
