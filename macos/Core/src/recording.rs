//! The camera writes only to this local inbox. Publish completed movies using
//! the normal video library transaction, without waiting behind AI jobs.
use crate::{mpv, paths::AppPaths, video_library::Roots, AppError, AppResult};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

fn inbox(paths: &AppPaths) -> AppResult<PathBuf> {
    let dir = paths.data.join("recordings");
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(&dir) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    if !dir.symlink_metadata()?.is_dir() {
        return Err(AppError::invalid("录像暂存目录无效"));
    }
    Ok(dir)
}

fn camera_name(name: &str) -> bool {
    let Some(stem) = name
        .strip_prefix("录像 ")
        .and_then(|n| n.strip_suffix(".mov"))
    else {
        return false;
    };
    let Some((stamp, id)) = stem.rsplit_once(' ') else {
        return false;
    };
    stamp.len() == 19
        && stamp
            .bytes()
            .zip(b"0000-00-00 00.00.00")
            .all(|(b, &expected)| {
                if expected == b'0' {
                    b.is_ascii_digit()
                } else {
                    b == expected
                }
            })
        && id.len() == 8
        && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn pending(paths: &AppPaths) -> AppResult<Value> {
    let dir = inbox(paths)?;
    let mut files = vec![];
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string() {
            if camera_name(&name) && entry.file_type()?.is_file() {
                files.push(name);
            }
        }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    Ok(json!({"directory":dir,"files":files}))
}

pub struct Import {
    pub paths: AppPaths,
    pub name: String,
}

impl Import {
    pub fn save(&self) -> AppResult<Value> {
        save(&self.paths, &self.name)
    }
}

fn save(paths: &AppPaths, name: &str) -> AppResult<Value> {
    if !camera_name(name) {
        return Err(AppError::invalid("录像文件名无效"));
    }
    let original = inbox(paths)?.join(name);
    let metadata = original.symlink_metadata()?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(AppError::invalid("没有可保存的录像数据"));
    }
    let roots = Roots::load(paths)?;
    let mut item = roots.stage(paths, &original)?;
    let info = crate::queue::inspect_video(&item.path)?;
    if !info["tracks"]
        .as_array()
        .is_some_and(|tracks| !tracks.is_empty())
    {
        return Err(AppError::invalid("未检测到麦克风音轨，已保留原始文件"));
    }
    item.commit(None, 0, info["duration"].as_f64().ok_or_else(mpv::failed)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MOVIE: &str = "录像 2026-10-20 09.01.00 ABCD1234.mov";

    #[test]
    fn only_regular_camera_movies_in_the_inbox_can_be_submitted() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().into(), tmp.path().into());
        let dir = inbox(&paths).unwrap();
        let source = dir.join(MOVIE);
        fs::write(&source, []).unwrap();
        fs::write(dir.join("unrelated.mov"), b"other").unwrap();
        fs::write(tmp.path().join(MOVIE), b"protected").unwrap();
        assert_eq!(pending(&paths).unwrap()["files"], json!([MOVIE]));
        assert!(save(&paths, MOVIE).is_err());
        assert!(save(&paths, "unrelated.mov").is_err());
        assert!(save(&paths, &format!("../{MOVIE}")).is_err());
        assert!(save(&paths, source.to_str().unwrap()).is_err());
        assert!(source.exists());
        assert_eq!(fs::read(tmp.path().join(MOVIE)).unwrap(), b"protected");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_redirected_inbox_and_files() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().into(), tmp.path().into());
        let outside = tempfile::tempdir().unwrap();
        let original = outside.path().join(MOVIE);
        fs::write(&original, b"original").unwrap();
        let link = tmp.path().join("recordings");
        symlink(outside.path(), &link).unwrap();
        assert!(pending(&paths).is_err());
        assert!(save(&paths, MOVIE).is_err());
        fs::remove_file(&link).unwrap();
        symlink(&original, inbox(&paths).unwrap().join(MOVIE)).unwrap();
        assert_eq!(pending(&paths).unwrap()["files"], json!([]));
        assert!(save(&paths, MOVIE).is_err());
        assert_eq!(fs::read(original).unwrap(), b"original");
    }

    #[test]
    fn verified_movie_moves_to_selected_library_and_failures_remain_recoverable() {
        let Some(sample) = std::env::var_os("DAOWAVE_CAMERA_SAMPLE") else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().into(), tmp.path().into());
        let volume = tempfile::tempdir().unwrap();
        Roots::select(&paths, Some(volume.path().into())).unwrap();
        let dest = volume.path().join("Player Videos");
        let source = inbox(&paths).unwrap().join(MOVIE);
        fs::write(&source, b"bad movie").unwrap();
        assert!(save(&paths, MOVIE).is_err());
        assert!(source.exists());
        if let Some(silent) = std::env::var_os("DAOWAVE_SILENT_SAMPLE") {
            fs::copy(silent, &source).unwrap();
            assert!(save(&paths, MOVIE).unwrap_err().message.contains("麦克风"));
            assert!(source.exists());
        }
        assert!(Roots::load(&paths)
            .unwrap()
            .catalog(true)
            .unwrap()
            .is_empty());
        fs::copy(&sample, &source).unwrap();
        fs::rename(&dest, volume.path().join("offline")).unwrap();
        assert!(save(&paths, MOVIE).is_err());
        assert!(source.exists());
        fs::rename(volume.path().join("offline"), &dest).unwrap();
        let row = save(&paths, MOVIE).unwrap();
        assert!(row["duration"].as_f64().unwrap() > 0.);
        let roots = Roots::load(&paths).unwrap();
        let item = roots.open(row["id"].as_str().unwrap()).unwrap();
        assert!(item.path.starts_with(dest));
        assert_eq!(fs::read(&sample).unwrap(), fs::read(&item.path).unwrap());
        assert!(!source.exists() && save(&paths, MOVIE).is_err());
        assert_eq!(pending(&paths).unwrap()["files"], json!([]));
        assert_eq!(roots.catalog(false).unwrap().len(), 1);
    }
}
