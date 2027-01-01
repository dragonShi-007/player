// Manual edits are separate from the AI journal and external lyric files.
// Library edits live alongside other owned sidecars and follow vault transfers.
use crate::{ai::Source, paths::AppPaths, video_library::Roots, *};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
const MAX: u64 = 16 << 20;

fn file(source: &Source, paths: &AppPaths) -> AppResult<PathBuf> {
    if let (Some(folder), Some(track)) = (&source.folder, source.track) {
        let id = folder
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(mpv::failed)?;
        let current = Roots::load(paths)?.open(id)?;
        if current.path != source.path || &current.folder != folder {
            return Err(AppError::invalid("原片已变化"));
        }
        Ok(folder.join(format!("edited-{track}.json")))
    } else {
        Ok(paths.music().join("corrections").join(format!(
            "{}.json",
            transcript_cache::playback_id(&source.path)?
        )))
    }
}

#[derive(Serialize, Deserialize)]
struct Word {
    text: String,
    start: f64,
    end: f64,
}

#[derive(Serialize, Deserialize)]
struct Row {
    start: f64,
    end: f64,
    text: String,
    #[serde(default)]
    zh: String,
    #[serde(
        default,
        rename = "nonSpeech",
        skip_serializing_if = "std::ops::Not::not"
    )]
    non_speech: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    words: Vec<Word>,
}

pub fn read(source: &Source, paths: &AppPaths) -> AppResult<Option<Value>> {
    store::read_json_file(&file(source, paths)?, MAX)
}
pub fn save(source: &Source, paths: &AppPaths, segments: &Value) -> AppResult<()> {
    let data = validated(segments)?;
    store::write_atomic(&file(source, paths)?, &data)
}

pub(crate) fn validated(segments: &Value) -> AppResult<Vec<u8>> {
    let rows: Vec<Row> = serde_json::from_value(segments.clone())?;
    if rows.is_empty() || rows.len() > 30000 {
        return Err(AppError::invalid("请保留 1 至 30000 行文字"));
    }
    let mut last = 0.;
    for row in &rows {
        if row.start < last
            || row.end <= row.start
            || row.end > 360000.
            || row.text.trim().is_empty()
            || row.text.chars().count() > 6000
            || row.zh.chars().count() > 6000
        {
            return Err(AppError::invalid("请检查文字长度、时间顺序及重叠区间"));
        }
        let mut remaining = row.text.as_str();
        let mut cursor = row.start;
        for word in &row.words {
            if word.text.trim().is_empty()
                || word.start < cursor
                || word.end <= word.start
                || word.end > row.end
            {
                return Err(AppError::invalid("逐字时间超出歌词区间或重叠"));
            }
            let (_, tail) = remaining
                .split_once(&word.text)
                .ok_or_else(|| AppError::invalid("逐字时间与原文不匹配"))?;
            remaining = tail;
            cursor = word.end;
        }
        last = row.end;
    }
    let data = serde_json::to_vec(&json!({"edited":true,"segments":rows}))?;
    if data.len() as u64 > MAX {
        return Err(AppError::invalid("字幕文件超过 16 MB"));
    }
    Ok(data)
}
pub fn reset(source: &Source, paths: &AppPaths) -> AppResult<()> {
    let path = file(source, paths)?;
    if path.try_exists()? {
        std::fs::remove_file(path)?
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timed_words_survive_song_edits_and_bad_timings_do_not_replace_them() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().join("data"), temp.path().into());
        let path = temp.path().join("track.wav");
        std::fs::write(&path, b"audio").unwrap();
        let song = Source {
            path,
            folder: None,
            track: None,
        };
        let rows = json!([{"text":"测试","zh":"","start":1,"end":3,"words":[
            {"text":"测","start":1,"end":1.5},{"text":"试","start":2,"end":3}
        ]}]);
        save(&song, &paths, &rows).unwrap();
        for invalid in [
            json!({"text":"试","start":1,"end":2}),
            json!({"text":"试","start":2,"end":4}),
            json!({"text":"错","start":2,"end":3}),
        ] {
            let mut wrong = rows.clone();
            wrong[0]["words"][1] = invalid;
            assert!(save(&song, &paths, &wrong).is_err());
        }
        assert_eq!(
            song.captions(&paths)["segments"][0]["words"][1]["text"],
            "试"
        );
    }

    #[test]
    fn corrections_survive_rename_and_vault_round_trip() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().join("data"), temp.path().into());
        let roots = Roots::load(&paths).unwrap();
        let input = temp.path().join("movie.mkv");
        std::fs::write(&input, b"video").unwrap();
        let mut item = roots.stage(&paths, &input).unwrap();
        let row = item.commit(None, 0, 5.).unwrap();
        let id = row["id"].as_str().unwrap();
        let source = Source {
            path: item.path.clone(),
            folder: Some(item.folder.clone()),
            track: Some(0),
        };
        let cues = json!([{"start":0,"end":1.3,"text":"Hello","zh":"校对内容"}]);
        save(&source, &paths, &cues).unwrap();
        assert!(save(&source, &paths, &json!([{"start":3,"end":1,"text":"bad"}])).is_err());
        roots
            .change(
                id,
                row["fileSignature"].as_str().unwrap(),
                &json!({"action":"edit","stem":"renamed","organization":{}}),
            )
            .unwrap();
        let movie = roots.open(id).unwrap();
        let root = vault::location::current(&paths).unwrap();
        let (key, stamp) = vault::authenticate(
            &root,
            zeroize::Zeroizing::new("longer-password".into()),
            true,
        )
        .unwrap();
        let source = vault::Source::new(&paths, &movie.path, Some(id)).unwrap();
        let staged = vault::stage(&root, source, &key, json!({}), |_| Ok(())).unwrap();
        let private_id = staged.movie.id.clone();
        assert!(staged.commit(&root, stamp, |_| Ok(())).unwrap());
        assert!(!movie.folder.join("edited-0.json").exists());
        let encrypted = vault::Movie::open(&root, &private_id, &key).unwrap();
        assert_eq!(
            encrypted.captions(&key).unwrap()["edited-0.json"]["segments"][0]["zh"],
            "校对内容"
        );
        let result = encrypted
            .prepare_restore(&paths, &key, |_| Ok(()))
            .unwrap()
            .publish()
            .unwrap();
        let restored = roots.open(result["item"]["id"].as_str().unwrap()).unwrap();
        let source = Source {
            path: restored.path,
            folder: Some(restored.folder),
            track: Some(0),
        };
        assert_eq!(source.captions(&paths)["segments"][0]["zh"], "校对内容");
        reset(&source, &paths).unwrap();
        assert!(read(&source, &paths).unwrap().is_none());
    }
}
