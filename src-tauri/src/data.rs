//! Local application data only. Archive names are matched against known
//! library IDs and sidecar names, never unpacked relative to an arbitrary root.
use crate::{
    error::{AppError, AppResult},
    music,
    paths::{valid_job_id, AppPaths},
    store::{read_json_file, write_atomic},
    transcript_cache::playback_id,
    video_library::{owned_sidecar, Roots},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const INDEX: &str = "daowave-v1.json";
const RECORD: u64 = 96 << 20;
const TOTAL: u64 = 2 << 30;
const LIMIT: usize = 30000;
const PREFS: u64 = 10 << 20;
fn invalid() -> AppError {
    AppError::invalid("备份格式无效、损坏或超过容量限制")
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
fn journal(name: &str) -> bool {
    name.strip_suffix(".jsonl").is_some_and(digest)
}
fn caption(name: &str) -> bool {
    owned_sidecar(name) && name != "video.json" && !name.ends_with(".mp4")
}
fn files(dir: &Path) -> AppResult<Vec<PathBuf>> {
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    if !dir.symlink_metadata()?.is_dir() {
        return Err(AppError::invalid("数据目录无效"));
    }
    let mut out = vec![];
    for entry in fs::read_dir(dir)? {
        let file = entry?;
        if file.file_type()?.is_file() {
            out.push(file.path());
        }
    }
    Ok(out)
}
fn filename(path: &Path) -> &str {
    path.file_name().and_then(|s| s.to_str()).unwrap_or("")
}
pub fn lyric_copy(paths: &AppPaths, path: &Path) -> AppResult<PathBuf> {
    Ok(paths
        .data
        .join("restored-lyrics")
        .join(format!("{}.json", playback_id(path)?)))
}
fn library(paths: &AppPaths) -> AppResult<HashMap<String, PathBuf>> {
    let roots = Roots::load(paths)?;
    let mut folders = HashMap::new();
    for item in roots.entries()? {
        if let (Some(id), Some(sig)) = (item["id"].as_str(), item["positionKey"].as_str()) {
            if valid_job_id(id) && digest(sig) {
                folders.insert(format!("{id}/{sig}"), roots.open(id)?.folder);
            }
        }
    }
    Ok(folders)
}

struct Writer<'a> {
    zip: ZipWriter<&'a mut File>,
    count: usize,
    total: u64,
}
impl Writer<'_> {
    fn sidecar(&mut self, name: &str, path: &Path) -> AppResult<()> {
        let mut bytes = Vec::new();
        File::open(path)?.take(RECORD + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > RECORD {
            return Err(invalid());
        }
        // The cache reader ignores an interrupted final append too.
        if name.ends_with(".jsonl") && !bytes.ends_with(b"\n") {
            let end = bytes
                .iter()
                .rposition(|b| *b == b'\n')
                .ok_or_else(invalid)?;
            bytes.truncate(end + 1);
        }
        validate(name, &bytes)?;
        self.add(name, bytes.as_slice())
    }

    fn add(&mut self, name: &str, mut source: impl Read) -> AppResult<()> {
        if self.count >= LIMIT {
            return Err(invalid());
        }
        self.zip
            .start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )
            .map_err(|_| invalid())?;
        let n = std::io::copy(&mut source.by_ref().take(RECORD + 1), &mut self.zip)?;
        self.total += n;
        self.count += 1;
        if n > RECORD || self.total > TOTAL {
            return Err(invalid());
        }
        Ok(())
    }
}

pub fn backup(paths: &AppPaths, target: &Path, prefs: Value) -> AppResult<usize> {
    backup_with(paths, target, prefs, &[])
}

// Only the host supplies the extra files. No archive member can select
// an arbitrary destination when the archive is imported.
pub(crate) fn backup_with(
    paths: &AppPaths,
    target: &Path,
    prefs: Value,
    extra: &[(String, PathBuf)],
) -> AppResult<usize> {
    if !target
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        return Err(AppError::invalid("备份请使用 .zip 扩展名"));
    }
    let manifest = serde_json::to_vec(&json!({"version":1,"preferences":prefs}))?;
    if manifest.len() as u64 > PREFS {
        return Err(invalid());
    }
    let mut temp = tempfile::NamedTempFile::new_in(target.parent().ok_or_else(invalid)?)?;
    let count = {
        let mut out = Writer {
            zip: ZipWriter::new(temp.as_file_mut()),
            count: 0,
            total: 0,
        };
        out.add(INDEX, &manifest[..])?;
        for (name, file) in extra {
            out.sidecar(name, file)?;
        }
        for (key, folder) in library(paths)? {
            for path in files(&folder)? {
                let name = filename(&path);
                if caption(name) {
                    out.sidecar(&format!("video/{key}/{name}"), &path)?;
                }
            }
        }
        for path in files(&paths.data.join("transcripts-v1"))? {
            let name = filename(&path);
            if journal(name) {
                out.sidecar(&format!("cache/{name}"), &path)?;
            }
        }
        let mut saved = HashSet::new();
        for track in music::music_tracks(paths)?
            .into_iter()
            .filter(music::available)
        {
            let key = playback_id(&track.path)?;
            if !saved.insert(key.clone()) {
                continue;
            }
            let name = format!("lyrics/{key}.json");
            if let Some(lyrics) = music::find_lyrics_sidecar(&track.path)? {
                out.add(&name, &serde_json::to_vec(&lyrics)?[..])?;
            } else {
                let file = lyric_copy(paths, &track.path)?;
                if fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
                    out.sidecar(&name, &file)?;
                }
            }
        }
        let count = out.count - 1;
        out.zip.finish().map_err(|_| invalid())?.sync_all()?;
        count
    };
    temp.persist(target).map_err(|e| e.error)?;
    Ok(count)
}

fn checked_folder(paths: &AppPaths, name: &str) -> AppResult<PathBuf> {
    let folder = paths.data.join(name);
    if fs::symlink_metadata(&folder).is_ok_and(|meta| !meta.is_dir()) {
        return Err(invalid());
    }
    Ok(folder)
}

fn destination(
    paths: &AppPaths,
    videos: &HashMap<String, PathBuf>,
    name: &str,
) -> AppResult<Option<PathBuf>> {
    let parts: Vec<_> = name.split('/').collect();
    match parts.as_slice() {
        ["video", id, sig, file] if valid_job_id(id) && digest(sig) && caption(file) => {
            Ok(videos.get(&format!("{id}/{sig}")).map(|dir| dir.join(file)))
        }
        ["cache", file] if journal(file) => {
            Ok(Some(checked_folder(paths, "transcripts-v1")?.join(file)))
        }
        ["lyrics", file] if file.strip_suffix(".json").is_some_and(digest) => {
            Ok(Some(checked_folder(paths, "restored-lyrics")?.join(file)))
        }
        _ => Err(invalid()),
    }
}

fn validate(name: &str, bytes: &[u8]) -> AppResult<()> {
    // Native cover destinations are separately allowlisted by the host.
    if name.starts_with("native/artwork-v1/") && name.ends_with(".jpg") {
        if bytes.len() > 4 << 20
            || !bytes.starts_with(&[0xff, 0xd8, 0xff])
            || !bytes.ends_with(&[0xff, 0xd9])
        {
            return Err(invalid());
        }
        return Ok(());
    }
    if name.ends_with(".jsonl") {
        if !bytes.ends_with(b"\n") {
            return Err(invalid());
        }
        let mut lines = bytes.split(|&v| v == b'\n');
        let (_, _, doc): (String, String, Value) =
            serde_json::from_slice(lines.next().ok_or_else(invalid)?)?;
        if !doc["segments"]
            .as_array()
            .is_some_and(|rows| rows.len() <= 30000)
        {
            return Err(invalid());
        }
        for line in lines.filter(|l| !l.is_empty()) {
            let _: crate::worker::Translation = serde_json::from_slice(line)?;
        }
    } else {
        let doc: Value = serde_json::from_slice(bytes)?;
        if name.ends_with(".choice.json") && !doc.is_boolean() {
            return Err(invalid());
        }
        if (name.ends_with("/embedded.json") || name.ends_with("/embedded-empty.json"))
            && (!doc["tracks"].is_array()
                || !doc["signature"].is_string()
                || bytes.len() > 32 << 20)
        {
            return Err(invalid());
        }
        if name.ends_with("/position.json")
            && !doc.as_f64().is_some_and(|p| p >= 0.0 && p.is_finite())
        {
            return Err(invalid());
        }
        if name.starts_with("lyrics/")
            && (!doc["content"].as_str().is_some_and(|s| s.len() <= 16 << 20)
                || !matches!(
                    doc["extension"].as_str(),
                    Some("lrc" | "srt" | "vtt" | "json")
                ))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(crate) type Extra = fn(&AppPaths, &str, Option<&[u8]>) -> AppResult<PathBuf>;

fn resolve(
    paths: &AppPaths,
    videos: &HashMap<String, PathBuf>,
    name: &str,
    extra: Option<Extra>,
    bytes: Option<&[u8]>,
) -> AppResult<Option<PathBuf>> {
    if name.starts_with("native/") {
        return extra.ok_or_else(invalid)?(paths, name, bytes).map(Some);
    }
    destination(paths, videos, name)
}

type Snapshot = Option<(u64, std::time::SystemTime)>;

fn snapshot(path: &Path) -> AppResult<Snapshot> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(Some((meta.len(), meta.modified()?))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => Err(invalid()),
    }
}

pub struct Restore {
    extra: Option<Extra>,
    pub token: String,
    pub preferences: Value,
    _stage: tempfile::TempDir,
    writes: Vec<(String, PathBuf, PathBuf, Snapshot)>,
    replace: bool,
    skipped: usize,
}

pub fn prepare(paths: &AppPaths, source: &Path, replace: bool) -> AppResult<Restore> {
    prepare_with(paths, source, replace, None)
}

pub(crate) fn prepare_with(
    paths: &AppPaths,
    source: &Path,
    replace: bool,
    extra: Option<Extra>,
) -> AppResult<Restore> {
    let input = File::open(source)?;
    if input.metadata()?.len() > TOTAL + (32 << 20) {
        return Err(invalid());
    }
    let mut archive = ZipArchive::new(input).map_err(|_| invalid())?;
    if archive.len() > LIMIT {
        return Err(invalid());
    }
    let videos = library(paths)?;
    let stage = tempfile::tempdir()?;
    let mut seen = HashSet::new();
    let mut prefs = None;
    let mut writes = vec![];
    let mut total = 0;
    let mut skipped = 0;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|_| invalid())?;
        let name = entry.name().to_string();
        let limit = if name == INDEX { PREFS } else { RECORD };
        if !seen.insert(name.clone()) || !entry.is_file() || entry.size() > limit {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        entry.take(limit + 1).read_to_end(&mut bytes)?;
        total += bytes.len() as u64;
        if bytes.len() as u64 > limit || total > TOTAL {
            return Err(invalid());
        }
        if name == INDEX {
            let mut doc: Value = serde_json::from_slice(&bytes)?;
            if doc["version"] != 1 || !doc["preferences"].is_object() {
                return Err(invalid());
            }
            prefs = Some(doc["preferences"].take());
            continue;
        }
        let target = resolve(paths, &videos, &name, extra, Some(&bytes))?;
        validate(&name, &bytes)?;
        let Some(target) = target else {
            skipped += 1;
            continue;
        };
        let original = snapshot(&target)?;
        if original.is_some() && !replace {
            skipped += 1;
            continue;
        }
        let tmp = stage.path().join(i.to_string());
        fs::write(&tmp, &bytes)?;
        writes.push((name, target, tmp, original));
    }
    Ok(Restore {
        extra,
        token: uuid::Uuid::new_v4().to_string(),
        preferences: prefs.ok_or_else(invalid)?,
        _stage: stage,
        writes,
        replace,
        skipped,
    })
}

impl Restore {
    pub(crate) fn preview(&self) -> Value {
        let overwrites = self.writes.iter().filter(|row| row.3.is_some()).count();
        json!({"token":self.token,"count":self.writes.len(),"skipped":self.skipped,
               "preferences":self.preferences,"replace":self.replace,"overwrites":overwrites})
    }

    // The caller validates preferences before publishing any files.
    pub fn publish(self, paths: &AppPaths) -> AppResult<Value> {
        let videos = library(paths)?;
        let mut previous = Vec::new();
        for (name, target, tmp, original) in &self.writes {
            if resolve(paths, &videos, name, self.extra, None)?.as_ref() != Some(target)
                || snapshot(target)? != *original
            {
                return Err(AppError::busy("恢复期间媒体库有变化，请重试"));
            }
            let backup = match fs::symlink_metadata(target) {
                Ok(meta) if self.replace && meta.is_file() && meta.len() <= RECORD => {
                    let saved = tmp.with_extension("old");
                    fs::copy(target, &saved)?;
                    Some(saved)
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                _ => return Err(AppError::busy("恢复期间媒体库有变化，请重试")),
            };
            previous.push(backup);
        }
        for (i, (_, target, tmp, _)) in self.writes.iter().enumerate() {
            if let Err(err) = fs::read(tmp)
                .map_err(AppError::from)
                .and_then(|bytes| write_atomic(target, &bytes))
            {
                for ((_, file, _, _), old) in self.writes[..i].iter().zip(&previous).rev() {
                    if let Some(old) = old {
                        write_atomic(file, &fs::read(old)?)?;
                    } else {
                        fs::remove_file(file)?;
                    }
                }
                return Err(err);
            }
        }
        Ok(json!({"count":self.writes.len(),"skipped":self.skipped}))
    }
}

pub(crate) fn missing_media(paths: &AppPaths) -> AppResult<Vec<String>> {
    let mut missing = Roots::load(paths)?.unavailable(paths)?;
    if let Some(index) = read_json_file(&paths.music_index(), 16 << 20)? {
        let entries: Vec<music::MusicTrack> = serde_json::from_value(index)?;
        for track in entries {
            if !track.path.is_file() || !music::available(&track) {
                missing.push(track.name)
            }
        }
    }
    Ok(missing)
}

pub fn inspect(paths: &AppPaths, protected: &[String], clean: bool) -> AppResult<Value> {
    let missing = missing_media(paths)?;
    let mut count = 0;
    let mut bytes = 0;
    for file in files(&paths.data.join("task-progress"))? {
        let name = filename(&file);
        let Some(id) = name
            .strip_suffix(".tmp")
            .or_else(|| name.strip_suffix(".jsonl"))
        else {
            continue;
        };
        if !valid_job_id(id) || protected.iter().any(|s| s == id) {
            continue;
        }
        let meta = file.symlink_metadata()?;
        if !meta.is_file()
            || !meta
                .modified()?
                .elapsed()
                .is_ok_and(|age| age.as_secs() > 7 * 86400)
        {
            continue;
        }
        bytes += meta.len();
        count += 1;
        if clean {
            fs::remove_file(file)?;
        }
    }
    Ok(json!({"missing":missing,"count":count,"bytes":bytes}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (tempfile::TempDir, AppPaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().into(), dir.path().join("runtime"));
        fs::create_dir_all(paths.music()).unwrap();
        (dir, paths)
    }

    #[test]
    fn rejects_untrusted_names_and_media_files() {
        let (_dir, paths) = setup();
        for name in [
            "../config.json",
            "cache/../../x",
            "lyrics/x.json",
            "video/root/source/file.mp4",
            "cache/index.jsonl",
            "/tmp/a",
        ] {
            assert!(destination(&paths, &HashMap::new(), name).is_err())
        }
        assert!(!caption("video.json"));
        assert!(!caption("compatible-1.mp4"));
        assert!(caption("subtitles-0.imported.jsonl"));
    }

    #[test]
    fn restore_owned_video_and_lyrics_only_to_matching_media() {
        let (_dir, paths) = setup();
        let archive = paths.data.join("test.zip");
        let source = paths.data.join("movie.mp4");
        fs::write(&source, b"video").unwrap();
        let mut video = Roots::load(&paths).unwrap().stage(&paths, &source).unwrap();
        video.commit(None, 0, 90.).unwrap();
        let position = video.folder.join("position.json");
        write_atomic(&position, b"42").unwrap();
        let song = paths.data.join("song.wav");
        fs::write(&song, b"audio").unwrap();
        let track = music::import(&paths, &song, music::ImportMode::Link).unwrap();
        let lyric = song.with_extension("lrc");
        fs::write(&lyric, "[00:01]测试").unwrap();
        assert_eq!(backup(&paths, &archive, json!({})).unwrap(), 2);
        fs::remove_file(&lyric).unwrap();
        fs::remove_file(&position).unwrap();
        let staged = prepare(&paths, &archive, false).unwrap();
        assert!(!position.exists());
        assert_eq!(staged.publish(&paths).unwrap()["count"], 2);
        assert_eq!(fs::read(&position).unwrap(), b"42");
        let copy = lyric_copy(&paths, &track.path).unwrap();
        assert_eq!(
            read_json_file(&copy, 1024).unwrap().unwrap()["content"],
            "[00:01]测试"
        );
        assert!(!lyric.exists());
        fs::remove_file(&video.path).unwrap();
        fs::remove_file(&song).unwrap();
        let result = prepare(&paths, &archive, true)
            .unwrap()
            .publish(&paths)
            .unwrap();
        assert_eq!(result["skipped"], 1);
        assert_eq!(
            inspect(&paths, &[], false).unwrap()["missing"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn invalid_archive_cannot_partially_replace_records() {
        let (_dir, paths) = setup();
        let archive = paths.data.join("malformed.zip");
        let log = format!("{}.jsonl", "c".repeat(64));
        let target = paths.data.join("transcripts-v1").join(&log);
        write_atomic(&target, b"existing").unwrap();
        let mut file = File::create(&archive).unwrap();
        let mut out = Writer {
            zip: ZipWriter::new(&mut file),
            count: 0,
            total: 0,
        };
        out.add(INDEX, br#"{"version":1,"preferences":{}}"#.as_slice())
            .unwrap();
        out.add(
            &format!("cache/{log}"),
            br#"["signature","auto",{"segments":[]}]
"#
            .as_slice(),
        )
        .unwrap();
        out.add("../config.json", b"{}".as_slice()).unwrap();
        out.zip.finish().unwrap();
        assert!(prepare(&paths, &archive, true).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"existing");
        assert!(!paths.config().exists());
    }

    #[test]
    fn cleanup_only_deletes_abandoned_task_files() {
        let (_dir, paths) = setup();
        let folder = paths.data.join("task-progress");
        let protected = uuid::Uuid::new_v4().to_string();
        let keep = folder.join(format!("{protected}.jsonl"));
        let unknown = folder.join("note.jsonl");
        let abandoned = folder.join(format!("{}.tmp", uuid::Uuid::new_v4()));
        let fresh = folder.join(format!("{}.jsonl", uuid::Uuid::new_v4()));
        for f in [&keep, &unknown, &abandoned, &fresh] {
            write_atomic(f, b"1234").unwrap();
            if f != &fresh {
                File::options()
                    .write(true)
                    .open(f)
                    .unwrap()
                    .set_modified(
                        std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 86400),
                    )
                    .unwrap();
            }
        }
        let protected = [protected];
        assert_eq!(inspect(&paths, &protected, false).unwrap()["bytes"], 4);
        assert!(abandoned.exists());
        assert_eq!(inspect(&paths, &protected, true).unwrap()["count"], 1);
        assert!(keep.exists() && fresh.exists() && unknown.exists() && !abandoned.exists());
    }

    #[test]
    fn export_restore_round_trip_preserves_existing_files() {
        let (_dir, paths) = setup();
        let archive = paths.data.join("saved.zip");
        let log = paths
            .data
            .join("transcripts-v1")
            .join(format!("{}.jsonl", "b".repeat(64)));
        let original = b"[\"signature\",\"auto\",{\"segments\":[]}]\n";
        write_atomic(&log, &[original.as_slice(), b"{partial"].concat()).unwrap();
        let prefs = json!({"custom-playlists-v1":[]});
        assert_eq!(backup(&paths, &archive, prefs.clone()).unwrap(), 1);
        fs::write(&log, b"existing").unwrap();
        let staged = prepare(&paths, &archive, false).unwrap();
        assert_eq!(staged.preferences, prefs);
        let result = staged.publish(&paths).unwrap();
        assert_eq!(result["skipped"], 1);
        assert_eq!(fs::read(&log).unwrap(), b"existing");
        assert_eq!(
            prepare(&paths, &archive, true)
                .unwrap()
                .publish(&paths)
                .unwrap()["count"],
            1
        );
        assert_eq!(fs::read(log).unwrap(), original);
    }
}
