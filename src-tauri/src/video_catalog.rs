//! Public library index. Cached entries are for display only. Mutations and
//! duplicate matches always reopen the item and check the current signature.
use super::*;
use std::collections::HashMap;
use std::io::Read;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Organization {
    folder: String,
    favorite: bool,
    tags: Vec<String>,
    kind: String,
}

type Stamp = Option<(SystemTime, u64)>;
fn stamp(path: &Path) -> Stamp {
    let m = path.symlink_metadata().ok()?;
    Some((m.modified().ok()?, m.len()))
}

#[derive(Default)]
struct Entry {
    checked: Option<std::time::Instant>,
    stamps: [Stamp; 5],
    row: Option<Value>,
}
#[derive(Default)]
struct Index {
    stamp: Stamp,
    entries: HashMap<String, Entry>,
}
static INDEX: OnceLock<Mutex<HashMap<PathBuf, Index>>> = OnceLock::new();

pub(super) fn invalidate(folder: &Path) {
    let Some(indexes) = INDEX.get() else { return };
    if let (Some(root), Some(id)) = (folder.parent(), folder.file_name().and_then(|s| s.to_str())) {
        if let Some(index) = indexes.lock().unwrap().get_mut(root) {
            index.entries.insert(id.to_owned(), Entry::default());
        }
    }
}

fn stamps(folder: &Path, row: Option<&Value>) -> [Stamp; 5] {
    let source = folder.join("source");
    [
        stamp(folder),
        stamp(&folder.join("video.json")),
        stamp(&source),
        stamp(&folder.join("position.json")),
        row.filter(|_| directory(&source))
            .and_then(|r| r["path"].as_str())
            .and_then(|p| stamp(Path::new(p))),
    ]
}
fn manifest(folder: &Path) -> AppResult<Record> {
    let data = read_json_file(&folder.join("video.json"), 16384)?
        .ok_or_else(|| AppError::not_found("找不到记录"))?;
    let record: Record = serde_json::from_value(data)?;
    if !valid_name(&record.name) {
        return Err(AppError::invalid("文件名无效"));
    }
    Ok(record)
}
fn row(root: &Path, id: &str) -> Option<Value> {
    if let Ok(item) = Item::open_record(root, id, true) {
        return Some(item.info());
    }
    let folder = root.join(id);
    let r = manifest(&folder).ok()?;
    Some(
        json!({"id":id,"missing":true,"name":r.title.as_ref().unwrap_or(&r.name),"filename":r.name,
        "path":folder.join("source").join(&r.name),"fileSignature":r.signature,"duration":r.duration,
        "bytes":0,"updated":r.updated,"organization":r.organization,"deletedAt":r.deleted_at}),
    )
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// Reserve a new name first, including on exFAT where hard links are
// unavailable. No unrelated target is replaced on a name conflict.
fn move_new(from: &Path, to: &Path) -> AppResult<()> {
    let reserved = fs::File::create_new(to).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            AppError::invalid("文件名已占用")
        } else {
            e.into()
        }
    })?;
    drop(reserved);
    if let Err(e) = fs::rename(from, to) {
        let _ = fs::remove_file(to);
        return Err(e.into());
    }
    Ok(())
}

impl Roots {
    pub fn catalog(&self, force: bool) -> AppResult<Vec<Value>> {
        let mut indexes = INDEX.get_or_init(Default::default).lock().unwrap();
        indexes.retain(|k, _| self.0.contains(k));
        let mut rows = vec![];
        for root in &self.0 {
            let index = indexes.entry(root.clone()).or_default();
            if !directory(root) {
                for entry in index.entries.values() {
                    if let Some(mut old) = entry.row.clone() {
                        old["missing"] = json!(true);
                        old["offline"] = json!(true);
                        rows.push(old)
                    }
                }
                index.stamp = None;
                for entry in index.entries.values_mut() {
                    entry.checked = None;
                }
                continue;
            }
            let current = stamp(root);
            if force || current.is_none() || current != index.stamp {
                let mut next = HashMap::new();
                for entry in fs::read_dir(root)? {
                    let id = entry?.file_name().to_string_lossy().into_owned();
                    if valid_job_id(&id) {
                        let cache = index.entries.remove(&id).unwrap_or_default();
                        next.insert(id, cache);
                    }
                }
                index.entries = next;
                index.stamp = current;
            }
            // Coalesce bursts of queue updates and focus events. Writes
            // invalidate the individual UUID immediately. Slow removable
            // volumes need no per-file stats for these repeated requests.
            for (id, entry) in &mut index.entries {
                if !force && entry.checked.is_some_and(|t| t.elapsed().as_secs() < 2) {
                    if let Some(r) = &entry.row {
                        rows.push(r.clone())
                    }
                    continue;
                }
                entry.checked = Some(std::time::Instant::now());
                let folder = root.join(id);
                if !directory(&folder) {
                    *entry = Entry::default();
                    continue;
                }
                let state = stamps(&folder, entry.row.as_ref());
                if force || state != entry.stamps || state[0].is_none() {
                    entry.row = row(root, id);
                    entry.stamps = stamps(&folder, entry.row.as_ref());
                }
                if let Some(r) = &entry.row {
                    rows.push(r.clone())
                }
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r["updated"].as_u64()));
        Ok(rows)
    }

    pub fn duplicate(
        &self,
        path: &Path,
        report: &mut dyn FnMut(u64, u64) -> AppResult<()>,
    ) -> AppResult<Option<Item>> {
        let real = path.canonicalize()?;
        if !regular(path)
            || self
                .0
                .iter()
                .any(|root| root.canonicalize().is_ok_and(|r| real.starts_with(r)))
        {
            return Ok(None);
        }
        let len = path.metadata()?.len();
        let mut sample = None;
        for row in self.catalog(false)? {
            if row["deletedAt"] != 0 || row["mediaBytes"] != len {
                continue;
            }
            let Ok(item) = self.open(row["id"].as_str().unwrap_or("")) else {
                continue;
            };
            if sample.is_none() {
                sample = Some(media_sample(path)?)
            }
            if media_sample(&item.path).ok() != sample {
                continue;
            }
            if Handle::from_path(path)? == Handle::from_path(&item.path)? {
                return Ok(Some(item));
            }
            let (mut a, mut b) = (fs::File::open(path)?, fs::File::open(&item.path)?);
            let (mut x, mut y) = (vec![0; 1048576], vec![0; 1048576]);
            let mut offset = 0;
            while offset < len {
                let n = (len - offset).min(x.len() as u64) as usize;
                a.read_exact(&mut x[..n])?;
                b.read_exact(&mut y[..n])?;
                if x[..n] != y[..n] {
                    break;
                }
                offset += n as u64;
                report(offset, len)?;
            }
            if offset == len {
                return Ok(Some(item));
            }
        }
        Ok(None)
    }

    pub fn record_path(&self, id: &str) -> AppResult<PathBuf> {
        let folder = self.record_folder(id)?;
        Ok(folder.join("source").join(manifest(&folder)?.name))
    }
    fn record_folder(&self, id: &str) -> AppResult<PathBuf> {
        if valid_job_id(id) {
            for root in &self.0 {
                if directory(root) && directory(&root.join(id)) {
                    return Ok(root.join(id));
                }
            }
        }
        Err(AppError::not_found("未找到视频库记录"))
    }

    pub fn change(&self, id: &str, signature: &str, change: &Value) -> AppResult<()> {
        static LOCK: Mutex<()> = Mutex::new(());
        let _guard = LOCK.lock().unwrap();
        let folder = self.record_folder(id)?;
        let source = folder.join("source");
        let mut r = manifest(&folder)?;
        let old = source.join(&r.name);
        let action = change["action"].as_str().unwrap_or_default();
        if action == "repair" && r.signature == signature && !source.try_exists()? {
            fs::create_dir(&source)?
        }
        if signature != r.signature || !directory(&source) {
            return Err(AppError::invalid("原片目录或记录已变化"));
        }
        let save = |r: &Record| -> AppResult<()> {
            let data = serde_json::to_vec(r)?;
            if data.len() > 16384 {
                return Err(AppError::invalid("分类信息过长"));
            }
            write_atomic(&folder.join("video.json"), &data)?;
            invalidate(&folder);
            Ok(())
        };
        if action == "repair" && !old.try_exists()? && old.symlink_metadata().is_err() {
            let input = Path::new(change["path"].as_str().unwrap_or(""));
            if !regular(input)
                || !input
                    .extension()
                    .zip(old.extension())
                    .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
            {
                return Err(AppError::invalid("请选择同格式原片"));
            }
            let verify = |path: &Path| -> AppResult<()> {
                let same =
                    playback_id_at(&source.canonicalize()?.join(&r.name), path)? == signature;
                if !same
                    && (r.sample.is_none()
                        || r.source_len == 0
                        || path.metadata()?.len() != r.source_len
                        || r.cache_signature.is_none())
                    || r.sample.is_some() && Some(media_sample(path)?) != r.sample
                {
                    return Err(AppError::invalid("文件与原片特征不一致"));
                }
                Ok(())
            };
            verify(input)?;
            let temp = tempfile::tempdir_in(&folder)?;
            let copy = temp.path().join("repair");
            copy_reporting(input, &copy, false, &mut |_, _| Ok(()))?;
            verify(&copy)?;
            move_new(&copy, &old)?;
            r.history_key.get_or_insert(r.signature.clone());
            let result = playback_id(&old).and_then(|sig| {
                r.signature = sig;
                save(&r)
            });
            if result.is_err() {
                let _ = fs::rename(&old, &copy);
            }
            return result;
        }
        if action == "restore" && r.deleted_at != 0 {
            r.deleted_at = 0;
            return save(&r);
        }
        if action == "trash" && r.deleted_at == 0 {
            r.deleted_at = now();
            return save(&r);
        }
        // A manual purge may forget orphaned sidecars, but never delete
        // replacement media, or forget an offline folder during auto-cleanup.
        if action == "purge"
            && r.deleted_at != 0
            && change.get("days").is_none()
            && !old.try_exists()?
            && old.symlink_metadata().is_err()
            && fs::read_dir(&source)?.next().is_none()
        {
            for file in sidecars(&folder)? {
                fs::remove_file(file)?
            }
            let _ = fs::remove_dir(&source);
            let _ = fs::remove_dir(&folder);
            invalidate(&folder);
            return Ok(());
        }
        let item = Item::open_record(folder.parent().unwrap(), id, true)?;
        if item.record.signature != signature {
            return Err(AppError::invalid("文件已变化，请刷新"));
        }
        if action == "purge" && r.deleted_at != 0 {
            if r.sample.is_some() && r.sample != Some(media_sample(&item.path)?) {
                return Err(AppError::invalid("回收站文件已变更，未删除"));
            }
            if let Some(value) = change.get("days") {
                let days = value
                    .as_u64()
                    .ok_or_else(|| AppError::invalid("清理期限无效"))?;
                if !matches!(days, 7 | 30 | 90)
                    || now().saturating_sub(r.deleted_at) < days * 86400000
                {
                    return Err(AppError::invalid("未达到清理期限"));
                }
            }
            return item.delete(signature);
        }
        if action != "edit" || r.deleted_at != 0 {
            return Err(AppError::invalid("此操作不可用"));
        }
        let org: Organization = serde_json::from_value(change["organization"].clone())?;
        if !matches!(org.kind.as_str(), "" | "movie" | "series")
            || org.folder.len() > 240
            || org.tags.len() > 32
            || org.tags.iter().any(|s| s.len() > 96)
        {
            return Err(AppError::invalid("请检查分类或标签长度"));
        }
        r.organization = org;
        let stem = change["stem"].as_str().unwrap_or("").trim();
        let name = format!("{}.{}", stem, old.extension().unwrap().to_string_lossy());
        if name == r.name {
            return save(&r);
        }
        let base = stem
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        if stem.is_empty()
            || stem.ends_with('.')
            || name.len() > 255
            || !valid_name(&name)
            || stem
                .chars()
                .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
            || matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (base.starts_with("COM") || base.starts_with("LPT"))
                && base.len() == 4
                && base.as_bytes()[3].is_ascii_digit()
        {
            return Err(AppError::invalid("文件名不合法或过长"));
        }
        let target = source.join(&name);
        let case_only = r.name.to_lowercase() == name.to_lowercase()
            && regular(&target)
            && same_file::is_same_file(&old, &target)?
            && !fs::read_dir(&source)?
                .any(|e| e.is_ok_and(|e| e.file_name() == std::ffi::OsStr::new(&name)));
        if case_only {
            fs::rename(&old, &target)?
        } else {
            move_new(&old, &target)?
        }
        r.name = name;
        r.title = None;
        r.history_key.get_or_insert(r.signature.clone());
        let result = playback_id(&target).and_then(|sig| {
            r.signature = sig;
            save(&r)
        });
        if result.is_err() {
            if case_only {
                let _ = fs::rename(&target, &old);
            } else {
                let _ = move_new(&target, &old);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_repair_trash_and_guarded_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("app"), dir.path().join("runtime"));
        let roots = Roots::load(&paths).unwrap();
        let original = dir.path().join("first.mp4");
        fs::write(&original, b"movie").unwrap();
        let mut item = roots.stage(&paths, &original).unwrap();
        let info = item.commit(None, 0, 20.).unwrap();
        let id = info["id"].as_str().unwrap();
        let old = info["fileSignature"].as_str().unwrap();
        let edit = json!({"action":"edit","stem":"第二集","organization":{"favorite":true,"folder":"周末","kind":"series","tags":["旅行"]}});
        let occupied = item.path.with_file_name("第二集.mp4");
        fs::write(&occupied, b"other").unwrap();
        assert!(roots.change(id, old, &edit).is_err());
        assert!(item.path.exists());
        fs::remove_file(&occupied).unwrap();
        roots.change(id, old, &edit).unwrap();
        let cached = roots.catalog(false).unwrap().pop().unwrap();
        assert_eq!(cached["positionKey"], old);
        assert_eq!(cached["organization"]["favorite"], true);
        assert!(occupied.exists() && !item.path.exists());
        fs::rename(&occupied, &original).unwrap();
        assert_eq!(roots.catalog(true).unwrap()[0]["missing"], true);
        let sig = cached["fileSignature"].as_str().unwrap();
        let wrong = dir.path().join("wrong.mp4");
        fs::write(&wrong, b"other").unwrap();
        assert!(roots
            .change(id, sig, &json!({"action":"repair","path":wrong}))
            .is_err());
        roots
            .change(id, sig, &json!({"action":"repair","path":original}))
            .unwrap();
        assert!(original.exists() && occupied.exists());
        let current = roots.open(id).unwrap().record.signature;
        let change = |action: &str| roots.change(id, &current, &json!({"action":action}));
        assert!(change("purge").is_err());
        change("trash").unwrap();
        assert!(roots.open(id).is_err());
        assert!(roots
            .change(id, &current, &json!({"action":"purge","days":-1}))
            .is_err());
        assert!(roots.entries().unwrap().is_empty());
        assert!(roots
            .change(id, &current, &json!({"action":"purge","days":7}))
            .is_err());
        change("restore").unwrap();
        assert!(roots.open(id).is_ok());
        change("trash").unwrap();
        change("purge").unwrap();
        assert!(!occupied.exists() && original.exists());
    }
    #[test]
    fn sampled_collision_is_not_a_duplicate() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("app"), dir.path().join("runtime"));
        let roots = Roots::load(&paths).unwrap();
        let file = dir.path().join("x.mkv");
        let mut bytes = vec![0; 65536];
        fs::write(&file, &bytes).unwrap();
        let mut item = roots.stage(&paths, &file).unwrap();
        item.commit(None, 0, 1.).unwrap();
        fs::write(&file, &bytes).unwrap();
        assert!(roots
            .duplicate(&file, &mut |_, _| Ok(()))
            .unwrap()
            .is_some());
        bytes[9000] = 1;
        fs::write(&file, &bytes).unwrap();
        assert_eq!(
            media_sample(&file).unwrap(),
            media_sample(&item.path).unwrap()
        );
        assert!(roots
            .duplicate(&file, &mut |_, _| Ok(()))
            .unwrap()
            .is_none());
        let target = dir.path().join("partial");
        assert!(
            copy_reporting(&file, &target, false, &mut |_, _| Err(AppError::busy(
                "stop"
            )))
            .is_err()
        );
        assert!(file.exists());
    }
}
