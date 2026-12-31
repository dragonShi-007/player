//! Local maintenance for the native app. User records and rebuildable indexes
//! have separate allowlists. Never walk user media, external disks or a vault
//! recursively to decide what can be deleted.
use crate::{
    collection, data, editing,
    error::{AppError, AppResult},
    music,
    paths::AppPaths,
    store, vault,
    video_library::Roots,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

const RECORDS: [&str; 3] = ["playlists.json", "picks-v1.json", "listening-v1.json"];

fn invalid() -> AppError {
    AppError::invalid("数据格式、目录或备份记录无效")
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

// A missing directory may be created when publishing. Reject links at each
// component, including broken ones, on both preview and confirmation.
fn folder(parent: &Path, component: &str) -> AppResult<PathBuf> {
    let dir = parent.join(component);
    match dir.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(dir),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(dir),
        _ => Err(invalid()),
    }
}

fn regular(dir: &Path) -> AppResult<Vec<(String, u64)>> {
    let mut files = vec![];
    if !dir.try_exists()? {
        return Ok(files);
    }
    for item in fs::read_dir(dir)? {
        let entry = item?;
        if entry.file_type()?.is_file() {
            if let Ok(name) = entry.file_name().into_string() {
                files.push((name, entry.metadata()?.len()));
            }
        }
    }
    Ok(files)
}

fn seconds(v: &Value) -> bool {
    v.as_f64()
        .is_some_and(|n| n.is_finite() && (0.0..=1e10).contains(&n))
}

// Swift Codable encodes dictionaries with compound keys as alternating keys
// and values. Reject duplicate keys before the journal is read at startup.
fn history(v: &Value) -> AppResult<()> {
    let years = v["years"].as_object().ok_or_else(invalid)?;
    for (year, record) in years {
        if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        for (day, n) in record["days"].as_object().ok_or_else(invalid)? {
            if day.len() != 10 || !day.starts_with(year) || !seconds(n) {
                return Err(invalid());
            }
        }
        let songs = record["songs"].as_array().ok_or_else(invalid)?;
        let mut keys = HashSet::new();
        for pair in songs.chunks(2) {
            let [song, n] = pair else {
                return Err(invalid());
            };
            let title = song["title"].as_str().ok_or_else(invalid)?;
            let artist = song["artist"].as_str().ok_or_else(invalid)?;
            if !keys.insert((title, artist)) || !seconds(n) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

fn artwork_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string().to_ascii_uppercase() == id)
}

// Imported preferences must be safe for Swift's Codable reader too. Cover
// references are identifiers only. An archive cannot supply a filesystem URL.
fn profile(value: &Value) -> AppResult<()> {
    if !value.is_object()
        || value
            .get("cover")
            .is_some_and(|s| !s.as_str().is_some_and(artwork_id))
        || value
            .get("delay")
            .is_some_and(|d| !d.as_f64().is_some_and(|n| (-10.0..=10.).contains(&n)))
        || value
            .get("plays")
            .is_some_and(|n| !n.as_u64().is_some_and(|p| p <= 1_000_000_000))
    {
        return Err(invalid());
    }
    if let Some(eq) = value.get("equalizer") {
        if !eq["enabled"].is_boolean() {
            return Err(invalid());
        }
        serde_json::from_value::<crate::deck::Tone>(eq.clone())?.validate()?;
    }
    if let Some(tags) = value.get("tags") {
        for key in ["title", "artist", "album", "albumArtist"] {
            let s = tags[key].as_str().ok_or_else(invalid)?;
            if s.len() > 8192 || s.contains('\0') || (key == "title" && s.trim().is_empty()) {
                return Err(invalid());
            }
        }
        if !tags["disc"].as_u64().is_some_and(|n| n <= 999)
            || !tags["number"].as_u64().is_some_and(|n| n <= 9999)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn picks(v: &Value) -> AppResult<()> {
    if let Some(profiles) = v.get("profiles") {
        for (key, val) in profiles.as_object().ok_or_else(invalid)? {
            if key.is_empty() || key.contains('\0') {
                return Err(invalid());
            }
            profile(val)?;
        }
    }
    for key in ["favorites", "recent"] {
        let items = v[key].as_array().ok_or_else(invalid)?;
        if key == "recent" && items.len() > 100 {
            return Err(invalid());
        }
        let mut seen = HashSet::new();
        for item in items {
            let path = item.as_str().ok_or_else(invalid)?;
            if path.is_empty() || path.contains('\0') || !seen.insert(path) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

fn record(paths: &AppPaths, name: &str, bytes: Option<&[u8]>) -> AppResult<PathBuf> {
    let dir = folder(&paths.data, "music")?;
    let key = name.strip_prefix("native/").ok_or_else(invalid)?;
    if let Some(name) = key.strip_prefix("artwork-v1/") {
        if !name.strip_suffix(".jpg").is_some_and(artwork_id) {
            return Err(invalid());
        }
        return Ok(folder(&dir, "artwork-v1")?.join(name));
    }
    let (target, limit) = match key {
        "playlists.json" => (dir.join(key), 10 << 20),
        "picks-v1.json" => (dir.join(key), 16 << 20),
        "listening-v1.json" => (dir.join(key), 32 << 20),
        _ => {
            let leaf = key.strip_prefix("corrections/").ok_or_else(invalid)?;
            if !leaf.strip_suffix(".json").is_some_and(digest) {
                return Err(invalid());
            }
            (folder(&dir, "corrections")?.join(leaf), 16 << 20)
        }
    };
    if let Some(bytes) = bytes {
        if bytes.len() > limit {
            return Err(invalid());
        }
        let value: Value = serde_json::from_slice(bytes)?;
        match key {
            "playlists.json" => collection::validate_archive(bytes)?,
            "picks-v1.json" => picks(&value)?,
            "listening-v1.json" => history(&value)?,
            _ => {
                if value["edited"] != true {
                    return Err(invalid());
                }
                editing::validated(&value["segments"])?;
            }
        }
    }
    Ok(target)
}

pub fn export(paths: &AppPaths, target: &Path, preferences: Value) -> AppResult<Value> {
    let dir = folder(&paths.data, "music")?;
    let parent = target.parent().ok_or_else(invalid)?.canonicalize()?;
    if !target.is_absolute()
        || !preferences.is_object()
        || parent.starts_with(paths.data.canonicalize()?)
        || Roots::load(paths)?
            .directories()
            .iter()
            .any(|root| parent.starts_with(root))
        || vault::location::current(paths).is_ok_and(|root| parent.starts_with(root))
    {
        return Err(AppError::invalid(
            "请将备份保存到应用数据和媒体库以外的目录",
        ));
    }
    if target.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(invalid());
    }
    let mut extra = vec![];
    for leaf in RECORDS {
        let file = dir.join(leaf);
        if file.try_exists()? {
            extra.push((format!("native/{leaf}"), file));
        }
    }
    let artwork = folder(&dir, "artwork-v1")?;
    if let Some(doc) = store::read_json_file(&dir.join("picks-v1.json"), 16 << 20)? {
        picks(&doc)?;
        let mut saved = HashSet::new();
        for entry in doc["profiles"]
            .as_object()
            .into_iter()
            .flat_map(|p| p.values())
        {
            if let Some(id) = entry["cover"].as_str().filter(|id| saved.insert(*id)) {
                let file = artwork.join(format!("{id}.jpg"));
                if file.try_exists()? {
                    extra.push((format!("native/artwork-v1/{id}.jpg"), file));
                }
            }
        }
    }
    let corrections = folder(&dir, "corrections")?;
    for (name, _) in regular(&corrections)? {
        if name.strip_suffix(".json").is_some_and(digest) {
            extra.push((format!("native/corrections/{name}"), corrections.join(name)));
        }
    }
    for (name, file) in &extra {
        let meta = file.symlink_metadata()?;
        if !meta.is_file() || meta.len() > 32 << 20 {
            return Err(invalid());
        }
        record(paths, name, Some(&fs::read(file)?))?;
    }
    let count = data::backup_with(paths, target, preferences, &extra)?;
    Ok(json!({"count":count,"bytes":target.metadata()?.len()}))
}

pub fn prepare(paths: &AppPaths, source: &Path, replace: bool) -> AppResult<data::Restore> {
    if !source.is_absolute() || !source.symlink_metadata()?.is_file() {
        return Err(invalid());
    }
    data::prepare_with(paths, source, replace, Some(record))
}

pub fn lyrics(paths: &AppPaths, path: &Path) -> Option<music::AudioLyricsFile> {
    if let Some(file) = music::find_lyrics_sidecar(path).ok().flatten() {
        return Some(file);
    }
    let saved = data::lyric_copy(paths, path).ok()?;
    serde_json::from_value(store::read_json_file(&saved, 96 << 20).ok()??).ok()
}

fn models(dir: &Path, depth: usize) -> AppResult<u64> {
    if !dir.try_exists()? {
        return Ok(0);
    }
    let mut total = 0u64;
    for item in fs::read_dir(dir)? {
        let entry = item?;
        let kind = entry.file_type()?;
        if kind.is_file() {
            total = total.saturating_add(entry.metadata()?.len())
        } else if kind.is_dir() && depth > 0 {
            total = total.saturating_add(models(&entry.path(), depth - 1)?);
        }
    }
    Ok(total)
}

fn candidates(paths: &AppPaths) -> AppResult<Vec<(PathBuf, u64)>> {
    let music = folder(&paths.data, "music")?;
    let mut files = vec![];
    let tags = music.join("native-tags-v1.json");
    if let Ok(meta) = tags.symlink_metadata() {
        if meta.is_file() {
            files.push((tags, meta.len()));
        }
    }
    let loudness = folder(&music, "loudness-v1")?;
    for (name, size) in regular(&loudness)? {
        if ["-full.json", "-quick.json"]
            .iter()
            .any(|suffix| name.strip_suffix(suffix).is_some_and(digest))
        {
            files.push((loudness.join(name), size));
        }
    }
    Ok(files)
}

pub fn inspect(paths: &AppPaths) -> AppResult<Value> {
    let dir = folder(&paths.data, "music")?;
    let files = candidates(paths)?;
    let mut missing = data::missing_media(paths)?;
    let count = missing.len();
    missing.truncate(100);
    let mut records = 0u64;
    for name in RECORDS {
        if let Ok(meta) = dir.join(name).symlink_metadata() {
            if meta.is_file() {
                records += meta.len();
            }
        }
    }
    for (name, size) in regular(&folder(&dir, "artwork-v1")?)? {
        if name.strip_suffix(".jpg").is_some_and(artwork_id) {
            records += size;
        }
    }
    let mut lyrics = 0u64;
    for (dir, ext) in [
        (folder(&dir, "corrections")?, ".json"),
        (folder(&paths.data, "restored-lyrics")?, ".json"),
        (folder(&paths.data, "transcripts-v1")?, ".jsonl"),
    ] {
        for (name, n) in regular(&dir)? {
            if name.strip_suffix(ext).is_some_and(digest) {
                lyrics += n;
            }
        }
    }
    Ok(
        json!({"cacheCount":files.len(),"cache":files.iter().map(|(_,n)|n).sum::<u64>(),
        "models":models(&folder(&paths.data,"models")?,10)?,"records":records,
        "lyrics":lyrics,"missing":missing,"missingCount":count}),
    )
}

pub fn clean(paths: &AppPaths) -> AppResult<Value> {
    let files = candidates(paths)?;
    let mut bytes = 0;
    let mut count = 0;
    for (file, _) in files {
        let meta = file.symlink_metadata()?;
        if meta.is_file() {
            fs::remove_file(file)?;
            bytes += meta.len();
            count += 1;
        }
    }
    Ok(json!({"count":count,"bytes":bytes}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ai::Source, transcript_cache::Cache};

    fn setup() -> (tempfile::TempDir, AppPaths) {
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(root.path().join("state"), root.path().join("runtime"));
        fs::create_dir_all(paths.music()).unwrap();
        (root, paths)
    }

    #[test]
    fn cleanup_is_limited_to_regenerable_files() {
        let (root, p) = setup();
        let dir = p.music().join("loudness-v1");
        fs::create_dir(&dir).unwrap();
        let hash = "a".repeat(64);
        let gain = dir.join(format!("{hash}-quick.json"));
        let tags = p.music().join("native-tags-v1.json");
        let note = dir.join("unrelated-full.json");
        let stats = p.music().join("listening-v1.json");
        let model = p.models().join("active/weights");
        fs::create_dir_all(model.parent().unwrap()).unwrap();
        for file in [&gain, &tags, &note, &stats, &model] {
            fs::write(file, b"1234").unwrap();
        }
        let audio = root.path().join("missing.wav");
        fs::write(&audio, b"offline").unwrap();
        music::import(&p, &audio, music::ImportMode::Link).unwrap();
        fs::remove_file(audio).unwrap();
        let status = inspect(&p).unwrap();
        assert_eq!(status["cache"], 8);
        assert_eq!(status["records"], 4);
        assert_eq!(status["models"], 4);
        assert_eq!(status["missingCount"], 1);
        assert!(tags.exists());
        assert_eq!(clean(&p).unwrap(), json!({"count":2,"bytes":8}));
        assert!(!gain.exists() && !tags.exists());
        assert!(note.exists() && stats.exists() && model.exists());
        assert_eq!(clean(&p).unwrap()["count"], 0);
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_never_follows_links_or_nested_redirects() {
        use std::os::unix::fs::symlink;
        let (root, p) = setup();
        let outside = root.path().join("external");
        fs::create_dir(&outside).unwrap();
        let actual = outside.join(format!("{}-full.json", "a".repeat(64)));
        fs::write(&actual, b"untouched").unwrap();
        symlink(&actual, p.music().join("native-tags-v1.json")).unwrap();
        assert_eq!(clean(&p).unwrap()["count"], 0);
        symlink(&outside, p.music().join("loudness-v1")).unwrap();
        assert!(clean(&p).is_err());
        assert_eq!(fs::read(actual).unwrap(), b"untouched");
    }

    #[test]
    fn backup_preview_skip_replace_and_recheck() {
        let (root, p) = setup();
        let archive = root.path().join("copy.zip");
        let media = root.path().join("movie.mkv");
        fs::write(&media, b"movie").unwrap();
        let mut item = Roots::load(&p).unwrap().stage(&p, &media).unwrap();
        item.commit(None, 0, 100.).unwrap();
        let position = item.folder.join("position.json");
        fs::write(&position, b"42").unwrap();
        let song = root.path().join("track.wav");
        fs::write(&song, b"audio").unwrap();
        let song = music::import(&p, &song, music::ImportMode::Link)
            .unwrap()
            .path;
        let sidecar = song.with_extension("lrc");
        fs::write(&sidecar, "[00:01]本地歌词").unwrap();
        let rows = json!([{"start":0,"end":3,"text":"原文","zh":"译文"}]);
        let s = Source {
            path: song.clone(),
            folder: None,
            track: None,
        };
        editing::save(&s, &p, &rows).unwrap();
        let journal = Cache::library(&item.folder, &item.path, 0).unwrap();
        journal.snapshot(&json!({"segments":rows}), "auto").unwrap();
        let picks = p.music().join("picks-v1.json");
        fs::write(&picks, br#"{"recent":[],"favorites":["a"]}"#).unwrap();
        fs::create_dir_all(p.data.join("vault")).unwrap();
        fs::write(p.data.join("vault/private.json"), b"secret").unwrap();
        fs::write(p.music().join("native-tags-v1.json"), b"{}").unwrap();
        assert!(export(&p, &p.data.join("x.zip"), json!({})).is_err());
        let result = export(&p, &archive, json!({"native-v1":{}})).unwrap();
        assert_eq!(result["count"], 5);
        let zip = zip::ZipArchive::new(fs::File::open(&archive).unwrap()).unwrap();
        assert!(!zip.file_names().any(|x| x.contains("vault")
            || x.contains("tags")
            || x.ends_with(".mkv")
            || x.ends_with(".wav")));
        fs::remove_file(&sidecar).unwrap();
        fs::remove_file(&position).unwrap();
        fs::write(&picks, br#"{"recent":[],"favorites":[]}"#).unwrap();
        editing::reset(&s, &p).unwrap();
        let plan = prepare(&p, &archive, false).unwrap();
        assert_eq!(plan.preview()["skipped"], 2);
        assert!(!position.exists());
        let applied = plan.publish(&p).unwrap();
        assert_eq!(applied["count"], 3);
        assert_eq!(fs::read(&position).unwrap(), b"42");
        assert_eq!(s.captions(&p)["segments"][0]["zh"], "译文");
        assert_eq!(json!(lyrics(&p, &song))["content"], "[00:01]本地歌词");
        assert!(!sidecar.exists());
        assert_eq!(
            store::read_json_file(&picks, 512).unwrap().unwrap()["favorites"],
            json!([])
        );
        let plan = prepare(&p, &archive, true).unwrap();
        assert_eq!(plan.preview()["overwrites"], 5);
        fs::write(&position, b"9").unwrap();
        assert!(plan.publish(&p).is_err());
        assert_eq!(fs::read(&position).unwrap(), b"9");
        assert_eq!(
            prepare(&p, &archive, true).unwrap().publish(&p).unwrap()["count"],
            5
        );
        assert_eq!(
            store::read_json_file(&picks, 512).unwrap().unwrap()["favorites"][0],
            "a"
        );
    }

    #[test]
    fn music_profiles_backup_only_referenced_local_covers() {
        let (tmp, p) = setup();
        let archive = tmp.path().join("backup.zip");
        let id = uuid::Uuid::new_v4().to_string().to_ascii_uppercase();
        let dir = p.music().join("artwork-v1");
        fs::create_dir(&dir).unwrap();
        let cover = dir.join(format!("{id}.jpg"));
        let bytes = [255, 216, 255, 224, 255, 217];
        fs::write(&cover, bytes).unwrap();
        fs::write(dir.join("unknown.jpg"), b"unrelated").unwrap();
        let file = p.music().join("picks-v1.json");
        let mut doc = json!({"favorites":[],"recent":[],"profiles":{"song":{"plays":42,"delay":1.5,"cover":id}}});
        store::write_atomic(&file, &serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(export(&p, &archive, json!({})).unwrap()["count"], 2);
        fs::remove_file(&cover).unwrap();
        prepare(&p, &archive, false).unwrap().publish(&p).unwrap();
        assert_eq!(fs::read(&cover).unwrap(), bytes);
        doc["profiles"]["song"]["delay"] = json!(11);
        assert!(picks(&doc).is_err());
        doc["profiles"]["song"] = json!({"cover":"../path"});
        assert!(picks(&doc).is_err());
        assert!(record(&p, "native/artwork-v1/../../a.jpg", None).is_err());
    }

    #[test]
    fn malformed_native_records_and_unapproved_destinations_are_rejected() {
        let (_root, p) = setup();
        for (name, doc) in [
            ("native/../config.json", json!({})),
            ("native/library.json", json!([])),
            ("native/corrections/../other.json", json!({})),
            (
                "native/playlists.json",
                json!([{"name":"list","paths":["a","a"]}]),
            ),
            (
                "native/picks-v1.json",
                json!({"favorites":[],"recent":["x","x"]}),
            ),
            (
                "native/listening-v1.json",
                json!({"years":{"2026":{"days":{},"songs":[1]}}}),
            ),
        ] {
            assert!(record(&p, name, Some(&serde_json::to_vec(&doc).unwrap())).is_err());
        }
    }
}
