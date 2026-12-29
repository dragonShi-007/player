//! The webview sees a filename and a one-use ID, never an arbitrary path to delete.
use super::*;
use std::process::Stdio;
use tokio::{io::AsyncReadExt, process::Command};

pub const TYPES: &[&str] = &["srt", "vtt", "json", "ass", "ssa"];
const MAX_FILE: u64 = 16 << 20;
const MAX_TOTAL: u64 = 32 << 20;
const MAX_FILES: usize = 32;

fn invalid() -> AppError {
    AppError::invalid("字幕不是可用的 UTF-8 字幕，或文件已变化。已保留原文件。")
}
fn limit() -> AppError {
    AppError::invalid("字幕过多或过大，已保留原文件。单个限 16 MiB，合计限 32 MiB。")
}
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub struct External {
    id: String,
    path: PathBuf,
    name: String,
    identity: same_file::Handle,
    hash: [u8; 32],
    size: u64,
}

impl External {
    fn open(path: PathBuf) -> AppResult<Self> {
        let info = path.symlink_metadata()?;
        if !info.is_file() || linked(&path)? || !TYPES.contains(&extension(&path).as_str()) {
            return Err(AppError::invalid(
                "只能移入独立的本地字幕文件，不支持符号链接或硬链接。",
            ));
        }
        if info.len() > MAX_FILE {
            return Err(limit());
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(invalid)?
            .to_owned();
        let identity = same_file::Handle::from_path(&path)?;
        let hash = digest(&read(&path, MAX_FILE)?);
        Ok(Self {
            id: uuid::Uuid::new_v4().to_string(),
            path,
            name,
            identity,
            hash,
            size: info.len(),
        })
    }

    fn bytes(&self) -> AppResult<Vec<u8>> {
        if linked(&self.path)? || self.identity != same_file::Handle::from_path(&self.path)? {
            return Err(invalid());
        }
        let bytes = read(&self.path, MAX_FILE)?;
        if digest(&bytes) != self.hash {
            return Err(invalid());
        }
        Ok(bytes)
    }
    pub fn info(&self) -> Value {
        json!({"name":self.name, "id":self.id})
    }
}

pub fn files(paths: Vec<PathBuf>) -> AppResult<Vec<External>> {
    if paths.len() > MAX_FILES {
        return Err(limit());
    }
    let mut total = 0;
    let mut files = vec![];
    for path in paths {
        let file = External::open(path)?;
        total += file.size;
        if total > MAX_TOTAL {
            return Err(limit());
        }
        if !files.iter().any(|f: &External| f.identity == file.identity) {
            files.push(file)
        }
    }
    Ok(files)
}

// Accept exact stems or language tags. Do not match "film2" or "film.trailer".
pub fn discover(video: &Path) -> AppResult<Vec<External>> {
    let stem = video
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(invalid)?
        .to_lowercase();
    let mut matches = vec![];
    for entry in fs::read_dir(video.parent().ok_or_else(invalid)?)? {
        let path = entry?.path();
        let ext = extension(&path);
        if !TYPES.contains(&ext.as_str()) {
            continue;
        }
        let Some(base) = path.file_stem().and_then(|n| n.to_str()) else {
            continue;
        };
        let base = base.to_lowercase();
        let Some(tag) = base.strip_prefix(&stem) else {
            continue;
        };
        if !tag.is_empty()
            && !(tag.starts_with('.')
                && tag[1..].split(['.', '-', '_']).all(|s| {
                    (s.len() >= 2 && s.len() <= 3 && s.bytes().all(|b| b.is_ascii_alphabetic()))
                        || matches!(
                            s,
                            "hans"
                                | "hant"
                                | "forced"
                                | "bilingual"
                                | "简体"
                                | "繁体"
                                | "双语"
                                | "中文"
                                | "英文"
                                | "chseng"
                                | "chteng"
                        )
                }))
        {
            continue;
        }
        // An unrelated same-name JSON document must never be moved.
        if ext == "json"
            && !read(&path, MAX_FILE)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .is_some_and(|v| v["language"].is_string() && v["segments"].is_array())
        {
            continue;
        }
        matches.push(path);
        if matches.len() > MAX_FILES {
            return Err(limit());
        }
    }
    matches.sort();
    files(matches)
}

pub fn selected(mut files: Vec<External>, ids: Vec<String>) -> AppResult<Vec<External>> {
    let mut chosen = vec![];
    for id in ids {
        let n = files
            .iter()
            .position(|file| file.id == id)
            .ok_or_else(invalid)?;
        chosen.push(files.remove(n));
    }
    Ok(chosen)
}

pub fn check(files: &[External]) -> AppResult<()> {
    for file in files {
        file.bytes()?;
    }
    Ok(())
}

pub fn remove(files: Vec<External>) -> bool {
    let mut removed = true;
    for file in files {
        if file.bytes().is_err() {
            removed = false;
            continue;
        }
        drop(file.identity);
        removed &= fs::remove_file(file.path).is_ok();
    }
    removed
}

#[derive(Serialize, Deserialize)]
pub struct Track {
    name: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    original: Option<String>,
}

impl Drop for Track {
    fn drop(&mut self) {
        self.name.zeroize();
        self.text.zeroize();
        self.original.zeroize();
    }
}

// FFmpeg writes only to stdout. No temporary subtitle, public cache or log.
// A pending lock interrupts the child even if it has not yet emitted a cue.
async fn extract(
    program: &Path,
    input: &Path,
    map: &str,
    binary: bool,
    tick: &impl Fn() -> AppResult<()>,
) -> AppResult<Vec<u8>> {
    let mut cmd = Command::new(program);
    cmd.kill_on_drop(true)
        .env_remove("FFREPORT")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .args([
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(input)
        .args(["-map", map, "-map_metadata", "-1", "-map_chapters", "-1"]);
    if binary {
        cmd.args(["-c:s", "copy", "-f", "matroska"]);
    } else {
        cmd.args(["-c:s", "srt", "-f", "srt"]);
    }
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd.arg("pipe:1").spawn()?;
    let cap = if binary { MAX_RECORD } else { MAX_FILE };
    let mut reader = child.stdout.take().unwrap().take(cap + 1);
    let mut bytes = Vec::new();
    let result = async {
        reader.read_to_end(&mut bytes).await?;
        if bytes.len() as u64 > cap {
            return Err(limit());
        }
        if !child.wait().await?.success() || bytes.is_empty() {
            return Err(AppError::invalid(
                "无法完整保存字幕轨，已取消移入并保留原片。",
            ));
        }
        Ok(bytes)
    };
    tokio::pin!(result);
    let mut timer = tokio::time::interval(std::time::Duration::from_millis(500));
    let timeout = tokio::time::sleep(std::time::Duration::from_secs(600));
    tokio::pin!(timeout);
    loop {
        tokio::select! {
            value = &mut result => return value,
            _ = timer.tick() => tick()?,
            _ = &mut timeout => return Err(AppError::busy("读取字幕超时，已保留原片。")),
        }
    }
}

pub fn external_tracks(
    files: &[External],
    program: Option<&Path>,
    tick: impl Fn() -> AppResult<()>,
) -> AppResult<Vec<Track>> {
    let mut tracks = vec![];
    for file in files {
        let raw = String::from_utf8(file.bytes()?).map_err(|_| invalid())?;
        let (text, original) = match extension(&file.path).as_str() {
            "ass" | "ssa" => {
                let bytes = tokio::runtime::Handle::current().block_on(extract(
                    program.ok_or_else(invalid)?,
                    &file.path,
                    "0:s:0",
                    false,
                    &tick,
                ))?;
                (String::from_utf8(bytes).map_err(|_| invalid())?, Some(raw))
            }
            "json" => {
                let doc: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                    .map_err(|_| invalid())?;
                if !doc["language"].is_string()
                    || !doc["segments"].as_array().is_some_and(|rows| {
                        !rows.is_empty()
                            && rows.iter().all(|r| {
                                r["text"].is_string()
                                    && r["start"].is_number()
                                    && r["end"].is_number()
                            })
                    })
                {
                    return Err(invalid());
                }
                (raw, None)
            }
            _ => {
                if !raw.contains("-->") {
                    return Err(invalid());
                }
                (raw, None)
            }
        };
        tracks.push(Track {
            name: file.name.clone(),
            text,
            original,
        });
    }
    Ok(tracks)
}

pub fn needs_ffmpeg(files: &[External]) -> bool {
    files
        .iter()
        .any(|f| matches!(extension(&f.path).as_str(), "ass" | "ssa"))
}

pub fn embedded(
    program: &Path,
    path: &Path,
    codecs: &[String],
    mut protect: impl FnMut(String, Vec<u8>) -> AppResult<()>,
    tick: impl Fn() -> AppResult<()>,
) -> AppResult<()> {
    let mut total = 0;
    for (index, codec) in codecs.iter().enumerate() {
        let binary = !matches!(
            codec.as_str(),
            "subrip" | "srt" | "mov_text" | "ass" | "ssa" | "webvtt" | "text" | "ttml"
        );
        let bytes = tokio::runtime::Handle::current().block_on(extract(
            program,
            path,
            &format!("0:s:{index}"),
            binary,
            &tick,
        ))?;
        if binary {
            protect(format!("image-{index}"), bytes)?;
        } else {
            total += bytes.len() as u64;
            if total > MAX_TOTAL {
                return Err(limit());
            }
            let text = String::from_utf8(bytes).map_err(|_| invalid())?;
            protect(
                format!("internal-{index}"),
                serde_json::to_vec(&Track {
                    name: format!("内封字幕 {}", index + 1),
                    text,
                    original: None,
                })?,
            )?;
        }
    }
    Ok(())
}

pub fn pack(tracks: &[Track]) -> AppResult<Vec<u8>> {
    let data = serde_json::to_vec(tracks)?;
    if data.len() as u64 > MAX_RECORD || tracks.len() > MAX_FILES {
        return Err(limit());
    }
    Ok(data)
}

impl Movie {
    pub(super) fn additions(&self, master: &Key) -> AppResult<Vec<Track>> {
        let path = self.dir.join("extra");
        if !path.try_exists()? {
            return Ok(vec![]);
        }
        let bytes = unseal(
            master,
            format!("{}/extra", self.id).as_bytes(),
            read(&path, MAX_RECORD + 28)?,
        )?;
        serde_json::from_slice(&bytes).map_err(|_| damaged())
    }

    // Updating a private item's attachments never opens the public library.
    pub fn attach(
        &self,
        master: &Key,
        fingerprint: [u8; 32],
        files: Vec<External>,
        tracks: Vec<Track>,
    ) -> AppResult<bool> {
        if files.is_empty() || files.len() != tracks.len() {
            return Err(invalid());
        }
        let mut stored = self.additions(master)?;
        stored.extend(tracks);
        let data = pack(&stored)?;
        let hash = digest(&data);
        let path = self.dir.join("extra");
        let label = format!("{}/extra", self.id);
        let sealed = seal(master, label.as_bytes(), data)?;
        check(&files)?;
        if digest(&read(
            &self.dir.parent().ok_or_else(damaged)?.join("key"),
            128,
        )?) != fingerprint
        {
            return Err(damaged());
        }
        write_in_vault(&path, &sealed)?;
        sync_directory(&self.dir)?;
        if digest(&unseal(
            master,
            label.as_bytes(),
            read(&path, MAX_RECORD + 28)?,
        )?) != hash
        {
            return Err(damaged());
        }
        Ok(remove(files))
    }
}
