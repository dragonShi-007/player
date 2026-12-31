//! Explicit, password-authorized exit from the vault. The ordinary library
//! cannot list the new UUID until its manifest has been committed.
use super::*;
use crate::paths::AppPaths;

pub struct Restore {
    movie: Movie,
    directory: tempfile::TempDir,
    manifest: Value,
    edits: Value,
}

fn checked_write(dir: &Path, name: &str, bytes: &[u8]) -> AppResult<()> {
    let path = dir.join(name);
    create(&path, bytes)?;
    if digest(&read(&path, MAX_RECORD)?) != digest(bytes) {
        return Err(damaged());
    }
    Ok(())
}

impl Movie {
    pub fn prepare_restore(
        self,
        paths: &AppPaths,
        key: &Key,
        progress: impl Fn(u32) -> AppResult<()>,
    ) -> AppResult<Restore> {
        progress(0)?;
        let roots = Roots::load(paths)?;
        let dest = roots.destination();
        if dest == paths.videos() {
            fs::create_dir_all(dest)?;
        }
        if !dest.symlink_metadata().is_ok_and(|s| s.is_dir())
            || dest
                .canonicalize()?
                .starts_with(self.dir.parent().ok_or_else(damaged)?.canonicalize()?)
        {
            return Err(AppError::invalid(
                "普通视频库目录不可用，请检查外接磁盘和目录设置",
            ));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let directory = tempfile::Builder::new()
            .prefix(&id)
            .rand_bytes(0)
            .tempdir_in(dest)?;
        let folder = directory.path();
        let source = folder.join("source");
        fs::create_dir(&source)?;
        let mut manifest = json!({});
        let mut edits = Value::Null;
        let mut signature = None;
        let mut companions = self
            .additions(key)?
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()?;
        let mut history = Vec::new();
        for (slot, name) in self.meta.files.iter().enumerate() {
            progress(0)?;
            let bytes = self.record(key, slot)?;
            match name.as_str() {
                "video.json" => manifest = serde_json::from_slice(&bytes)?,
                "edits" => edits = serde_json::from_slice(&bytes)?,
                "position.json" => (), // Use the most recent encrypted position.
                "external" | "companions.json" => {
                    companions.extend(serde_json::from_slice::<Vec<Value>>(&bytes)?)
                }
                _ if name.starts_with("internal-") => {
                    companions.push(serde_json::from_slice(&bytes)?)
                }
                _ if name.starts_with("history-") => history.push((slot, name)),
                _ if video_library::owned_sidecar(name) && !name.ends_with(".mp4") => {
                    if name.ends_with(".jsonl") && signature.is_none() {
                        let line = bytes.split(|&b| b == b'\n').next().ok_or_else(damaged)?;
                        signature = serde_json::from_slice::<Value>(line)?[0]
                            .as_str()
                            .map(str::to_owned);
                    } else if name.starts_with("embedded") && signature.is_none() {
                        signature = serde_json::from_slice::<Value>(&bytes)?["signature"]
                            .as_str()
                            .map(str::to_owned);
                    }
                    checked_write(folder, name, &bytes)?;
                }
                _ => return Err(damaged()),
            }
        }
        for (slot, name) in history {
            let track = name
                .strip_prefix("history-")
                .and_then(|s| s.strip_suffix(".jsonl"))
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or_else(damaged)?;
            let data = self.record(key, slot)?;
            let mut lines = data.split(|&b| b == b'\n');
            let (_, _, mut doc): (String, String, Value) =
                serde_json::from_slice(lines.next().ok_or_else(damaged)?)?;
            for line in lines.filter(|l| !l.is_empty()) {
                crate::transcript_cache::apply(&mut doc, serde_json::from_slice(line)?);
            }
            companions.push(json!({"name":format!("历史字幕 · 音轨 {}",track+1),"text":serde_json::to_string(&doc)?}));
        }
        if !companions.is_empty() {
            checked_write(folder, "companions.json", &serde_json::to_vec(&companions)?)?;
        }
        checked_write(
            folder,
            "position.json",
            &serde_json::to_vec(&self.position(key)?)?,
        )?;
        let mut name = PathBuf::from(&self.meta.title);
        name.set_extension(&self.meta.extension);
        let name = name
            .to_str()
            .filter(|s| video_library::valid_name(s))
            .ok_or_else(damaged)?;
        let path = source.join(name);
        let mut output = File::create_new(&path)?;
        let mut input = File::open(self.dir.join("stream"))?;
        let len = self.meta.len;
        let count = len.div_ceil(BLOCK);
        let mut expected = Sha256::new();
        for block in 0..count {
            let mut bytes = Self::read_block(&mut input, len, block)?;
            self.decrypt_block(block, &mut bytes)?;
            expected.update(&bytes[..]);
            output.write_all(&bytes)?;
            let percent = ((block + 1) * 75 / count) as u32;
            progress(percent)?;
        }
        output.sync_all()?;
        drop(output);
        let mut saved = File::open(&path)?;
        let mut actual = Sha256::new();
        let mut buffer = Zeroizing::new(vec![0u8; BLOCK as usize]);
        for block in 0..count {
            let size = (len - block * BLOCK).min(BLOCK) as usize;
            saved.read_exact(&mut buffer[..size])?;
            actual.update(&buffer[..size]);
            progress(75 + ((block + 1) * 24 / count) as u32)?;
        }
        if saved.metadata()?.len() != len || actual.finalize() != expected.finalize() {
            return Err(damaged());
        }
        sync_directory(&source)?;
        let manifest = json!({
            "name": name, "title": self.meta.title, "signature": playback_id(&path)?,
            "organization":manifest["organization"].as_object().cloned().unwrap_or_default(), "source_len":path.metadata()?.len(),
            "cache_signature": manifest["cache_signature"].as_str().or(signature.as_deref()),
            "track": self.meta.track, "converted": self.meta.converted_seconds.is_some() || manifest["converted"] == true,
            "duration": self.meta.converted_seconds.or(manifest["duration"].as_f64()).unwrap_or_default(),
            "updated": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64
        });
        Ok(Restore {
            movie: self,
            directory,
            manifest,
            edits,
        })
    }
}

impl Restore {
    // The native UI has no WebView localStorage. Preserve the old editor's
    // records before committing the public copy and deleting the vault entry.
    pub fn preserve_edits(&self) -> AppResult<()> {
        if self.edits.as_object().is_some_and(|obj| !obj.is_empty()) {
            checked_write(self.directory.path(), "legacy-edits.json", &serde_json::to_vec(&self.edits)?)?;
        }
        Ok(())
    }

    // The caller holds the live session lock for this short publication step.
    pub fn publish(self) -> AppResult<Value> {
        let folder = self.directory.path();
        let root = folder.parent().ok_or_else(damaged)?;
        let id = folder
            .file_name()
            .and_then(|x| x.to_str())
            .ok_or_else(damaged)?;
        crate::store::write_atomic(
            &folder.join("video.json"),
            &serde_json::to_vec(&self.manifest)?,
        )?;
        sync_directory(folder)?;
        sync_directory(root)?;
        let info = Item::open(root, id)?.info();
        let _ = self.directory.keep();
        let removed = self.movie.delete().is_ok();
        Ok(json!({"item":info, "edits":self.edits, "removed":removed}))
    }
}
