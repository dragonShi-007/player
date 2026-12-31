// Playlist entries refer to the music index. Imported paths are never opened
// directly or treated as permission to add arbitrary files to that index.
use crate::{
    error::{AppError, AppResult},
    mpv::audio::Audio,
    music,
    paths::AppPaths,
    store,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, fs::File, io::Read, path::Path};

const LIMIT: u64 = 10 << 20;
const KEY: &str = "custom-playlists-v1";

#[derive(Debug, Deserialize, Serialize)]
struct Playlist {
    name: String,
    paths: Vec<String>,
}

fn invalid() -> AppError {
    AppError::invalid("歌单文件无效或超过容量限制")
}

fn validate(lists: &mut [Playlist]) -> AppResult<()> {
    if lists.len() > 200 {
        return Err(AppError::invalid("最多创建 200 个歌单"));
    }
    let mut names = HashSet::new();
    for list in lists {
        list.name = list.name.trim().to_string();
        if list.name.is_empty()
            || list.name.encode_utf16().count() > 50
            || list.name.chars().any(char::is_control)
            || !names.insert(list.name.clone())
        {
            return Err(AppError::invalid("请输入不重复的歌单名称，最多 50 个字符"));
        }
        if list.paths.iter().any(|p| p.is_empty() || p.contains('\0')) {
            return Err(invalid());
        }
        let mut seen = HashSet::new();
        list.paths.retain(|path| seen.insert(path.clone()));
    }
    Ok(())
}

pub(crate) fn validate_archive(bytes: &[u8]) -> AppResult<()> {
    if bytes.len() as u64 > LIMIT {
        return Err(invalid());
    }
    let mut lists: Vec<Playlist> = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    for list in &lists {
        let unique: HashSet<_> = list.paths.iter().collect();
        if unique.len() != list.paths.len() || list.name.trim() != list.name {
            return Err(invalid());
        }
    }
    validate(&mut lists)
}

fn legacy(path: &Path) -> AppResult<Vec<Playlist>> {
    let input = File::open(path)?;
    if input.metadata()?.len() > (2u64 << 30) + (32 << 20) {
        return Err(invalid());
    }
    let mut archive = zip::ZipArchive::new(input).map_err(|_| invalid())?;
    if archive.len() > 30000 {
        return Err(invalid());
    }
    // Read just the bounded manifest. Never extract media or change settings.
    let entry = archive.by_name("daowave-v1.json").map_err(|_| invalid())?;
    if !entry.is_file() || entry.size() > LIMIT {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    entry.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid());
    }
    let mut doc: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if doc["version"] != 1 {
        return Err(invalid());
    }
    let data = doc["preferences"]
        .get_mut(KEY)
        .ok_or_else(|| AppError::invalid("备份中没有自定义歌单"))?;
    let mut lists: Vec<Playlist> = serde_json::from_value(data.take()).map_err(|_| invalid())?;
    validate(&mut lists)?;
    Ok(lists)
}

pub fn edit(paths: &AppPaths, req: &Value) -> AppResult<Value> {
    let file = paths.music().join("playlists.json");
    let mut lists: Vec<Playlist> = match store::read_json_file(&file, LIMIT)? {
        Some(doc) => serde_json::from_value(doc).map_err(|_| invalid())?,
        None => vec![],
    };
    validate(&mut lists)?;
    let name = req["name"].as_str().unwrap_or_default();
    let value = req["value"].as_str().unwrap_or_default();
    let action = req["action"].as_str().unwrap_or_default();
    match action {
        "list" => return Ok(json!({"lists":lists})),
        "create" => lists.push(Playlist {
            name: value.into(),
            paths: vec![],
        }),
        "import" => {
            for incoming in legacy(Path::new(value))? {
                if let Some(old) = lists.iter_mut().find(|list| list.name == incoming.name) {
                    old.paths.extend(incoming.paths);
                } else {
                    lists.push(incoming)
                }
            }
        }
        _ => {
            let index = lists
                .iter()
                .position(|p| p.name == name)
                .ok_or_else(|| AppError::invalid("找不到此歌单"))?;
            let list = &mut lists[index];
            match action {
                "rename" => list.name = value.into(),
                "delete" => {
                    lists.remove(index);
                }
                "add" => {
                    if !music::music_tracks(paths)?
                        .iter()
                        .any(|t| t.path == Path::new(value))
                    {
                        return Err(AppError::invalid("请先将歌曲添加到音乐库"));
                    }
                    list.paths.push(value.into())
                }
                "remove" => list.paths.retain(|p| p != value),
                "up" | "down" => {
                    let i = list
                        .paths
                        .iter()
                        .position(|p| p == value)
                        .ok_or_else(invalid)?;
                    let other = if action == "up" {
                        (0..i).rev().find(|&j| req["neighbor"] == list.paths[j])
                    } else {
                        (i + 1..list.paths.len()).find(|&j| req["neighbor"] == list.paths[j])
                    };
                    if let Some(j) = other {
                        list.paths.swap(i, j)
                    }
                }
                _ => return Err(invalid()),
            }
        }
    }
    validate(&mut lists)?;
    let bytes = serde_json::to_vec(&lists)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid());
    }
    store::write_atomic(&file, &bytes)?;
    Ok(json!({"lists":lists}))
}

// Keep an edited playlist reversible until the music index is durable. A failed
// move must never leave all playlists pointing to a rolled-back destination.
fn references(
    paths: &AppPaths,
    old: &str,
    target: Option<&Path>,
    commit: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    let file = paths.music().join("playlists.json");
    let Some(doc) = store::read_json_file(&file, LIMIT)? else {
        return commit();
    };
    let original = serde_json::to_vec(&doc)?;
    let mut lists: Vec<Playlist> = serde_json::from_value(doc).map_err(|_| invalid())?;
    validate(&mut lists)?;
    if !lists.iter().any(|list| list.paths.iter().any(|p| p == old)) {
        return commit();
    }
    for list in &mut lists {
        if let Some(new) = target {
            for path in list.paths.iter_mut().filter(|p| p.as_str() == old) {
                *path = new.to_str().ok_or_else(invalid)?.to_owned();
            }
        } else {
            list.paths.retain(|p| p != old);
        }
    }
    validate(&mut lists)?;
    let bytes = serde_json::to_vec(&lists)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid());
    }
    store::write_atomic(&file, &bytes)?;
    if let Err(error) = commit() {
        if music::music_tracks(paths)?
            .iter()
            .any(|t| t.path == Path::new(old))
        {
            store::write_atomic(&file, &original)?;
        }
        return Err(error);
    }
    Ok(())
}

pub fn manage(paths: &AppPaths, old: &str, req: &Value) -> AppResult<Value> {
    use music::ImportMode;
    let path = Path::new(old);
    let mut library = music::music_tracks(paths)?;
    let current = library
        .iter()
        .find(|t| t.path == path)
        .ok_or_else(|| AppError::invalid("歌曲已变更，请刷新音乐库"))?;
    let action = req["action"].as_str().unwrap_or_default();
    if action == "files" {
        return Ok(json!({"files":music::deletion_files(paths, path)?}));
    }
    if matches!(action, "forget" | "delete") {
        let files = if action == "delete" {
            Some(serde_json::from_value(req["files"].clone())?)
        } else {
            None
        };
        references(paths, old, None, || music::remove(paths, path, files))?;
        return Ok(json!({}));
    }
    let song = |path: &Path| crate::ai::Source {
        path: path.to_owned(),
        folder: None,
        track: None,
    };
    let key = crate::transcript_cache::playback_id(path).ok();
    let previous = song(path).cache(paths).ok();
    let commit = |tracks: &[music::MusicTrack], track: &music::MusicTrack| {
        references(paths, old, Some(&track.path), || {
            music::save_music_tracks(paths, tracks)
        })
    };
    let track = match action {
        "locate" => {
            let new = Path::new(req["file"].as_str().ok_or_else(invalid)?);
            let item = music::relocate(paths, &mut library, path, new)?;
            commit(&library, &item)?;
            item
        }
        "copy" | "move" if current.linked && music::available(current) => {
            let mode = if action == "move" {
                ImportMode::Move
            } else {
                ImportMode::Copy
            };
            music::import_with(paths, path, mode, commit)?
        }
        _ => return Err(AppError::invalid("只能复制或移入已连接的外部歌曲")),
    };
    // Corrections are keyed by path and file signature. A renamed file may
    // still match the previous key even if its old path is now offline.
    let mut result = json!({"track": track});
    let carry = || -> AppResult<()> {
        let dir = paths.music().join("corrections");
        let before = match key {
            Some(k) => k,
            None => crate::transcript_cache::playback_id_at(path, &track.path)?,
        };
        let from = dir.join(format!("{before}.json"));
        if let Some(doc) = store::read_json_file(&from, 16 << 20)? {
            let after = crate::transcript_cache::playback_id(&track.path)?;
            let to = dir.join(format!("{after}.json"));
            if !to.try_exists()? {
                store::write_atomic(&to, &serde_json::to_vec(&doc)?)?;
            }
        }
        let restored = paths.data.join("restored-lyrics");
        let file = restored.join(format!("{before}.json"));
        if let Some(doc) = store::read_json_file(&file, 96 << 20)? {
            let to = crate::data::lyric_copy(paths, &track.path)?;
            if !to.try_exists()? {
                store::write_atomic(&to, &serde_json::to_vec(&doc)?)?;
            }
        }
        song(&track.path)
            .cache(paths)?
            .carry_song(&paths.data, path, previous)
    };
    if carry().is_err() {
        result["warning"] = json!("歌曲位置已更新，部分歌词或校对稿未能同步。");
    }
    Ok(result)
}

// Each metadata probe uses its own silent handle. Never hold the playback
// session mutex while opening tracks on an external disk.
pub fn tags(path: &Path) -> AppResult<Value> {
    let audio = Audio::open(path, true, "")?;
    let number = |key: &str| {
        audio
            .tag(key)
            .and_then(|s| s.split('/').next()?.trim().parse::<u32>().ok())
    };
    Ok(
        json!({"title":audio.tag("title"), "artist":audio.tag("artist"),
        "album":audio.tag("album"), "albumArtist":audio.tag("album_artist").or_else(||audio.tag("album artist")),
        "number":number("track"), "disc":number("disc"), "duration":audio.duration()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn playlists_are_ordered_and_never_remove_files() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("data"), dir.path().into());
        let a = dir.path().join("a.mp3");
        let b = dir.path().join("b.mp3");
        for p in [&a, &b] {
            fs::write(p, b"mock audio").unwrap();
            music::import(&paths, p, music::ImportMode::Link).unwrap();
        }
        let call = |action: &str, value: Value| {
            edit(
                &paths,
                &json!({"action":action,"name":"夜曲","value":value,"neighbor":a}),
            )
        };
        call("create", json!(" 夜曲 ")).unwrap();
        assert!(call("create", json!("夜曲")).is_err());
        assert!(call("add", json!("/other.mp3")).is_err());
        for p in [&a, &b, &a] {
            call("add", json!(p)).unwrap();
        }
        assert_eq!(
            call("up", json!(b)).unwrap()["lists"][0]["paths"],
            json!([b, a])
        );
        assert_eq!(
            call("remove", json!(b)).unwrap()["lists"][0]["paths"],
            json!([a])
        );
        assert!(call("rename", json!(" ")).is_err());
        assert_eq!(
            call("rename", json!("日落")).unwrap()["lists"][0]["name"],
            "日落"
        );
        edit(&paths, &json!({"action":"delete","name":"日落"})).unwrap();
        assert_eq!(call("list", Value::Null).unwrap()["lists"], json!([]));
        assert!(a.is_file() && b.is_file());
        assert_eq!(music::music_tracks(&paths).unwrap().len(), 2);
    }
    #[test]
    fn imports_only_playlist_preferences_and_merges_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("data"), dir.path().into());
        let archive = dir.path().join("old.zip");
        crate::data::backup(&paths,&archive,json!({KEY:[{"name":"海","paths":["/offline.mp3","/offline.mp3"]},{"name":"山","paths":[]}],"other":"ignore"})).unwrap();
        edit(&paths, &json!({"action":"create","value":"海"})).unwrap();
        for _ in 0..2 {
            let out = edit(&paths, &json!({"action":"import","value":archive})).unwrap();
            assert_eq!(
                out["lists"],
                json!([{"name":"海","paths":["/offline.mp3"]},{"name":"山","paths":[]}])
            );
        }
        assert!(music::music_tracks(&paths).unwrap().is_empty());
        fs::write(&archive, b"bad").unwrap();
        assert!(edit(&paths, &json!({"action":"import","value":archive})).is_err());
        assert_eq!(
            edit(&paths, &json!({"action":"list"})).unwrap()["lists"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
}
