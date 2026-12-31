// Public videos only. Search the actual playback document, including edits,
// without writing a second transcript or keeping an index after a vault move.
use crate::{ai::Source, paths::AppPaths, video_library::Roots, *};
use std::path::PathBuf;

fn file(source: &Source) -> Option<PathBuf> {
    Some(
        source
            .folder
            .as_ref()?
            .join(format!("study-{}.json", source.track?)),
    )
}
pub fn bookmarks(source: &Source) -> Vec<u64> {
    file(source)
        .and_then(|path| store::read_json_file(&path, 256 << 10).ok().flatten())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}
pub fn toggle(source: &Source, paths: &AppPaths, req: &Value) -> AppResult<Value> {
    let ms = req["ms"]
        .as_u64()
        .filter(|t| *t <= 360_000_000)
        .ok_or_else(mpv::failed)?;
    let path = file(source).ok_or_else(vault::locked)?;
    let id = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .ok_or_else(mpv::failed)?;
    let item = Roots::load(paths)?.open(id)?;
    if item.path != source.path || Some(item.track()) != source.track {
        return Err(mpv::failed());
    }
    let mut marks = bookmarks(source);
    if marks.contains(&ms) {
        marks.retain(|&v| v != ms);
    } else {
        if marks.len() >= 10000 {
            return Err(AppError::invalid("当前音轨收藏已满"));
        }
        marks.push(ms);
    }
    store::write_atomic(&path, &serde_json::to_vec(&marks)?)?;
    Ok(json!({"bookmarks":marks}))
}

pub fn search(paths: &AppPaths, req: &Value) -> AppResult<Value> {
    let ids = req["ids"]
        .as_array()
        .filter(|v| v.len() <= 12)
        .ok_or_else(mpv::failed)?;
    let query = req["query"].as_str().unwrap_or("").trim().to_lowercase();
    if query.is_empty() || query.chars().count() > 128 {
        return Err(AppError::invalid("请输入 1 至 128 个字"));
    }
    let roots = Roots::load(paths)?;
    let mut hits = Vec::new();
    for id in ids.iter().filter_map(Value::as_str) {
        let Ok(item) = roots.open(id) else { continue };
        let track = item.track();
        let source = Source {
            path: item.path,
            folder: Some(item.folder),
            track: Some(track),
        };
        let doc = source.captions(paths);
        let Some(rows) = doc["segments"].as_array() else {
            continue;
        };
        for row in rows {
            let Some(time) = row["start"].as_f64().filter(|v| *v >= 0.) else {
                continue;
            };
            let text = row["text"]
                .as_str()
                .filter(|v| !v.is_empty())
                .or_else(|| row["en"].as_str())
                .unwrap_or_default();
            let zh = row["zh"].as_str().unwrap_or_default();
            if ![text, zh].iter().any(|v| v.to_lowercase().contains(&query)) {
                continue;
            }
            let excerpt = |s: &str| s.chars().take(280).collect::<String>();
            hits.push(json!({"id":id,"start":time,"text":excerpt(text),"zh":if zh==text {String::new()} else {excerpt(zh)}}));
            if hits.len() >= 200 {
                return Ok(json!({"hits":hits}));
            }
        }
    }
    Ok(json!({"hits":hits}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lookup_uses_edits_and_bookmarks_follow_owned_sidecars() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("data"), dir.path().into());
        let path = dir.path().join("video.mkv");
        std::fs::write(&path, b"sample").unwrap();
        let mut item = Roots::load(&paths).unwrap().stage(&paths, &path).unwrap();
        let info = item.commit(None, 0, 50.).unwrap();
        let source = Source {
            path: item.path.clone(),
            folder: Some(item.folder.clone()),
            track: Some(0),
        };
        let id = &info["id"];
        let query = |term: &str| {
            search(&paths, &json!({"ids":[id,"../vault"],"query":term})).unwrap()["hits"].clone()
        };
        let original = json!({"segments":[{"start":1,"end":3,"text":"old words"}]});
        source
            .cache(&paths)
            .unwrap()
            .snapshot(&original, "en")
            .unwrap();
        assert_eq!(query("OLD")[0]["start"], 1.0);
        editing::save(
            &source,
            &paths,
            &json!([{"start":4,"end":6,"text":"new phrase","zh":"新台词"}]),
        )
        .unwrap();
        assert_eq!(query("old"), json!([]));
        assert_eq!(query("台词")[0]["start"], 4.0);
        assert_eq!(query("PHRASE")[0]["id"], *id);
        toggle(&source, &paths, &json!({"ms":4000})).unwrap();
        assert_eq!(bookmarks(&source), vec![4000]);
        assert!(video_library::sidecars(&item.folder)
            .unwrap()
            .contains(&file(&source).unwrap()));
        toggle(&source, &paths, &json!({"ms":4000})).unwrap();
        assert!(bookmarks(&source).is_empty());
        std::fs::rename(&item.folder, dir.path().join("removed")).unwrap();
        assert_eq!(query("台词"), json!([]));
    }
}
