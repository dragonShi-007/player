//! Move an entire locked vault. Paths originate in the native folder picker.
//! The old tree is authoritative until the local location record is replaced.
use super::*;
use std::{collections::BTreeMap, io::ErrorKind, time::SystemTime};

const CONFIG: &str = "private-location.json";
const MARKER: &str = ".vault-id";
const DIRECTORY: &str = "DaoWave Private";

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Location {
    path: PathBuf,
    id: String,
}

fn config(paths: &AppPaths) -> AppResult<Option<Location>> {
    let path = paths.data.join(CONFIG);
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        other => {
            other?;
        }
    }
    let location: Location = serde_json::from_slice(&read(&path, 128 * 1024)?)
        .map_err(|_| AppError::invalid("隐私库位置记录损坏，请恢复备份"))?;
    if !location.path.is_absolute() || !valid_job_id(&location.id) {
        return Err(damaged());
    }
    Ok(Some(location))
}

fn offline() -> AppError {
    AppError::unavailable(
        "隐私库未连接或标识不匹配。请接入原硬盘，路径变化时在设置 → 存储中重新定位。",
    )
}

fn matches_location(path: &Path, id: &str) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
        && path
            .join("key")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
        && read(&path.join(MARKER), 64).is_ok_and(|v| v == id.as_bytes())
}

pub fn current(paths: &AppPaths) -> AppResult<PathBuf> {
    match config(paths)? {
        None => Ok(root(paths)),
        Some(loc) if matches_location(&loc.path, &loc.id) => Ok(loc.path),
        Some(_) => Err(offline()),
    }
}

pub fn status(paths: &AppPaths) -> AppResult<Value> {
    let saved = config(paths)?;
    let path = saved
        .as_ref()
        .map(|l| l.path.clone())
        .unwrap_or_else(|| root(paths));
    let online = saved
        .as_ref()
        .is_none_or(|l| matches_location(&path, &l.id));
    let exists = saved.is_some() || initialized(&path)?;
    Ok(
        json!({"path":path, "custom":path != root(paths), "online":online, "exists":exists,
        "bytes": if online && exists {Some(usage(&path)?)} else {None}}),
    )
}

// Logical file sizes only. Never follow links into unrelated folders.
pub fn usage(path: &Path) -> AppResult<u64> {
    let mut total = 0u64;
    let mut stack = vec![path.to_owned()];
    while let Some(dir) = stack.pop() {
        if !dir.symlink_metadata()?.is_dir() {
            return Err(damaged());
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                total = total.saturating_add(entry.metadata()?.len());
            }
        }
    }
    Ok(total)
}

fn conflict() -> AppError {
    AppError::invalid("隐私库中存在链接、未完成的导入或未知文件。请检查后再迁移，原库未删除。")
}

// Only known vault files may be copied or retired. Finder/Explorer metadata
// can be created while a folder is open and is never ours to remove.
type Files = BTreeMap<PathBuf, (u64, SystemTime)>;
fn inventory(base: &Path) -> AppResult<Files> {
    let mut files = Files::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(parent) = stack.pop() {
        for entry in fs::read_dir(base.join(&parent))? {
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|_| conflict())?;
            let rel = parent.join(&name);
            let meta = entry.path().symlink_metadata()?;
            if parent.as_os_str().is_empty() && valid_job_id(&name) && meta.is_dir() {
                stack.push(rel);
                continue;
            }
            if !meta.is_file() {
                return Err(conflict());
            }
            if matches!(name.as_str(), ".DS_Store" | "Thumbs.db" | "desktop.ini")
                || name.starts_with("._")
            {
                continue;
            }
            let known = if parent.as_os_str().is_empty() {
                matches!(name.as_str(), "key" | MARKER)
            } else {
                matches!(name.as_str(), "stream" | "index" | "extra" | "progress")
                    || name.bytes().all(|c| c.is_ascii_digit())
            };
            if !known || linked(&entry.path())? {
                return Err(conflict());
            }
            files.insert(rel, (meta.len(), meta.modified()?));
        }
    }
    if !files.contains_key(Path::new("key")) {
        return Err(damaged());
    }
    Ok(files)
}

fn changed() -> AppError {
    AppError::busy("迁移期间文件发生变化或校验不一致，已停止迁移")
}

fn copy_checked(
    from: &Path,
    to: &Path,
    files: &Files,
    mut progress: impl FnMut(u32) -> AppResult<()>,
) -> AppResult<()> {
    let total = files.values().map(|(n, _)| *n as u128).sum::<u128>().max(1) * 2;
    let mut done = 0u128;
    let mut last = 0;
    let mut buf = vec![0; 1024 * 1024];
    let mut hashes = BTreeMap::new();
    let mut written = Files::new();
    // Complete all writes before reading back; never unpack a video or subtitle.
    for copying in [true, false] {
        for (rel, (length, _)) in files {
            let path = to.join(rel);
            let mut input = File::open(if copying {
                from.join(rel)
            } else {
                path.clone()
            })?;
            let mut output = if copying {
                let dir = path.parent().unwrap();
                if !dir.exists() {
                    fs::create_dir(dir)?;
                }
                Some(File::create_new(&path)?)
            } else {
                None
            };
            let mut hash = Sha256::new();
            let mut size = 0;
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                size += n as u64;
                if size > *length {
                    return Err(changed());
                }
                hash.update(&buf[..n]);
                if let Some(out) = &mut output {
                    out.write_all(&buf[..n])?;
                }
                done += n as u128;
                let percent = (done * 99 / total) as u32;
                if percent != last {
                    progress(percent)?;
                    last = percent;
                }
            }
            if size != *length {
                return Err(changed());
            }
            let digest = hash.finalize();
            if let Some(out) = output {
                out.sync_all()?;
                drop(out);
                written.insert(rel.clone(), (*length, path.symlink_metadata()?.modified()?));
                hashes.insert(rel, digest);
            } else if hashes.get(rel) != Some(&digest) {
                return Err(changed());
            }
        }
    }
    if inventory(to)? != written {
        return Err(changed());
    }
    for entry in fs::read_dir(to)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            sync_directory(&entry.path())?;
        }
    }
    Ok(())
}

// Never recursively delete a user-selected directory. Leave unfamiliar files
// and all of their containing folders in place.
fn retire(from: &Path, files: &Files) -> AppResult<()> {
    if inventory(from)? != *files {
        return Err(changed());
    }
    let mut dirs = std::collections::BTreeSet::new();
    for rel in files.keys() {
        if rel == Path::new("key") || rel == Path::new(MARKER) {
            continue;
        }
        fs::remove_file(from.join(rel))?;
        dirs.insert(from.join(rel.parent().unwrap()));
    }
    for dir in dirs {
        let _ = fs::remove_dir(dir);
    }
    if files.contains_key(Path::new(MARKER)) {
        fs::remove_file(from.join(MARKER))?;
    }
    fs::remove_file(from.join("key"))?;
    if let Err(e) = fs::remove_dir(from) {
        // Finder and Explorer leave metadata even when all vault files are
        // gone. Preserve it, and free the original name for a future return.
        if e.kind() != ErrorKind::DirectoryNotEmpty {
            return Err(e.into());
        }
        let leftover = format!(".daowave-metadata-{}", uuid::Uuid::new_v4());
        fs::rename(from, from.with_file_name(leftover))?;
    }
    Ok(())
}

fn publish(paths: &AppPaths, loc: &Location) -> AppResult<()> {
    if !matches_location(&loc.path, &loc.id) {
        return Err(offline());
    }
    crate::store::write_atomic(&paths.data.join(CONFIG), &serde_json::to_vec(loc)?)?;
    Ok(())
}

pub fn reconnect(paths: &AppPaths, picked: PathBuf, password: Zeroizing<String>) -> AppResult<()> {
    let mut loc = config(paths)?.ok_or_else(offline)?;
    if matches_location(&loc.path, &loc.id) {
        return Err(AppError::invalid("原隐私库已连接，请刷新"));
    }
    if !matches_location(&picked, &loc.id) {
        return Err(offline());
    }
    authenticate(&picked, password, false)?;
    loc.path = picked;
    publish(paths, &loc)?;
    sync_directory(&paths.data)
}

// true means all old encrypted files were retired. After a successful switch,
// a clean-up failure must never be reported as a failed/rolled-back move.
pub fn relocate(
    paths: &AppPaths,
    picked: Option<PathBuf>,
    password: Zeroizing<String>,
    setup: bool,
    progress: impl FnMut(u32) -> AppResult<()>,
) -> AppResult<bool> {
    let source = current(paths)?;
    let target = match picked {
        Some(base) => {
            if !base.is_absolute() || !base.symlink_metadata()?.is_dir() {
                return Err(offline());
            }
            let canonical = base.canonicalize()?;
            if canonical.starts_with(paths.data.canonicalize()?)
                || source
                    .canonicalize()
                    .is_ok_and(|src| canonical.starts_with(src))
                || Roots::load(paths)?
                    .directories()
                    .iter()
                    .any(|p| p.canonicalize().is_ok_and(|v| canonical.starts_with(v)))
            {
                return Err(AppError::invalid(
                    "请在应用数据、视频库和原隐私库之外选择目录",
                ));
            }
            base.join(DIRECTORY)
        }
        None => root(paths),
    };
    if source == target || target.symlink_metadata().is_ok() {
        return Err(AppError::invalid(
            "目标目录已存在，请选择其他上级目录。不会覆盖或合并已有文件。",
        ));
    }
    if initialized(&source)? == setup {
        return Err(changed());
    }
    let parent = target.parent().ok_or_else(offline)?;
    let stage = tempfile::Builder::new()
        .prefix(".daowave-move-")
        .tempdir_in(parent)?;
    let dir = stage.path();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    let mut original = None;
    let stamp = if setup {
        authenticate(dir, password, true)?.1
    } else {
        let stamp = authenticate(&source, password, false)?.1;
        let files = inventory(&source)?;
        copy_checked(&source, dir, &files, progress)?;
        if inventory(&source)? != files || current(paths)? != source {
            return Err(changed());
        }
        original = Some(files);
        stamp
    };
    if digest(&read(&dir.join("key"), 128)?) != stamp {
        return Err(changed());
    }
    let loc = Location {
        path: target,
        id: uuid::Uuid::new_v4().to_string(),
    };
    if dir.join(MARKER).try_exists()? {
        fs::remove_file(dir.join(MARKER))?;
    }
    create(&dir.join(MARKER), loc.id.as_bytes())?;
    sync_directory(dir)?;
    if loc.path.symlink_metadata().is_ok() {
        return Err(changed());
    }
    let verified = inventory(dir)?;
    fs::rename(dir, &loc.path)?;
    let _ = stage.keep();
    sync_directory(loc.path.parent().unwrap())?;
    if inventory(&loc.path)? != verified {
        return Err(changed());
    }
    publish(paths, &loc)?;
    if sync_directory(&paths.data).is_err() || current(paths).as_ref().ok() != Some(&loc.path) {
        return Ok(false);
    }
    Ok(original.is_none_or(|files| retire(&source, &files).is_ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password() -> Zeroizing<String> {
        Zeroizing::new("test password 123".into())
    }

    fn fixture() -> (tempfile::TempDir, AppPaths, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("data"), dir.path().join("runtime"));
        let disk = dir.path().join("移动硬盘 A");
        fs::create_dir(&disk).unwrap();
        fs::create_dir(&paths.data).unwrap();
        (dir, paths, disk)
    }

    #[test]
    fn migrate_ciphertext_reconnect_after_drive_change_and_restore_default() {
        let (dir, paths, disk) = fixture();
        let original = root(&paths);
        let (key, stamp) = authenticate(&original, password(), true).unwrap();
        let movie = dir.path().join("旅行.mp4");
        let plain = vec![73; 2 * BLOCK as usize + 43];
        fs::write(&movie, &plain).unwrap();
        let subtitle = movie.with_extension("srt");
        let text = "1\n00:00:00,000 --> 00:00:01,000\nHello\n你好";
        fs::write(&subtitle, text).unwrap();
        let mut source = Source::new(&paths, &movie, None).unwrap();
        source.attachments = subtitles::discover(&movie).unwrap();
        source.tracks = subtitles::external_tracks(&source.attachments, None, || Ok(())).unwrap();
        let staged = stage(&original, source, &key, json!({}), None, |_| Ok(())).unwrap();
        let id = staged.movie.id.clone();
        assert!(staged.commit(&original, stamp, |_| Ok(())).unwrap());
        let saved = Movie::open(&original, &id, &key).unwrap();
        let save = saved.prepare_progress(&key, stamp, 35.5).unwrap();
        save().unwrap();
        let before: Vec<_> = inventory(&original)
            .unwrap()
            .keys()
            .map(|p| (p.clone(), fs::read(original.join(p)).unwrap()))
            .collect();
        fs::write(original.join(".DS_Store"), b"finder").unwrap();
        let mut percent = 0;
        assert!(
            relocate(&paths, Some(disk.clone()), password(), false, |n| {
                assert!(n > percent);
                percent = n;
                Ok(())
            })
            .unwrap()
        );
        assert_eq!(percent, 99);
        assert!(!original.exists());
        let target = current(&paths).unwrap();
        assert_eq!(target, disk.join(DIRECTORY));
        for (name, bytes) in &before {
            assert_eq!(&fs::read(target.join(name)).unwrap(), bytes);
        }
        assert_eq!(
            status(&paths).unwrap()["bytes"],
            before.iter().map(|(_, b)| b.len() as u64).sum::<u64>() + 36
        );
        let moved = dir.path().join("changed letter");
        let delayed = Movie::open(&target, &id, &key)
            .unwrap()
            .prepare_progress(&key, stamp, 44.)
            .unwrap();
        fs::rename(&target, &moved).unwrap();
        assert!(delayed().is_err());
        assert!(!target.exists());
        assert!(current(&paths).is_err());
        assert_eq!(status(&paths).unwrap()["online"], false);
        assert!(relocate(&paths, None, password(), false, |_| Ok(())).is_err());
        assert!(!original.exists());
        fs::create_dir(&target).unwrap();
        fs::copy(moved.join("key"), target.join("key")).unwrap();
        fs::write(target.join(MARKER), uuid::Uuid::new_v4().to_string()).unwrap();
        assert!(current(&paths).is_err());
        assert!(reconnect(&paths, target, password()).is_err());
        reconnect(&paths, moved.clone(), password()).unwrap();
        assert!(relocate(&paths, None, password(), false, |_| Ok(())).unwrap());
        assert!(!moved.exists());
        assert_eq!(current(&paths).unwrap(), original);
        let (key, _) = authenticate(&original, password(), false).unwrap();
        let saved = Movie::open(&original, &id, &key).unwrap();
        assert_eq!(saved.position(&key).unwrap(), 35.5);
        assert_eq!(saved.captions(&key).unwrap()["external"][0]["text"], text);
        let playback = reader::Playback::new(Arc::new(saved), true);
        let req = hyper::Request::get("/").body(vec![]).unwrap();
        assert_eq!(
            playback.0.request(&req, || true).unwrap().0.into_body(),
            plain
        );
    }

    #[test]
    fn failed_moves_never_overwrite_or_discard_the_original() {
        let (_dir, paths, disk) = fixture();
        let original = root(&paths);
        authenticate(&original, password(), true).unwrap();
        let before = fs::read(original.join("key")).unwrap();
        let target = disk.join(DIRECTORY);
        fs::create_dir(&target).unwrap();
        fs::write(target.join("key"), "different").unwrap();
        assert!(relocate(&paths, Some(disk.clone()), password(), false, |_| Ok(())).is_err());
        assert_eq!(fs::read(target.join("key")).unwrap(), b"different");
        fs::rename(&target, disk.join("other")).unwrap();
        assert!(relocate(
            &paths,
            Some(original.clone()),
            password(),
            false,
            |_| Ok(())
        )
        .is_err());
        assert!(relocate(
            &paths,
            Some(disk.clone()),
            Zeroizing::new("wrong password".into()),
            false,
            |_| Ok(())
        )
        .is_err());
        assert!(
            relocate(&paths, Some(disk.clone()), password(), false, |_| Err(
                locked()
            ))
            .is_err()
        );
        assert!(
            relocate(&paths, Some(disk.clone()), password(), false, |n| {
                if n < 50 {
                    let stage = fs::read_dir(&disk)?
                        .flatten()
                        .find(|e| {
                            e.file_name()
                                .to_string_lossy()
                                .starts_with(".daowave-move-")
                        })
                        .unwrap();
                    fs::write(stage.path().join("key"), b"corrupt")?;
                }
                Ok(())
            })
            .is_err()
        );
        assert!(!target.exists());
        assert_eq!(current(&paths).unwrap(), original);
        assert_eq!(fs::read(original.join("key")).unwrap(), before);
        assert!(!paths.data.join(CONFIG).exists());
    }

    #[test]
    fn fresh_custom_library_and_invalid_config_fail_closed() {
        let (_dir, paths, disk) = fixture();
        assert!(relocate(&paths, Some(disk.clone()), password(), true, |_| Ok(())).unwrap());
        assert!(!root(&paths).exists());
        let library = current(&paths).unwrap();
        assert!(authenticate(&library, password(), false).is_ok());
        fs::write(library.join("notes"), "not a vault file").unwrap();
        assert!(inventory(&library).is_err());
        fs::write(paths.data.join(CONFIG), b"invalid").unwrap();
        assert!(current(&paths).is_err());
        assert!(status(&paths).is_err());
        assert!(library.join("key").exists());
    }

    #[cfg(unix)]
    #[test]
    fn usage_ignores_links_and_migration_rejects_them() {
        let (_dir, paths, disk) = fixture();
        fs::write(disk.join("key"), b"123").unwrap();
        fs::write(paths.data.join("other"), b"12345").unwrap();
        std::os::unix::fs::symlink(&paths.data, disk.join("nested")).unwrap();
        assert_eq!(usage(&disk).unwrap(), 3);
        assert!(inventory(&disk).is_err());
    }
}
