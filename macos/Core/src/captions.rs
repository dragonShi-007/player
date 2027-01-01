//! The queue owns extraction and pairing. Playback only reads the selected
//! journal and the small, per-audio-track menu, never the whole container.
use crate::{
    ai::Source,
    paths::AppPaths,
    store::{read_json_file, write_atomic},
    transcript_cache::Cache,
    worker::{self, Cancel, Outcome},
    *,
};
use std::path::{Path, PathBuf};

const MAX: u64 = 32 << 20;
fn file(s: &Source) -> AppResult<PathBuf> {
    Ok(s.folder.as_ref().ok_or_else(mpv::failed)?.join(format!(
        "selection-{}.json",
        s.track.ok_or_else(mpv::failed)?
    )))
}
pub fn selection(s: &Source) -> Option<Value> {
    read_json_file(&file(s).ok()?, 128 << 10).ok().flatten()
}
fn selected(info: &Value) -> Option<u32> {
    info["selected"]
        .as_u64()
        .and_then(|x| u32::try_from(x).ok())
        .filter(|x| *x > 0)
}
pub fn generated(s: &Source) -> AppResult<()> {
    if let Some(mut meta) = selection(s) {
        meta["selected"] = json!(0);
        write_atomic(&file(s)?, &serde_json::to_vec(&meta)?)?;
    }
    Ok(())
}
pub fn display(s: &Source, paths: &AppPaths) -> Value {
    let meta = selection(s).unwrap_or_default();
    let mut doc = editing::read(s, paths)
        .ok()
        .flatten()
        .or_else(|| {
            let cache = s.cache(paths).ok()?;
            selected(&meta)
                .and_then(|i| cache.caption(Some(i)).load().ok().flatten())
                .or_else(|| cache.for_display(None).ok().flatten())
        })
        .unwrap_or_else(|| json!({}));
    if s.folder.is_some() {
        doc["bookmarks"] = json!(study::bookmarks(s));
    }
    if doc["edited"] == true {
        doc["partial"] = json!(doc["segments"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(pending_translation)));
    }
    if meta.is_object() {
        doc["choices"] = meta["choices"].clone();
        doc["selected"] = meta["selected"].clone();
    }
    doc
}
pub fn private_doc(docs: &Value, track: usize) -> Option<&Value> {
    let id = selected(&docs[format!("selection-{track}.json")])?;
    docs.get(format!("captions-{id}.jsonl"))
}
#[derive(Clone)]
struct Track {
    id: u32,
    label: String,
    language: String,
    rows: Vec<Value>,
    bilingual: bool,
}
fn han(c: char) -> bool {
    matches!(c,'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}')
}
fn chinese(line: &str) -> bool {
    if !line.chars().any(han)
        || line
            .chars()
            .any(|c| matches!(c,'\u{3040}'..='\u{30ff}'|'\u{ac00}'..='\u{d7af}'))
    {
        return false;
    }
    // A Chinese cue label in "[叹气] Help!" is not a Chinese translation.
    // Keep a fully parenthesized Chinese sentence in the original language.
    let mut inside = false;
    let mut foreign = false;
    for c in line.chars() {
        match c {
            '[' | '［' | '【' | '(' | '（' => inside = true,
            ']' | '］' | '】' | ')' | '）' => inside = false,
            _ if inside => (),
            _ if han(c) => return true,
            _ if c.is_alphabetic() => foreign = true,
            _ => (),
        }
    }
    !foreign
}
fn unpack(track: &Value) -> Option<Track> {
    let index = track["index"].as_u64().filter(|i| *i < 64)? as u32 + 1;
    let tag = track["language"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    let hint = match tag.split(['_', '-']).next()? {
        "zho" | "chi" | "cmn" | "yue" | "zh" => "zh",
        "jpn" | "ja" => "ja",
        "kor" => "ko",
        "eng" => "en",
        "fra" | "fre" => "fr",
        "spa" => "es",
        "rus" => "ru",
        "deu" | "ger" => "de",
        "und" | "" => "auto",
        other => other,
    };
    let mut rows = vec![];
    let mut bilingual = false;
    let mut previous = 0.;
    let cues = track["cues"].as_array()?;
    if cues.is_empty() || cues.len() > 30000 {
        return None;
    }
    for cue in cues {
        let (a, b) = (cue["start"].as_f64()?, cue["end"].as_f64()?);
        if a < previous || b <= a || b > 28800. {
            return None;
        }
        previous = b;
        let lines = cue["text"]
            .as_str()?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty());
        let (zh, other): (Vec<_>, Vec<_>) = lines.partition(|s| chinese(s));
        let both = !zh.is_empty()
            && !other.is_empty()
            && other.iter().any(|s| s.chars().any(char::is_alphabetic));
        let is_zh = !both && (hint == "zh" || (hint != "ja" && !zh.is_empty() && other.is_empty()));
        let text = if both {
            other.join(" ")
        } else {
            cue["text"].as_str()?.trim().to_owned()
        };
        let translation = if both {
            zh.join(" ")
        } else if is_zh || !text.chars().any(char::is_alphabetic) {
            text.clone()
        } else {
            String::new()
        };
        bilingual |= both;
        let lang = if is_zh {
            "zh"
        } else if hint == "zh" || hint == "auto" {
            if text.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}')) {
                "ja"
            } else {
                "en"
            }
        } else {
            hint
        };
        rows.push(json!({"id":rows.len(),"start":a,"end":b,"text":text,"zh":translation,
            "language":lang,"translationStatus":if translation.is_empty(){"pending"}else{"translated"}}));
    }
    let language = if rows.iter().all(|r| r["language"] == "zh") {
        "zh"
    } else {
        "mixed"
    };
    let title: String = track["title"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(96)
        .collect();
    Some(Track {
        id: index * 100,
        label: format!("轨道 {index} · {hint} {title}").trim().into(),
        language: language.into(),
        rows,
        bilingual,
    })
}
fn pair(source: &Track, companion: &Track) -> Option<Track> {
    let mut rows = source.rows.clone();
    let mut cursor = 0;
    let mut matched = 0;
    for row in &mut rows {
        if row["zh"] != "" {
            continue;
        }
        let (a, b) = (row["start"].as_f64()?, row["end"].as_f64()?);
        while cursor < companion.rows.len() && companion.rows[cursor]["end"].as_f64()? <= a {
            cursor += 1
        }
        for cue in &companion.rows[cursor..] {
            let (c, d) = (cue["start"].as_f64()?, cue["end"].as_f64()?);
            if c >= b {
                break;
            }
            if b.min(d) - a.max(c) >= 0.6 * (b - a).max(d - c) && cue["zh"] != "" {
                row["zh"] = cue["zh"].clone();
                row["translationStatus"] = json!("translated");
                matched += 1;
                break;
            }
        }
    }
    (matched * 2 >= source.rows.len()).then(|| Track {
        id: source.id + companion.id / 100,
        label: format!("{} + 中文轨道 {}", source.label, companion.id / 100),
        language: "mixed".into(),
        rows,
        bilingual: true,
    })
}
fn choices(data: &Value) -> Vec<Track> {
    let mut tracks: Vec<_> = data["tracks"]
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .filter_map(unpack)
        .collect();
    if let Some(zh) = tracks
        .iter()
        .filter(|t| t.language == "zh")
        .max_by_key(|t| t.rows.len())
    {
        let pairs: Vec<_> = tracks
            .iter()
            .filter(|t| t.language != "zh" && !t.bilingual)
            .filter_map(|t| pair(t, zh))
            .collect();
        tracks.extend(pairs);
    }
    let max = tracks.iter().map(|t| t.rows.len()).max().unwrap_or(0);
    tracks.sort_by_cached_key(|t| {
        std::cmp::Reverse(
            t.rows.len()
                + if t.rows.len() * 5 < max * 2 {
                    0
                } else if t.bilingual {
                    max * 3
                } else if t.language == "zh" {
                    max
                } else {
                    0
                },
        )
    });
    tracks
}
fn extract(paths: &AppPaths, s: &Source, dir: &Path, cancel: &Cancel) -> AppResult<Value> {
    let item = video_library::Roots::load(paths)?.open(
        s.folder
            .as_ref()
            .and_then(|f| f.file_name()?.to_str())
            .ok_or_else(mpv::failed)?,
    )?;
    if item.path != s.path || Some(&item.folder) != s.folder.as_ref() {
        return Err(mpv::failed());
    }
    let signature = item.caption_signature()?;
    let file = item.folder.join("embedded.json");
    let empty = item.folder.join("embedded-empty.json");
    for f in [&file, &empty] {
        if let Some(doc) = read_json_file(f, MAX)? {
            if doc["signature"] == signature && doc["tracks"].is_array() {
                return Ok(doc);
            }
        }
    }
    let args = vec![
        "--portable".into(),
        "--desktop".into(),
        "--embedded-captions".into(),
        "--directory".into(),
        dir.display().to_string(),
        "--input".into(),
        s.path.display().to_string(),
        "--ffmpeg".into(),
        paths.runtime.join("ffmpeg").display().to_string(),
    ];
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let done = rt
        .block_on(async {
            tokio::time::timeout(
                std::time::Duration::from_secs(300),
                worker::run(&ai::program(paths), &args, cancel, |_| {}),
            )
            .await
        })
        .map_err(|_| AppError::unavailable("读取内封字幕超时"))??;
    if matches!(done, Outcome::Cancelled) || cancel.is_cancelled() {
        return Err(AppError::busy("任务已取消"));
    }
    let mut data = read_json_file(&dir.join("tracks.json"), MAX)?.ok_or_else(mpv::failed)?;
    let none = data["tracks"]
        .as_array()
        .ok_or_else(mpv::failed)?
        .is_empty();
    data["signature"] = json!(signature);
    let bytes = serde_json::to_vec(&data)?;
    if bytes.len() as u64 > MAX {
        return Err(AppError::invalid("内封字幕过大"));
    }
    write_atomic(if none { &empty } else { &file }, &bytes)?;
    Ok(data)
}

// A manual selection keeps the original AI log intact. ID zero restores it.
pub fn scan(
    paths: &AppPaths,
    s: &Source,
    dir: &Path,
    cancel: &Cancel,
    choice: Option<u32>,
) -> AppResult<Option<Cache>> {
    let tracks = choices(&extract(paths, s, dir, cancel)?);
    let cache = s.cache(paths)?;
    let menu: Vec<_> = tracks
        .iter()
        .map(|t| json!({"id":t.id,"label":t.label,"bilingual":t.bilingual}))
        .collect();
    let id = match choice {
        Some(i) => i,
        None if cache.for_display(None)?.is_some() || editing::read(s, paths)?.is_some() => 0,
        None => tracks.first().map_or(0, |t| t.id),
    };
    let selected = if id == 0 {
        None
    } else {
        let track = tracks
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| AppError::invalid("字幕轨道不可用"))?;
        let dest = cache.caption(Some(id));
        if dest.load()?.is_none() {
            dest.snapshot(&json!({"segments":track.rows,"version":3,"language":track.language,"origin":"embedded","imported":true}),"auto")?;
        }
        Some(dest)
    };
    write_atomic(
        &file(s)?,
        &serde_json::to_vec(&json!({"choices":menu,"selected":id}))?,
    )?;
    Ok(selected)
}
fn needs_chinese(row: &Value) -> bool {
    let text = row["text"].as_str().unwrap_or("");
    row["zh"].as_str().unwrap_or("").trim().is_empty()
        && !chinese(text)
        && text.chars().any(char::is_alphabetic)
}

fn pending_translation(row: &Value) -> bool {
    row["nonSpeech"] != true && needs_chinese(row)
}

// Use a temporary translation log for a user's draft, separate from AI and
// embedded tracks. Merge only empty translations into an unchanged draft.
pub fn draft_log(s: &Source, dir: &Path, document: &Value) -> AppResult<Cache> {
    let mut data = document.clone();
    for (i, row) in data["segments"]
        .as_array_mut()
        .ok_or_else(mpv::failed)?
        .iter_mut()
        .enumerate()
    {
        row["id"] = json!(i);
        row["language"] = json!(
            if chinese(row["text"].as_str().unwrap_or("")) && row["zh"] == "" {
                "zh"
            } else {
                "auto"
            }
        );
        if !needs_chinese(row) && row["zh"] == "" {
            row["zh"] = row["text"].clone()
        }
        row["translationStatus"] = json!(if pending_translation(row) {
            "pending"
        } else {
            "translated"
        });
    }
    data["version"] = json!(3);
    data["language"] = json!("mixed");
    let log = Cache::library(dir, &s.path, 0)?;
    log.snapshot(&data, "mixed")?;
    Ok(log)
}
pub fn merge_draft(s: &Source, paths: &AppPaths, dir: &Path, original: &Value) -> AppResult<()> {
    let log = Cache::library(dir, &s.path, 0)?
        .load()?
        .ok_or_else(mpv::failed)?;
    let mut rows = original["segments"].clone();
    let mut changed = false;
    for (i, row) in rows
        .as_array_mut()
        .ok_or_else(mpv::failed)?
        .iter_mut()
        .enumerate()
    {
        let next = &log["segments"][i];
        if !needs_chinese(row) || next["text"] != row["text"] {
            continue;
        }
        if next["zh"].as_str().is_some_and(|v| !v.trim().is_empty()) {
            row["zh"] = next["zh"].clone();
            row["nonSpeech"] = json!(false);
            changed = true;
        } else if next["nonSpeech"] == true && row["nonSpeech"] != true {
            row["nonSpeech"] = json!(true);
            changed = true;
        }
    }
    if changed {
        if editing::read(s, paths)?.as_ref() != Some(original) {
            return Err(AppError::busy("校对稿已变更，已保留现有内容"));
        }
        editing::save(s, paths, &rows)?;
    }
    Ok(())
}

pub fn retry(s: &Source, paths: &AppPaths) -> AppResult<Cache> {
    let cache = s.cache(paths)?;
    if let Some(id) = selection(s).as_ref().and_then(selected) {
        return Ok(cache.caption(Some(id)));
    }
    if cache.has_import()
        && cache
            .for_display(None)?
            .is_some_and(|v| v["imported"] == true)
    {
        return Ok(cache.caption(None));
    }
    Ok(cache)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skipped_sound_in_a_draft_stays_complete_and_can_be_translated_explicitly() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("data"), tmp.path().into());
        let video = tmp.path().join("film.mkv");
        std::fs::write(&video, b"movie").unwrap();
        let roots = video_library::Roots::load(&paths).unwrap();
        let mut item = roots.stage(&paths, &video).unwrap();
        item.commit(None, 0, 5.).unwrap();
        let source = Source {
            path: item.path.clone(),
            folder: Some(item.folder.clone()),
            track: Some(0),
        };
        let rows = json!([{"text":"Oh!", "zh":"", "start":0, "end":1}]);
        editing::save(&source, &paths, &rows).unwrap();
        let original = editing::read(&source, &paths).unwrap().unwrap();
        let log = draft_log(&source, tmp.path(), &original).unwrap();
        let mut result = log.load().unwrap().unwrap();
        result["segments"][0]["nonSpeech"] = json!(true);
        result["segments"][0]["translationStatus"] = json!("translated");
        log.snapshot(&result, "mixed").unwrap();
        merge_draft(&source, &paths, tmp.path(), &original).unwrap();
        assert_eq!(source.captions(&paths)["partial"], false);
        let saved = editing::read(&source, &paths).unwrap().unwrap();
        assert_eq!(saved["segments"][0]["nonSpeech"], true);
        let log = draft_log(&source, tmp.path(), &saved).unwrap();
        assert_eq!(log.load().unwrap().unwrap()["partial"], false);
        log.append(&worker::Translation {
            id: 0,
            zh: "哦！".into(),
            translation_status: "translated".into(),
            translation_error: String::new(),
        })
        .unwrap();
        merge_draft(&source, &paths, tmp.path(), &saved).unwrap();
        let final_doc = source.captions(&paths);
        assert_eq!(final_doc["segments"][0]["zh"], "哦！");
        assert!(final_doc["segments"][0].get("nonSpeech").is_none());
    }

    #[test]
    fn supplement_only_missing_rows_keeps_edits_and_chinese() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("data"), tmp.path().into());
        let source = Source {
            path: tmp.path().join("voice.wav"),
            folder: None,
            track: None,
        };
        std::fs::write(&source.path, b"test").unwrap();
        let rows = json!([{"text":"中文","zh":"","start":0,"end":1},
            {"text":"hello","zh":"原有翻译","start":1,"end":2},{"text":"world","zh":"","start":2,"end":3}]);
        editing::save(&source, &paths, &rows).unwrap();
        let original = editing::read(&source, &paths).unwrap().unwrap();
        let log = draft_log(&source, tmp.path(), &original).unwrap();
        assert_eq!(
            log.load().unwrap().unwrap()["segments"][0]["translationStatus"],
            "translated"
        );
        for id in 0..3 {
            log.append(&worker::Translation {
                id,
                zh: "新翻译".into(),
                translation_status: "translated".into(),
                translation_error: String::new(),
            })
            .unwrap();
        }
        merge_draft(&source, &paths, tmp.path(), &original).unwrap();
        let result = source.captions(&paths);
        assert_eq!(result["segments"][0]["zh"], "");
        assert_eq!(result["segments"][1]["zh"], "原有翻译");
        assert_eq!(result["segments"][2]["zh"], "新翻译");
        assert_eq!(result["partial"], false);
        assert!(merge_draft(&source, &paths, tmp.path(), &original).is_err());
    }

    #[test]
    fn text_tracks_pair_by_overlap_and_skip_existing_chinese() {
        let data = json!({"tracks":[
            {"index":0,"language":"eng","cues":[{"start":1,"end":2,"text":"A"},{"start":4,"end":5,"text":"B"}]},
            {"index":1,"language":"zho","cues":[{"start":1.1,"end":2.1,"text":"甲"},{"start":5,"end":6,"text":"乙"}]}]});
        let list = choices(&data);
        assert_eq!(list[0].id, 102);
        assert_eq!(list[0].rows[0]["zh"], "甲");
        assert_eq!(list[0].rows[1]["translationStatus"], "pending");
        assert_eq!(list[1].rows[1]["translationStatus"], "translated");
        assert_eq!(list[2].rows[0]["zh"], "");
    }
    #[test]
    fn bilingual_lines_and_kanji() {
        assert!(chinese("（快来！）"));
        assert!(chinese("[sighs] 快来！"));
        assert!(needs_chinese(&json!({"text":"[叹气] Help!", "zh":""})));
        let labelled = unpack(&json!({"index":0,"language":"eng",
            "cues":[{"start":0,"end":1,"text":"（叹气）Help!"}]}))
        .unwrap();
        assert_eq!(labelled.rows[0]["translationStatus"], "pending");
        let t = unpack(
            &json!({"index":3,"language":"und","cues":[{"start":0,"end":1,"text":"你好\nHello"}]}),
        )
        .unwrap();
        assert!(t.bilingual);
        assert_eq!(t.rows[0]["text"], "Hello");
        assert_eq!(t.rows[0]["zh"], "你好");
        let j =
            unpack(&json!({"index":0,"language":"jpn","cues":[{"start":0,"end":1,"text":"東京"}]}))
                .unwrap();
        assert_eq!(j.rows[0]["zh"], "");
    }
}
