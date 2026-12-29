//! Read tags off the UI thread, without touching the active playback instance.
use crate::error::{AppError, AppResult};
use crate::music;
use crate::player::Player;
use crate::store::{read_json_file, write_atomic};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};
use tauri::State;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tags {
    size: u64,
    modified: u64,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    album_artist: Option<String>,
    disc: u32,
    number: u32,
}

type Index = BTreeMap<PathBuf, Tags>;

#[tauri::command]
pub async fn music_tags(player: State<'_, Player>) -> AppResult<Index> {
    let paths = player.paths.clone();
    tokio::task::spawn_blocking(move || {
        let file = paths.music().join("tag-index.json");
        let mut cache: Index = read_json_file(&file, 32 << 20)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let mut next = Index::new();
        let mut reader = None;
        let mut changed = false;
        for track in music::music_tracks(&paths)? {
            if !music::available(&track) {
                continue;
            }
            let path = track.path;
            let Ok(info) = path.metadata() else { continue };
            let modified = info
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            if let Some(old) = cache.remove(&path) {
                if modified != 0 && old.modified == modified && old.size == info.len() {
                    next.insert(path, old);
                    continue;
                }
            }
            changed = true;
            let vlc = match &reader {
                Some(vlc) => vlc,
                None => reader
                    .insert(crate::media::Vlc::load(&paths.vlc()).map_err(AppError::unavailable)?),
            };
            let Ok([title, artist, album, album_artist, disc, number]) = vlc.read_tags(&path)
            else {
                continue;
            };
            let parse = |tag: Option<String>| {
                tag.and_then(|v| v.split('/').next()?.parse().ok())
                    .unwrap_or(0)
            };
            let tags = Tags {
                size: info.len(),
                modified,
                title,
                artist,
                album,
                album_artist,
                disc: parse(disc),
                number: parse(number),
            };
            next.insert(path, tags);
        }
        if changed || !cache.is_empty() {
            if let Ok(data) = serde_json::to_vec(&next) {
                if data.len() <= 32 << 20 {
                    let _ = write_atomic(&file, &data);
                }
            }
        }
        Ok(next)
    })
    .await
    .map_err(|_| AppError::internal("读取音乐标签时中断"))?
}
