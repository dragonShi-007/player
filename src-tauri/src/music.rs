//! Local playlist and file operations. Linked originals are never deletion targets.
use crate::error::{AppError, AppResult};
use crate::paths::AppPaths;
use crate::store::{read_json_file, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const SUBTITLE_LIMIT: u64 = 16 * 1024 * 1024;
const MUSIC_LIBRARY_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ImportMode {
    Link,
    Copy,
    Move,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioLyricsFile {
    extension: String,
    content: String,
}

pub fn find_lyrics_sidecar(path: &Path) -> AppResult<Option<AudioLyricsFile>> {
    for extension in LYRIC_EXTENSIONS {
        let Some(resolved) = lyric_sidecar(path, extension)? else {
            continue;
        };
        let content = fs::read_to_string(&resolved)
            .map_err(|_| AppError::invalid("配套歌词无法读取，请使用 UTF-8 编码"))?;
        return Ok(Some(AudioLyricsFile {
            extension: extension.to_string(),
            content,
        }));
    }
    Ok(None)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MusicTrack {
    pub path: PathBuf,
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub linked: bool,
}

pub fn music_tracks(paths: &AppPaths) -> AppResult<Vec<MusicTrack>> {
    fs::create_dir_all(paths.music())?;
    let Some(value) = read_json_file(&paths.music_index(), MUSIC_LIBRARY_LIMIT)? else {
        return Ok(Vec::new());
    };
    let tracks: Vec<MusicTrack> = serde_json::from_value(value)?;
    let directory = paths.music().canonicalize()?;
    let extensions: Vec<String> =
        serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
    Ok(tracks
        .into_iter()
        .filter(|track| {
            if !track.path.is_absolute() || !supported(&track.path, &extensions) {
                return false;
            }
            if track.linked {
                // A removable drive can be offline. Keep the entry in the index, but
                // only expose existing canonical regular files to the player.
                return true;
            }
            track
                .path
                .parent()
                .and_then(|p| p.canonicalize().ok())
                .as_ref()
                == Some(&directory)
                && match fs::symlink_metadata(&track.path) {
                    Ok(meta) => meta.is_file(),
                    Err(err) => err.kind() == std::io::ErrorKind::NotFound,
                }
        })
        .collect())
}

pub fn available(track: &MusicTrack) -> bool {
    fs::symlink_metadata(&track.path).is_ok_and(|m| m.is_file())
        && track.path.canonicalize().is_ok_and(|p| p == track.path)
}

fn supported(path: &Path, extensions: &[String]) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|ext| {
            extensions
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(ext))
        })
}

pub(crate) fn save_music_tracks(paths: &AppPaths, tracks: &[MusicTrack]) -> AppResult<()> {
    let bytes = serde_json::to_vec_pretty(tracks)?;
    if bytes.len() as u64 > MUSIC_LIBRARY_LIMIT {
        return Err(AppError::invalid("歌单已达到大小上限，请先移出部分歌曲"));
    }
    write_atomic(&paths.music_index(), &bytes)
}

const LYRIC_EXTENSIONS: [&str; 4] = ["lrc", "srt", "vtt", "json"];

fn lyric_sidecar(path: &Path, extension: &str) -> AppResult<Option<PathBuf>> {
    let candidate = path.with_extension(extension);
    let metadata = match fs::symlink_metadata(&candidate) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if metadata.len() > SUBTITLE_LIMIT {
        return Err(AppError::invalid("配套歌词文件不能超过 16 MB"));
    }
    // 同名 JSON 也可能是音乐库索引或用户自己的元数据，不随歌曲移动或删除。
    if extension == "json" {
        let text = fs::read_to_string(&candidate)?;
        let Ok(data) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
            return Ok(None);
        };
        if !data["language"].is_string() || !data["segments"].is_array() {
            return Ok(None);
        }
    }
    Ok(Some(candidate))
}

fn audio_sidecars(path: &Path) -> AppResult<Vec<PathBuf>> {
    LYRIC_EXTENSIONS
        .iter()
        .filter_map(|extension| lyric_sidecar(path, extension).transpose())
        .collect()
}

fn music_target(directory: &Path, source: &Path, tracks: &[MusicTrack]) -> AppResult<PathBuf> {
    let file_name = source
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| AppError::invalid("音频文件名无法识别"))?;
    let stem = source
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| AppError::invalid("音频文件名无法识别"))?;
    let extension = source
        .extension()
        .and_then(|value| value.to_str())
        .ok_or_else(|| AppError::invalid("音频格式无法识别"))?;
    // 歌词按主文件名匹配。即便音频扩展名不同，也不能共享主文件名。
    let mut occupied = std::collections::HashSet::from([String::from("library")]);
    // Offline entries still own their names. Never bind an unrelated import to one.
    for track in tracks.iter().filter(|t| t.path.parent() == Some(directory)) {
        if let Some(stem) = track.path.file_stem() {
            occupied.insert(stem.to_string_lossy().to_lowercase());
        }
    }
    for entry in fs::read_dir(directory)? {
        if let Some(name) = entry?.path().file_stem().and_then(|name| name.to_str()) {
            occupied.insert(name.to_lowercase());
        }
    }
    for suffix in 1_u32.. {
        let name = if suffix == 1 {
            file_name.to_owned()
        } else {
            format!("{stem} ({suffix}).{extension}")
        };
        let target = directory.join(name);
        if !occupied.contains(&target.file_stem().unwrap().to_string_lossy().to_lowercase())
            && !target.try_exists()?
            && LYRIC_EXTENSIONS
                .iter()
                .all(|ext| !target.with_extension(ext).exists())
        {
            return Ok(target);
        }
    }
    Err(AppError::unavailable("无法为这首音乐分配文件名"))
}

fn music_track(path: PathBuf) -> AppResult<MusicTrack> {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| AppError::invalid("音频文件名无法识别"))?
        .to_owned();
    let title = path
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| AppError::invalid("音频文件名无法识别"))?
        .to_owned();
    Ok(MusicTrack {
        path,
        name,
        title,
        linked: false,
    })
}

// Check the directory, not just the playlist. Another format of this song may
// still need its lyrics after it was removed from the playlist.
fn shared_lyrics(path: &Path) -> AppResult<bool> {
    let extensions: Vec<String> =
        serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
    let stem = path.file_stem().unwrap().to_string_lossy().to_lowercase();
    for entry in fs::read_dir(path.parent().unwrap())? {
        let candidate = entry?.path();
        if candidate != path
            && supported(&candidate, &extensions)
            && candidate
                .file_stem()
                .is_some_and(|s| s.to_string_lossy().to_lowercase() == stem)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn copy_music_file(source: &Path, target: &Path) -> AppResult<()> {
    let mut input = fs::File::open(source)?;
    let mut output = fs::File::create_new(target)?;
    if let Err(error) = std::io::copy(&mut input, &mut output).and_then(|_| output.sync_all()) {
        drop(output);
        let _ = fs::remove_file(target);
        return Err(error.into());
    }
    Ok(())
}

fn move_music_file(source: &Path, target: &Path) -> AppResult<()> {
    // A hard link never replaces an existing file. Fall back to copying for
    // cross-volume transfers and filesystems that don't support hard links.
    if fs::hard_link(source, target).is_err() {
        copy_music_file(source, target)?;
    }
    if let Err(error) = fs::remove_file(source) {
        let _ = fs::remove_file(target);
        return Err(error.into());
    }
    Ok(())
}

// Finder may submit a whole album at once. Validate the entire selection
// before changing the index, then write once and return playback order.
pub fn link_batch(paths: &AppPaths, files: &[PathBuf]) -> AppResult<Vec<MusicTrack>> {
    if files.is_empty() || files.len() > 1000 {
        return Err(AppError::invalid("请选择 1 至 1000 首歌曲"));
    }
    let extensions: Vec<String> =
        serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
    let mut tracks = music_tracks(paths)?;
    let directory = paths.music().canonicalize()?;
    let mut index: std::collections::HashMap<_, _> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| (t.path.clone(), i))
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut selected = Vec::new();
    let original = tracks.len();
    for file in files {
        if !file.is_absolute()
            || !supported(file, &extensions)
            || !fs::symlink_metadata(file)?.is_file()
        {
            return Err(AppError::invalid("请选择本地音乐原文件"));
        }
        let source = file.canonicalize()?;
        if !seen.insert(source.clone()) {
            continue;
        }
        let track = if let Some(&i) = index.get(&source) {
            tracks[i].clone()
        } else {
            let mut track = music_track(source.clone())?;
            track.linked = source.parent() != Some(directory.as_path());
            index.insert(source, tracks.len());
            tracks.push(track.clone());
            track
        };
        selected.push(track);
    }
    if tracks.len() != original {
        save_music_tracks(paths, &tracks)?;
    }
    Ok(selected)
}

pub fn import(paths: &AppPaths, path: &Path, mode: ImportMode) -> AppResult<MusicTrack> {
    import_with(paths, path, mode, |tracks, _| {
        save_music_tracks(paths, tracks)
    })
}

fn audio_source(path: &Path) -> AppResult<PathBuf> {
    let extensions: Vec<String> =
        serde_json::from_str(include_str!("../../src/learning/audio-extensions.json"))?;
    if !path.is_absolute()
        || !supported(path, &extensions)
        || !fs::symlink_metadata(path)?.is_file()
    {
        return Err(AppError::invalid("请选择本地音乐原文件"));
    }
    path.canonicalize().map_err(Into::into)
}

pub(crate) fn relocate(
    paths: &AppPaths,
    tracks: &mut [MusicTrack],
    old: &Path,
    file: &Path,
) -> AppResult<MusicTrack> {
    let index = selected_track(tracks, old)?;
    if old.try_exists()? {
        return Err(AppError::invalid("原文件已恢复，请刷新音乐库"));
    }
    let path = audio_source(file)?;
    if tracks.iter().any(|t| t.path == path) {
        return Err(AppError::invalid("此文件已在音乐库中"));
    }
    let mut track = music_track(path)?;
    track.linked = track.path.parent() != Some(paths.music().canonicalize()?.as_path());
    tracks[index] = track.clone();
    Ok(track)
}

// The native library can commit playlist references together with the index.
// If either write fails, roll back the media and sidecar transfers too.
pub(crate) fn import_with(
    paths: &AppPaths,
    path: &Path,
    mode: ImportMode,
    commit: impl FnOnce(&[MusicTrack], &MusicTrack) -> AppResult<()>,
) -> AppResult<MusicTrack> {
    let source = audio_source(path)?;
    let mut tracks = music_tracks(paths)?;
    let directory = paths.music().canonicalize()?;
    let inside = source.parent() == Some(directory.as_path());
    let position = tracks.iter().position(|track| track.path == source);
    if let Some(i) = position {
        let existing = &tracks[i];
        if mode == ImportMode::Link || inside {
            return Ok(existing.clone());
        }
        // Upgrade an existing reference to a managed copy without duplicating it.
        tracks.retain(|track| track.path != source);
    }
    if mode == ImportMode::Link || inside {
        let mut track = music_track(source)?;
        track.linked = !inside;
        tracks.push(track.clone());
        commit(&tracks, &track)?;
        return Ok(track);
    }
    let target = music_target(&directory, &source, &tracks)?;
    let track = music_track(target.clone())?;
    let sidecars = audio_sidecars(&source)?;
    let moving = mode == ImportMode::Move;
    let move_lyrics = moving && !sidecars.is_empty() && !shared_lyrics(&source)?;
    let transfers = std::iter::once((source, target.clone(), moving)).chain(
        sidecars.into_iter().map(|origin| {
            let destination = target.with_extension(origin.extension().unwrap());
            (origin, destination, move_lyrics)
        }),
    );
    let mut done = Vec::new();
    let result: AppResult<()> = (|| {
        for (from, to, moving) in transfers {
            if moving {
                move_music_file(&from, &to)?;
            } else {
                copy_music_file(&from, &to)?;
            }
            done.push((from, to, moving));
        }
        tracks.insert(position.unwrap_or(tracks.len()), track.clone());
        commit(&tracks, &track)
    })();
    if let Err(error) = result {
        let mut restored = true;
        for (from, to, moving) in done.into_iter().rev() {
            restored &= if moving {
                move_music_file(&to, &from).is_ok()
            } else {
                fs::remove_file(to).is_ok()
            };
        }
        if !restored {
            return Err(AppError::internal(
                "导入失败，部分文件保留在应用音乐库中，请检查原目录和音乐库",
            ));
        }
        return Err(error);
    }
    Ok(track)
}

fn deletion_targets(paths: &AppPaths, track: &MusicTrack) -> AppResult<Vec<PathBuf>> {
    let path = &track.path;
    if track.linked
        || path.canonicalize()?.parent() != Some(paths.music().canonicalize()?.as_path())
        || !fs::symlink_metadata(path)?.is_file()
    {
        return Err(AppError::invalid("只能删除应用音乐目录中的歌曲"));
    }
    let mut files = vec![path.clone()];
    if !shared_lyrics(path)? {
        files.extend(audio_sidecars(path)?);
    }
    Ok(files)
}

fn file_names(files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|file| file.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

fn selected_track(tracks: &[MusicTrack], path: &Path) -> AppResult<usize> {
    tracks
        .iter()
        .position(|track| track.path == path)
        .ok_or_else(|| AppError::not_found("这首音乐已不在本地歌单中"))
}

pub fn deletion_files(paths: &AppPaths, path: &Path) -> AppResult<Vec<String>> {
    let tracks = music_tracks(paths)?;
    let selected = selected_track(&tracks, path)?;
    Ok(file_names(&deletion_targets(paths, &tracks[selected])?))
}

pub fn remove(paths: &AppPaths, path: &Path, confirmed: Option<Vec<String>>) -> AppResult<()> {
    let mut tracks = music_tracks(paths)?;
    let index = selected_track(&tracks, path)?;
    let track = tracks.remove(index);
    let Some(confirmed) = confirmed else {
        return save_music_tracks(paths, &tracks);
    };
    // Never construct a deletion path from a name supplied by the webview.
    let files = deletion_targets(paths, &track)?;
    if confirmed != file_names(&files) {
        return Err(AppError::invalid(
            "歌曲或配套歌词已变化，请重新确认要删除的文件",
        ));
    }
    save_music_tracks(paths, &tracks)?;
    if let Err(error) = fs::remove_file(&files[0]) {
        tracks.insert(index, track);
        save_music_tracks(paths, &tracks)?;
        return Err(error.into());
    }
    for file in &files[1..] {
        fs::remove_file(file)
            .map_err(|_| AppError::internal("歌曲已删除，部分配套歌词未能删除"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, AppPaths, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(root.path().join("data"), root.path().join("runtime"));
        let source = root.path().join("测试 #1.mp3");
        fs::write(&source, b"original audio").unwrap();
        fs::write(source.with_extension("lrc"), b"lyrics").unwrap();
        fs::write(source.with_extension("json"), b"{}").unwrap();
        (root, paths, source)
    }

    #[test]
    fn linked_original_survives_restart_offline_disk_and_removal() {
        let (_root, paths, source) = fixture();
        let track = import(&paths, &source, ImportMode::Link).unwrap();
        assert!(track.linked && available(&track));
        assert_eq!(track.path, source.canonicalize().unwrap());
        assert_eq!(music_tracks(&paths).unwrap(), vec![track.clone()]);
        assert!(deletion_files(&paths, &track.path).is_err());
        assert!(remove(&paths, &track.path, Some(vec![track.name.clone()])).is_err());
        let offline = source.with_extension("offline");
        fs::rename(&source, &offline).unwrap();
        assert!(!available(&music_tracks(&paths).unwrap()[0]));
        fs::rename(offline, &source).unwrap();
        assert!(available(&music_tracks(&paths).unwrap()[0]));
        remove(&paths, &track.path, None).unwrap();
        assert!(music_tracks(&paths).unwrap().is_empty());
        assert!(source.exists() && source.with_extension("lrc").exists());
    }

    #[test]
    fn managed_copy_preserves_source_and_can_be_unlisted_without_deleting() {
        let (_root, paths, source) = fixture();
        import(&paths, &source, ImportMode::Link).unwrap();
        let track = import(&paths, &source, ImportMode::Copy).unwrap();
        assert!(!track.linked);
        assert_eq!(music_tracks(&paths).unwrap(), vec![track.clone()]);
        assert_eq!(fs::read(&track.path).unwrap(), b"original audio");
        assert!(track.path.with_extension("lrc").exists());
        assert!(!track.path.with_extension("json").exists());
        remove(&paths, &track.path, None).unwrap();
        assert!(music_tracks(&paths).unwrap().is_empty());
        for path in [source, track.path] {
            assert!(path.is_file() && path.with_extension("lrc").is_file());
        }
    }

    #[test]
    fn deletion_rechecks_the_exact_list_and_keeps_unrelated_json() {
        let (_root, paths, source) = fixture();
        let track = import(&paths, &source, ImportMode::Move).unwrap();
        assert!(!source.exists() && !source.with_extension("lrc").exists());
        assert!(source.with_extension("json").exists());
        let path = &track.path;
        let confirmed = deletion_files(&paths, path).unwrap();
        assert_eq!(confirmed, ["测试 #1.mp3", "测试 #1.lrc"]);
        fs::write(path.with_extension("srt"), b"new lyrics").unwrap();
        fs::write(path.with_extension("json"), b"{}").unwrap();
        assert!(remove(&paths, path, Some(confirmed)).is_err());
        assert!(path.exists() && path.with_extension("lrc").exists());
        let updated = deletion_files(&paths, path).unwrap();
        assert_eq!(updated, ["测试 #1.mp3", "测试 #1.lrc", "测试 #1.srt"]);
        remove(&paths, path, Some(updated)).unwrap();
        assert!(
            !path.exists()
                && !path.with_extension("srt").exists()
                && !path.with_extension("lrc").exists()
        );
        assert!(path.with_extension("json").exists());
    }

    #[test]
    fn moving_and_deleting_preserve_shared_lyrics_even_for_unlisted_files() {
        let (_root, paths, source) = fixture();
        fs::write(source.with_extension("flac"), b"other audio").unwrap();
        let track = import(&paths, &source, ImportMode::Move).unwrap();
        assert!(source.with_extension("lrc").exists());
        let path = &track.path;
        fs::write(path.with_extension("aac"), b"unlisted").unwrap();
        let confirmed = deletion_files(&paths, path).unwrap();
        assert_eq!(confirmed, [track.name]);
        remove(&paths, path, Some(confirmed)).unwrap();
        assert!(path.with_extension("lrc").exists() && path.with_extension("aac").exists());
    }

    #[test]
    fn transfers_never_clobber_an_existing_file() {
        let (_root, _, source) = fixture();
        let existing = source.with_extension("lrc");
        assert!(copy_music_file(&source, &existing).is_err());
        assert!(move_music_file(&source, &existing).is_err());
        assert_eq!(fs::read(source).unwrap(), b"original audio");
        assert_eq!(fs::read(existing).unwrap(), b"lyrics");
    }

    #[test]
    fn music_import_avoids_existing_audio_and_lyric_names() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("song.mp3");
        fs::write(directory.path().join("song.mp3"), b"existing audio").unwrap();
        fs::write(directory.path().join("song (2).lrc"), b"existing lyrics").unwrap();
        let target = music_target(directory.path(), &source, &[]).unwrap();
        assert_eq!(target.file_name().unwrap(), "song (3).mp3");
    }

    #[test]
    fn music_import_separates_formats_and_preserves_unrelated_json() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::write(root.join("Song.flac"), b"audio").unwrap();
        assert_eq!(
            music_target(root, Path::new("song.mp3"), &[]).unwrap(),
            root.join("song (2).mp3")
        );
        assert_eq!(
            music_target(root, Path::new("library.mp3"), &[]).unwrap(),
            root.join("library (2).mp3")
        );
        let track = root.join("library.mp3");
        fs::write(root.join("library.json"), b"[]").unwrap();
        assert!(audio_sidecars(&track).unwrap().is_empty());
        assert!(find_lyrics_sidecar(&track).unwrap().is_none());
        fs::write(
            root.join("library.json"),
            r#"{"language":"zh","segments":[]}"#,
        )
        .unwrap();
        assert_eq!(
            audio_sidecars(&track).unwrap(),
            vec![root.join("library.json")]
        );
    }

    #[test]
    fn missing_managed_names_are_reserved_and_relink_cannot_steal_another_track() {
        let (_root, paths, original) = fixture();
        let first = import(&paths, &original, ImportMode::Copy).unwrap();
        fs::remove_file(&first.path).unwrap();
        fs::remove_file(first.path.with_extension("lrc")).unwrap();
        let second = import(&paths, &original, ImportMode::Copy).unwrap();
        assert_ne!(second.path, first.path);
        let mut library = music_tracks(&paths).unwrap();
        assert_eq!(library.len(), 2);
        assert!(!available(&library[0]) && available(&library[1]));
        assert!(relocate(&paths, &mut library, &first.path, &second.path).is_err());
        let repaired = relocate(&paths, &mut library, &first.path, &original).unwrap();
        assert!(repaired.linked && available(&repaired));
        assert!(import(&paths, &original.with_extension("json"), ImportMode::Move).is_err());
        assert!(original.with_extension("json").exists());
    }

    #[test]
    fn moved_music_leaves_a_complete_copy_in_the_library() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.mp3");
        let target = directory.path().join("library.mp3");
        fs::write(&source, b"audio bytes").unwrap();
        move_music_file(&source, &target).unwrap();
        assert!(!source.exists());
        assert_eq!(fs::read(target).unwrap(), b"audio bytes");
    }

    #[test]
    fn music_playlist_persists_only_files_inside_its_library_directory() {
        let directory = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(
            directory.path().join("data"),
            directory.path().join("runtime"),
        );
        fs::create_dir_all(paths.music()).unwrap();
        let inside = paths.music().join("inside.mp3");
        let outside = directory.path().join("outside.mp3");
        fs::write(&inside, b"audio").unwrap();
        fs::write(&outside, b"audio").unwrap();
        let track = music_track(inside).unwrap();
        save_music_tracks(&paths, std::slice::from_ref(&track)).unwrap();
        assert_eq!(music_tracks(&paths).unwrap(), vec![track]);
        let hostile = MusicTrack {
            path: outside,
            name: "outside.mp3".into(),
            title: "outside".into(),
            linked: false,
        };
        save_music_tracks(&paths, &[hostile]).unwrap();
        assert!(music_tracks(&paths).unwrap().is_empty());
    }

    #[test]
    fn finds_only_same_name_sidecars_in_the_audio_directory() {
        let directory = tempfile::tempdir().unwrap();
        let audio = directory.path().join("song.mp3");
        fs::write(&audio, b"audio").unwrap();
        fs::write(directory.path().join("song.lrc"), "[00:01.00]Hello").unwrap();
        fs::write(directory.path().join("other.srt"), "wrong").unwrap();
        let lyrics = find_lyrics_sidecar(&audio).unwrap().unwrap();
        assert_eq!(lyrics.extension, "lrc");
        assert_eq!(lyrics.content, "[00:01.00]Hello");
        fs::remove_file(directory.path().join("song.lrc")).unwrap();
        assert!(find_lyrics_sidecar(&audio).unwrap().is_none());
    }

    #[test]
    fn music_import_keeps_every_supported_sidecar_for_the_same_track() {
        let directory = tempfile::tempdir().unwrap();
        let audio = directory.path().join("song.mp3");
        fs::write(&audio, b"audio").unwrap();
        fs::write(directory.path().join("song.lrc"), "[00:01.00]Lyrics").unwrap();
        fs::write(directory.path().join("song.srt"), "1\nsubtitle").unwrap();
        fs::write(directory.path().join("other.vtt"), "WEBVTT").unwrap();
        let sidecars = audio_sidecars(&audio).unwrap();
        assert_eq!(sidecars.len(), 2);
        assert!(sidecars
            .iter()
            .all(|path| path.file_stem().unwrap() == "song"));
    }
}
