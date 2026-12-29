//! Private media storage. No plaintext media, indexes or progress files are
//! created here. A password unwraps a vault key, never a video directly.
use crate::{
    error::{AppError, AppResult},
    paths::{valid_job_id, AppPaths},
    transcript_cache::playback_id,
    vault_transcode,
    video_library::{self, Item, Roots},
};
use ring::{
    aead, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Arc,
};
use zeroize::{Zeroize, Zeroizing};

#[path = "vault_location.rs"]
pub mod location;
#[path = "vault_reader.rs"]
pub mod reader;
#[path = "vault_restore.rs"]
pub mod restore;
#[path = "vault_subtitles.rs"]
pub mod subtitles;

pub type Key = Zeroizing<[u8; 32]>;
const MAGIC: &[u8] = b"DaoWave-Vault-1";
const ROUNDS: u32 = 600_000;
const BLOCK: u64 = 1 << 20;
const TAG: u64 = 16;
const MAX_RECORD: u64 = 96 << 20;

fn damaged() -> AppError {
    AppError::invalid("隐私库数据损坏或验证失败")
}
pub fn locked() -> AppError {
    AppError::invalid("隐私库已锁定，请重新验证")
}
fn random<const N: usize>() -> AppResult<[u8; N]> {
    let mut data = [0; N];
    SystemRandom::new()
        .fill(&mut data)
        .map_err(|_| AppError::internal("系统随机数不可用"))?;
    Ok(data)
}
fn cipher(key: &Key) -> AppResult<aead::LessSafeKey> {
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_256_GCM, key.as_ref()).map_err(|_| damaged())?,
    ))
}
fn seal(key: &Key, label: &[u8], mut data: Vec<u8>) -> AppResult<Vec<u8>> {
    let nonce = random::<12>()?;
    cipher(key)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(label),
            &mut data,
        )
        .map_err(|_| damaged())?;
    data.extend_from_slice(&nonce);
    Ok(data)
}
fn unseal(key: &Key, label: &[u8], mut data: Vec<u8>) -> AppResult<Zeroizing<Vec<u8>>> {
    let end = data.len().checked_sub(12).ok_or_else(damaged)?;
    let nonce = aead::Nonce::try_assume_unique_for_key(&data[end..]).map_err(|_| damaged())?;
    data.truncate(end);
    let n = cipher(key)?
        .open_in_place(nonce, aead::Aad::from(label), &mut data)
        .map_err(|_| damaged())?
        .len();
    data.truncate(n);
    Ok(Zeroizing::new(data))
}
fn derive(password: &str, salt: &[u8]) -> Key {
    let mut key = Zeroizing::new([0; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(ROUNDS).unwrap(),
        salt,
        password.as_bytes(),
        key.as_mut(),
    );
    key
}
fn read(path: &Path, max: u64) -> AppResult<Vec<u8>> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() > max {
        return Err(damaged());
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() {
        return Err(damaged());
    }
    Ok(bytes)
}
fn create(path: &Path, bytes: &[u8]) -> AppResult<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
// An unplugged drive must never cause an automatic mkdir at the old mount point.
fn write_in_vault(path: &Path, bytes: &[u8]) -> AppResult<()> {
    let parent = path.parent().ok_or_else(damaged)?;
    if !parent.symlink_metadata()?.is_dir() {
        return Err(damaged());
    }
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn sync_directory(path: &Path) -> AppResult<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
pub fn root(paths: &AppPaths) -> PathBuf {
    paths.data.join("private-v1")
}
pub fn initialized(root: &Path) -> AppResult<bool> {
    if !root.try_exists()? {
        return Ok(false);
    }
    if !root.symlink_metadata()?.is_dir() {
        return Err(damaged());
    }
    if root.join("key").try_exists()? {
        return Ok(true);
    }
    if fs::read_dir(root)?.next().is_some() {
        return Err(damaged());
    }
    Ok(false)
}
fn check_password(password: &str) -> AppResult<()> {
    if password.chars().count() < 10 || password.len() > 512 || password.trim().is_empty() {
        return Err(AppError::invalid("密码至少需要 10 个字符，最多 512 字节"));
    }
    Ok(())
}
fn wrap(password: &str, master: &Key) -> AppResult<Vec<u8>> {
    check_password(password)?;
    let salt = random::<16>()?;
    let mut bytes = [MAGIC, &salt].concat();
    bytes.extend(seal(&derive(password, &salt), MAGIC, master.to_vec())?);
    Ok(bytes)
}
pub fn change_password(
    root: &Path,
    stamp: [u8; 32],
    master: &Key,
    new: Zeroizing<String>,
) -> AppResult<[u8; 32]> {
    let path = root.join("key");
    let bytes = wrap(&new, master)?;
    if digest(&read(&path, 128)?) != stamp {
        return Err(damaged());
    }
    write_in_vault(&path, &bytes)?;
    sync_directory(root)?;
    Ok(digest(&bytes))
}

pub fn authenticate(
    root: &Path,
    password: Zeroizing<String>,
    setup: bool,
) -> AppResult<(Key, [u8; 32])> {
    check_password(&password)?;
    let header = root.join("key");
    if setup {
        if initialized(root)? {
            return Err(AppError::invalid("隐私库已经存在"));
        }
        fs::create_dir_all(root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
        }
        let master = Zeroizing::new(random::<32>()?);
        let bytes = wrap(&password, &master)?;
        let mut out = tempfile::NamedTempFile::new_in(root)?;
        out.write_all(&bytes)?;
        out.as_file().sync_all()?;
        out.persist_noclobber(&header).map_err(|e| e.error)?;
        sync_directory(root)?;
    }
    let data = read(&header, 128)?;
    if data.len() != MAGIC.len() + 16 + 60 || !data.starts_with(MAGIC) {
        return Err(damaged());
    }
    let (salt, body) = data[MAGIC.len()..].split_at(16);
    let secret = unseal(&derive(&password, salt), MAGIC, body.to_vec())
        .map_err(|_| AppError::invalid("密码错误或隐私库密钥损坏"))?;
    Ok((
        Zeroizing::new(secret.as_slice().try_into().map_err(|_| damaged())?),
        digest(&data),
    ))
}

#[derive(Serialize, Deserialize)]
pub struct Metadata {
    pub title: String,
    pub extension: String,
    pub len: u64,
    // Streamed output has no known length until the encoder exits. The sealed
    // index authenticates the final length and duration alongside the key.
    #[serde(default)]
    pub converted_seconds: Option<f64>,
    pub position: f64,
    pub track: usize,
    files: Vec<String>,
}
impl Drop for Metadata {
    fn drop(&mut self) {
        self.title.zeroize();
        self.extension.zeroize();
        self.files.zeroize();
    }
}

pub struct Movie {
    pub id: String,
    pub meta: Metadata,
    dir: PathBuf,
    key: Key,
}
fn nonce(block: u64) -> aead::Nonce {
    // A fresh random 256-bit key is used exclusively for this immutable video.
    let mut bytes = [0; 12];
    bytes[4..].copy_from_slice(&block.to_be_bytes());
    aead::Nonce::assume_unique_for_key(bytes)
}
fn aad(len: u64, block: u64) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&len.to_be_bytes());
    bytes[8..].copy_from_slice(&block.to_be_bytes());
    bytes
}

impl Movie {
    fn load(dir: PathBuf, id: &str, master: &Key) -> AppResult<Self> {
        if !valid_job_id(id) || !dir.symlink_metadata()?.is_dir() {
            return Err(damaged());
        }
        let header = unseal(master, id.as_bytes(), read(&dir.join("index"), 1 << 20)?)?;
        if header.len() <= 32 {
            return Err(damaged());
        }
        let key = Zeroizing::new(header[..32].try_into().map_err(|_| damaged())?);
        let meta: Metadata = serde_json::from_slice(&header[32..]).map_err(|_| damaged())?;
        let file = dir.join("stream").symlink_metadata()?;
        let size = meta
            .len
            .checked_add(TAG * meta.len.div_ceil(BLOCK))
            .ok_or_else(damaged)?;
        if !file.is_file() || meta.len == 0 || file.len() != size {
            return Err(damaged());
        }
        Ok(Self {
            id: id.to_owned(),
            meta,
            key,
            dir,
        })
    }
    pub fn open(root: &Path, id: &str, master: &Key) -> AppResult<Self> {
        if !valid_job_id(id) {
            return Err(damaged());
        }
        Self::load(root.join(id), id, master)
    }
    // Read ciphertext without holding a session lock. Only the last block
    // may be shorter than BLOCK; each has its own authentication tag.
    fn read_block(file: &mut File, len: u64, block: u64) -> AppResult<Zeroizing<Vec<u8>>> {
        if block >= len.div_ceil(BLOCK) {
            return Err(damaged());
        }
        file.seek(SeekFrom::Start(block * (BLOCK + TAG)))?;
        let size = (len - block * BLOCK).min(BLOCK) + TAG;
        let mut bytes = Zeroizing::new(vec![0; size as usize]);
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn decrypt_block(&self, block: u64, bytes: &mut Vec<u8>) -> AppResult<()> {
        let sealed_len = if self.meta.converted_seconds.is_some() {
            0
        } else {
            self.meta.len
        };
        let size = cipher(&self.key)?
            .open_in_place(nonce(block), aead::Aad::from(aad(sealed_len, block)), bytes)
            .map_err(|_| damaged())?
            .len();
        bytes.truncate(size);
        Ok(())
    }

    pub fn position(&self, master: &Key) -> AppResult<f64> {
        let path = self.dir.join("progress");
        if !path.try_exists()? {
            return Ok(self.meta.position);
        }
        let bytes = unseal(
            master,
            format!("{}/progress", self.id).as_bytes(),
            read(&path, 64)?,
        )?;
        serde_json::from_slice(&bytes).map_err(|_| damaged())
    }
    // Only ciphertext and its destination may outlive the playback session.
    pub fn prepare_progress(
        &self,
        master: &Key,
        stamp: [u8; 32],
        seconds: f64,
    ) -> AppResult<impl FnOnce() -> AppResult<()> + Send + 'static> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(damaged());
        }
        let path = self.dir.join("progress");
        let sealed = seal(
            master,
            format!("{}/progress", self.id).as_bytes(),
            serde_json::to_vec(&seconds)?,
        )?;
        let header = self.dir.parent().ok_or_else(damaged)?.join("key");
        Ok(move || {
            if digest(&read(&header, 128)?) != stamp {
                return Err(locked());
            }
            write_in_vault(&path, &sealed)
        })
    }
    pub fn delete(self) -> AppResult<()> {
        let mut files = vec!["stream".to_string(), "index".to_string()];
        files.extend((0..self.meta.files.len()).map(|i| i.to_string()));
        if self.dir.join("extra").try_exists()? {
            files.push("extra".into())
        }
        if self.dir.join("progress").try_exists()? {
            files.push("progress".into())
        }
        if fs::read_dir(&self.dir)?.count() != files.len() {
            return Err(damaged());
        }
        for name in &files {
            if !self.dir.join(name).symlink_metadata()?.is_file() {
                return Err(damaged());
            }
        }
        for name in files {
            fs::remove_file(self.dir.join(name))?
        }
        fs::remove_dir(self.dir)?;
        Ok(())
    }
    fn record(&self, master: &Key, slot: usize) -> AppResult<Zeroizing<Vec<u8>>> {
        unseal(
            master,
            format!("{}/{slot}", self.id).as_bytes(),
            read(&self.dir.join(slot.to_string()), MAX_RECORD + 28)?,
        )
    }
    pub fn captions(&self, master: &Key) -> AppResult<Value> {
        let mut data = json!({"added":self.additions(master)?});

        for (slot, name) in self.meta.files.iter().enumerate() {
            if !matches!(
                name.as_str(),
                "edits" | "embedded.json" | "external" | "companions.json"
            ) && !name.starts_with("internal-")
                && !name.starts_with("history-")
                && !name.starts_with("subtitles-")
                && !name.starts_with("captions-")
            {
                continue;
            }
            let bytes = self.record(master, slot)?;
            if name.ends_with(".jsonl") {
                let mut lines = bytes.split(|b| *b == b'\n');
                if let Some(Ok((_, _, mut doc))) = lines
                    .next()
                    .map(serde_json::from_slice::<(String, String, Value)>)
                {
                    for line in lines {
                        if let Ok(update) = serde_json::from_slice(line) {
                            crate::transcript_cache::apply(&mut doc, update)
                        }
                    }
                    if let Some(fields) = doc.as_object_mut() {
                        for key in ["sourceKey", "translationModel", "requestedLanguage"] {
                            fields.remove(key);
                        }
                    }
                    data[name] = doc;
                }
            } else if let Ok(doc) = serde_json::from_slice::<Value>(&bytes) {
                data[name] = doc;
            }
        }
        // Keep the original ASS/SSA source encrypted. Playback only needs the
        // converted cues, not styles, credits or embedded font data.
        for field in ["external", "added", "companions.json"] {
            if let Some(tracks) = data.get_mut(field).and_then(Value::as_array_mut) {
                for item in tracks.iter_mut().filter_map(Value::as_object_mut) {
                    item.remove("original");
                }
            }
        }
        Ok(data)
    }
}

pub fn list(root: &Path, key: &Key) -> AppResult<Value> {
    let mut items = Vec::new();
    let mut damaged = 0;
    for entry in fs::read_dir(root)? {
        let id = entry?.file_name().to_string_lossy().into_owned();
        if !valid_job_id(&id) {
            continue;
        }
        match Movie::open(root,&id,key) {
            Ok(movie)=> items.push(json!({"id":id,"title":movie.meta.title,"size":movie.meta.len,"position":movie.position(key).unwrap_or_default()})),
            Err(_)=>damaged+=1,
        }
    }
    items.sort_by(|a, b| a["title"].as_str().cmp(&b["title"].as_str()));
    Ok(json!({"items":items,"damaged":damaged}))
}

#[cfg(unix)]
fn linked(path: &Path) -> AppResult<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(path.metadata()?.nlink() > 1)
}
#[cfg(windows)]
fn linked(path: &Path) -> AppResult<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
    };
    let file = File::open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The live File owns the handle for the entire call.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|_| damaged())?;
    Ok(info.nNumberOfLinks > 1)
}

pub struct Source {
    path: PathBuf,
    signature: String,
    data: PathBuf,
    identity: same_file::Handle,
    item: Option<Item>,
    pub attachments: Vec<subtitles::External>,
    pub tracks: Vec<subtitles::Track>,
}
impl Source {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn new(paths: &AppPaths, path: &Path, library: Option<&str>) -> AppResult<Self> {
        if !path.is_absolute() || !path.symlink_metadata()?.is_file() {
            return Err(damaged());
        }
        if linked(path)? {
            return Err(AppError::invalid(
                "此视频有多个硬链接，请先移除其他链接后再移入隐私库",
            ));
        }
        let roots = Roots::load(paths)?;
        let item = if let Some(id) = library {
            let item = roots.open(id)?;
            if item.path != path || item.legacy() {
                return Err(AppError::invalid("请先在视频库完成兼容转换"));
            }
            Some(item)
        } else {
            let canonical = path.canonicalize()?;
            if roots.folder(&canonical).is_some()
                || canonical.starts_with(paths.data.canonicalize()?)
                || location::current(paths)?
                    .canonicalize()
                    .is_ok_and(|dir| canonical.starts_with(dir))
            {
                return Err(AppError::invalid(
                    "请从视频库条目移入，不能选择应用数据目录中的文件",
                ));
            }
            None
        };
        Ok(Self {
            path: path.to_owned(),
            signature: playback_id(path)?,
            data: paths.data.clone(),
            identity: same_file::Handle::from_path(path)?,
            item,
            attachments: vec![],
            tracks: vec![],
        })
    }
    fn unchanged(&self) -> bool {
        linked(&self.path).is_ok_and(|linked| !linked)
            && self.path.symlink_metadata().is_ok_and(|s| s.is_file())
            && same_file::Handle::from_path(&self.path).is_ok_and(|h| h == self.identity)
            && playback_id(&self.path).is_ok_and(|sig| sig == self.signature)
    }
}

pub struct Pending {
    source: Source,
    stage: tempfile::TempDir,
    pub movie: Arc<Movie>,
    records: Vec<(PathBuf, [u8; 32])>,
    sealed_files: Vec<(PathBuf, [u8; 32])>,
    cache: Vec<(PathBuf, [u8; 32])>,
    plaintext_digest: [u8; 32],
}
fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
struct Sealer<'a> {
    file: &'a mut File,
    secret: Key,
    key: aead::LessSafeKey,
    hash: Sha256,
    expected: u64,
    len: u64,
}

impl<'a> Sealer<'a> {
    fn new(file: &'a mut File, expected: u64) -> AppResult<Self> {
        let secret = Zeroizing::new(random::<32>()?);
        Ok(Self {
            file,
            key: cipher(&secret)?,
            secret,
            hash: Sha256::new(),
            expected,
            len: 0,
        })
    }

    fn append(&mut self, mut bytes: Vec<u8>) -> AppResult<()> {
        if self.len % BLOCK != 0 || bytes.is_empty() || bytes.len() > BLOCK as usize {
            return Err(damaged());
        }
        let block = self.len / BLOCK;
        self.len += bytes.len() as u64;
        self.hash.update(&bytes);
        self.key
            .seal_in_place_append_tag(
                nonce(block),
                aead::Aad::from(aad(self.expected, block)),
                &mut bytes,
            )
            .map_err(|_| damaged())?;
        self.file.write_all(&bytes)?;
        Ok(())
    }

    fn finish(self) -> (Key, [u8; 32]) {
        (self.secret, self.hash.finalize().into())
    }
}

pub fn stage(
    root: &Path,
    source: Source,
    master: &Key,
    prefs: Value,
    ffmpeg: Option<&Path>,
    progress: impl Fn(u32) -> AppResult<()>,
) -> AppResult<Pending> {
    let id = uuid::Uuid::new_v4().to_string();
    let stage = tempfile::Builder::new()
        .prefix(".pending-")
        .tempdir_in(root)?;
    let dir = stage.path();
    let ext = source
        .path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut meta = Metadata {
        title: source
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        extension: ext,
        len: source.path.metadata()?.len(),
        converted_seconds: None,
        position: prefs["position"].as_f64().unwrap_or_default(),
        track: 0,
        files: vec![],
    };
    if meta.len == 0 || !source.unchanged() {
        return Err(damaged());
    }
    let mut records = vec![];
    let mut sealed_files = vec![];
    let mut protect = |name: String, bytes: Vec<u8>| -> AppResult<()> {
        let slot = meta.files.len();
        let path = dir.join(slot.to_string());
        let label = format!("{id}/{slot}");
        let hash = digest(&bytes);
        let sealed = seal(master, label.as_bytes(), bytes)?;
        create(&path, &sealed)?;
        sealed_files.push((path.clone(), digest(&sealed)));
        drop(sealed);
        if digest(&unseal(
            master,
            label.as_bytes(),
            read(&path, MAX_RECORD + 28)?,
        )?) != hash
        {
            return Err(damaged());
        }
        meta.files.push(name);
        Ok(())
    };
    let preferences = serde_json::to_vec(&prefs)?;
    if preferences.len() > 10 << 20 {
        return Err(damaged());
    }
    protect("edits".into(), preferences)?;
    if !source.attachments.is_empty() {
        if source.tracks.len() != source.attachments.len() {
            return Err(damaged());
        }
        subtitles::check(&source.attachments)?;
        protect("external".into(), subtitles::pack(&source.tracks)?)?;
    }
    if let Some(item) = &source.item {
        let info = item.info();
        meta.title = info["name"].as_str().unwrap_or(&meta.title).to_owned();
        meta.position = prefs["position"]
            .as_f64()
            .or_else(|| info["position"].as_f64())
            .unwrap_or_default();
        meta.track = item.track();
        for path in video_library::sidecars(&item.folder)? {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name.ends_with(".mp4") || linked(&path)? {
                return Err(damaged());
            }
            let bytes = read(&path, MAX_RECORD)?;
            records.push((path, digest(&bytes)));
            protect(name, bytes)?;
        }
    }
    let mut cache = vec![];
    for (track, path) in crate::transcript_cache::video_logs(&source.data, &source.path)? {
        if linked(&path)? {
            return Err(damaged());
        }
        let bytes = read(&path, MAX_RECORD)?;
        cache.push((path, digest(&bytes)));
        protect(format!("history-{track}.jsonl"), bytes)?;
    }
    let mut out = File::create_new(dir.join("stream"))?;
    let (secret, plaintext_digest) = if let Some(program) = ffmpeg {
        meta.extension = "mp4".into();
        let mut attempts = vault_transcode::HARDWARE
            .into_iter()
            .chain([vault_transcode::SOFTWARE]);
        loop {
            let encoder = attempts.next().ok_or_else(vault_transcode::failed)?;
            progress(0)?;
            out.rewind()?;
            out.set_len(0)?;
            let mut stream = Sealer::new(&mut out, 0)?;
            let seconds = tokio::runtime::Handle::current().block_on(vault_transcode::encode(
                program,
                &source.path,
                encoder,
                BLOCK as usize,
                |bytes| stream.append(bytes),
                &progress,
            ))?;
            if let Some((seconds, codecs)) = seconds {
                subtitles::embedded(program, &source.path, &codecs, &mut protect, || {
                    progress(70)
                })?;
                meta.converted_seconds = Some(seconds);
                meta.len = stream.len;
                if meta.len == 0 {
                    return Err(vault_transcode::failed());
                }
                break stream.finish();
            }
        }
    } else {
        let mut input = File::open(&source.path)?;
        let mut stream = Sealer::new(&mut out, meta.len)?;
        let mut last = 0;
        for block in 0..meta.len.div_ceil(BLOCK) {
            let mut bytes = vec![0; (meta.len - block * BLOCK).min(BLOCK) as usize];
            input.read_exact(&mut bytes)?;
            stream.append(bytes)?;
            let percent = ((block + 1) * 70 / meta.len.div_ceil(BLOCK)) as u32;
            if percent != last {
                last = percent;
                progress(percent)?
            }
        }
        stream.finish()
    };
    out.sync_all()?;
    drop(out);
    let mut header = secret.to_vec();
    header.extend(serde_json::to_vec(&meta)?);
    let index = seal(master, id.as_bytes(), header)?;
    create(&dir.join("index"), &index)?;
    sealed_files.push((dir.join("index"), digest(&index)));
    sync_directory(dir)?;
    let movie = Arc::new(Movie::load(dir.into(), &id, master)?);
    if !source.unchanged() {
        return Err(damaged());
    }
    Ok(Pending {
        source,
        stage,
        movie,
        records,
        sealed_files,
        cache,
        plaintext_digest,
    })
}

impl Pending {
    pub fn retry_source(self) -> AppResult<Source> {
        if self.movie.meta.converted_seconds.is_some() || !self.source.unchanged() {
            return Err(damaged());
        }
        Ok(self.source)
    }

    // Called only after the WebView decoded a frame from the encrypted staging directory.
    pub fn commit(
        self,
        root: &Path,
        fingerprint: [u8; 32],
        progress: impl Fn(u32) -> AppResult<()>,
    ) -> AppResult<bool> {
        // Read back only after the preview, so a change during decoding cannot
        // discard the original. Check the session during this potentially long pass.
        let dir = self.stage.path();
        let stream = dir.join("stream");
        let len = self.movie.meta.len;
        let info = stream.symlink_metadata()?;
        if !dir.symlink_metadata()?.is_dir()
            || !info.is_file()
            || info.len() != len + TAG * len.div_ceil(BLOCK)
            || fs::read_dir(dir)?.count() != self.sealed_files.len() + 1
        {
            return Err(damaged());
        }
        let signature = playback_id(&stream)?;
        let mut verify = Sha256::new();
        let mut last = 0;
        let mut input = File::open(&stream)?;
        for block in 0..len.div_ceil(BLOCK) {
            let mut bytes = Movie::read_block(&mut input, len, block)?;
            self.movie.decrypt_block(block, &mut bytes)?;
            verify.update(&bytes[..]);
            let percent = 70 + ((block + 1) * 29 / len.div_ceil(BLOCK)) as u32;
            if percent != last {
                last = percent;
                progress(percent)?
            }
        }
        drop(input);
        if <[u8; 32]>::from(verify.finalize()) != self.plaintext_digest {
            return Err(damaged());
        }
        for (path, expected) in &self.sealed_files {
            if digest(&read(path, MAX_RECORD + 28)?) != *expected {
                return Err(damaged());
            }
        }
        // Never discard an original if the file needed to unwrap its key changed.
        if digest(&read(&root.join("key"), 128)?) != fingerprint {
            return Err(damaged());
        }
        if !self.source.unchanged() {
            return Err(AppError::invalid("源视频已变化，已取消移入"));
        }
        if let Some(item) = &self.source.item {
            if video_library::sidecars(&item.folder)?.len() != self.records.len() {
                return Err(damaged());
            }
        }
        let cache = crate::transcript_cache::video_logs(&self.source.data, &self.source.path)?;
        if !cache
            .iter()
            .map(|(_, path)| path)
            .eq(self.cache.iter().map(|(path, _)| path))
        {
            return Err(AppError::busy("字幕缓存已变化，请重试"));
        }
        for (path, hash) in self.records.iter().chain(&self.cache) {
            if linked(path)? || digest(&read(path, MAX_RECORD)?) != *hash {
                return Err(AppError::busy("字幕或进度已更新，请重试"));
            }
        }
        subtitles::check(&self.source.attachments)?;
        let target = root.join(&self.movie.id);
        if playback_id(&stream)? != signature {
            return Err(damaged());
        }
        progress(100)?;
        fs::rename(self.stage.path(), &target)?;
        sync_directory(root)?;
        if !self.source.unchanged() {
            return Ok(false);
        }
        let source = self.source;
        drop(source.identity);
        let removed = match source.item {
            Some(item) => item.delete(&source.signature).is_ok(),
            None => fs::remove_file(source.path).is_ok(),
        };
        if !removed {
            return Ok(false);
        }
        let mut cleared = subtitles::remove(source.attachments);
        for (path, hash) in self.cache {
            cleared &= linked(&path).is_ok_and(|v| !v)
                && read(&path, MAX_RECORD).is_ok_and(|v| digest(&v) == hash)
                && fs::remove_file(path).is_ok();
        }
        Ok(cleared)
    }
}

// Only the app's custom URI handler can call this. Never publish a loopback
// server, asset-protocol grant, plaintext path or reusable playback URL.
fn response_plan(
    movie: &Movie,
    req: &hyper::Request<Vec<u8>>,
) -> AppResult<hyper::Response<std::ops::Range<u64>>> {
    use hyper::{header, Method, Response, StatusCode};
    let len = movie.meta.len;
    let mut res = Response::builder()
        .header(header::CACHE_CONTROL, "private, no-store")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_TYPE,
            match movie.meta.extension.as_str() {
                "mov" => "video/quicktime",
                "webm" => "video/webm",
                "mkv" => "video/x-matroska",
                _ => "video/mp4",
            },
        );
    if req.method() == Method::HEAD {
        return Ok(res.header(header::CONTENT_LENGTH, len).body(0..0).unwrap());
    }
    if req.method() != Method::GET {
        return Err(damaged());
    }
    let mut start = 0;
    let mut count = len.min(4 * BLOCK);
    let range = req.headers().get(header::RANGE);
    if let Some(range) = range {
        let parsed = http_range::ParseOptions::strict().parse_bytes(range.as_bytes(), len);
        match parsed.as_deref() {
            Ok([part]) if part.length > 0 && part.start < len => {
                count = part.length.min(4 * BLOCK);
                start = if range.as_bytes().starts_with(b"bytes=-") {
                    len - count
                } else {
                    part.start
                };
            }
            _ => {
                return Ok(res
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                    .body(0..0)
                    .unwrap())
            }
        }
    }
    if range.is_some() || count < len {
        res = res.status(StatusCode::PARTIAL_CONTENT).header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{len}", start + count - 1),
        );
    }
    Ok(res
        .header(header::CONTENT_LENGTH, count)
        .body(start..start + count)
        .unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript_cache::Cache;

    fn setup() -> (tempfile::TempDir, AppPaths, Key, [u8; 32]) {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("data"), dir.path().join("runtime"));
        let root = root(&paths);
        fs::create_dir_all(&root).unwrap();
        let header = random::<64>().unwrap();
        create(&root.join("key"), &header).unwrap();
        (
            dir,
            paths,
            Zeroizing::new(random().unwrap()),
            digest(&header),
        )
    }
    #[test]
    fn moves_exact_legacy_video_cache_but_leaves_audio_and_unrelated_files() {
        let (dir, paths, key, stamp) = setup();
        let root = root(&paths);
        let path = dir.path().join("file.mp4");
        fs::write(&path, b"film").unwrap();
        let doc = json!({"language":"en","segments":[{"text":"secret original","zh":"隐私译文"}]});
        for track in [Some(0), Some(2), None] {
            Cache::new(&paths.data, &path, track, &[])
                .unwrap()
                .snapshot(&doc, "auto")
                .unwrap();
        }
        let pending = stage(
            &root,
            Source::new(&paths, &path, None).unwrap(),
            &key,
            json!({}),
            None,
            |_| Ok(()),
        )
        .unwrap();
        let id = pending.movie.id.clone();
        assert!(pending.commit(&root, stamp, |_| Ok(())).unwrap());
        let records = Movie::open(&root, &id, &key)
            .unwrap()
            .captions(&key)
            .unwrap();
        for track in [0, 2] {
            assert_eq!(
                records[format!("history-{track}.jsonl")]["segments"][0]["zh"],
                "隐私译文"
            );
        }
        assert_eq!(
            fs::read_dir(paths.data.join("transcripts-v1"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn external_captions_are_sealed_and_only_selected_originals_removed() {
        let (dir, paths, key, stamp) = setup();
        let root = root(&paths);
        let movie = dir.path().join("私密视频.mp4");
        let caption = movie.with_extension("zh-CN.srt");
        let extra = movie.with_extension("vtt");
        let content = "1\n00:00:00,000 --> 00:00:01,000\nSecret subtitle\n保密原文";
        fs::write(&movie, b"sample movie").unwrap();
        fs::write(&caption, content).unwrap();
        fs::write(&extra, format!("WEBVTT\n\n{content}")).unwrap();
        fs::write(movie.with_extension("json"), b"{}").unwrap();
        fs::write(movie.with_extension("trailer.srt"), content).unwrap();
        let pick = || {
            let mut source = Source::new(&paths, &movie, None).unwrap();
            let options = subtitles::discover(&movie).unwrap();
            assert_eq!(options.len(), 2);
            let id = options
                .iter()
                .find(|f| f.info()["name"] == "私密视频.zh-CN.srt")
                .unwrap()
                .info()["id"]
                .as_str()
                .unwrap()
                .to_string();
            source.attachments = subtitles::selected(options, vec![id]).unwrap();
            source.tracks =
                subtitles::external_tracks(&source.attachments, None, || Ok(())).unwrap();
            stage(&root, source, &key, json!({"position":7}), None, |_| Ok(())).unwrap()
        };
        let pending = pick();
        fs::write(&caption, "file changed").unwrap();
        assert!(pending.commit(&root, stamp, |_| Ok(())).is_err());
        assert!(movie.exists() && caption.exists());
        fs::write(&caption, content).unwrap();
        let pending = pick();
        fs::write(pending.stage.path().join("1"), b"corrupt").unwrap();
        assert!(pending.commit(&root, stamp, |_| Ok(())).is_err());
        assert!(movie.exists() && caption.exists());
        let pending = pick();
        let id = pending.movie.id.clone();
        assert!(pending.commit(&root, stamp, |_| Ok(())).unwrap());
        assert!(!movie.exists() && !caption.exists() && extra.exists());
        assert!(
            movie.with_extension("json").exists() && movie.with_extension("trailer.srt").exists()
        );
        let saved = Movie::open(&root, &id, &key).unwrap();
        assert_eq!(saved.position(&key).unwrap(), 7.);
        assert_eq!(
            saved.captions(&key).unwrap()["external"][0]["text"],
            content
        );
        let attachments = subtitles::files(vec![extra.clone()]).unwrap();
        let tracks = subtitles::external_tracks(&attachments, None, || Ok(())).unwrap();
        assert!(saved.attach(&key, stamp, attachments, tracks).unwrap());
        assert!(!extra.exists());
        let opened = Movie::open(&root, &id, &key).unwrap();
        assert_eq!(
            opened.captions(&key).unwrap()["added"][0]["text"],
            format!("WEBVTT\n\n{content}")
        );
        for entry in fs::read_dir(root.join(&id)).unwrap() {
            let path = entry.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                !text.contains("保密原文")
                    && !text.contains("Secret subtitle")
                    && !text.contains("私密视频")
            );
        }
        assert_eq!(
            crate::data::backup(&paths, &dir.path().join("public.zip"), json!({})).unwrap(),
            0
        );
        fs::write(root.join(&id).join("extra"), b"changed").unwrap();
        assert!(opened.captions(&key).is_err());
        opened.delete().unwrap();
        assert!(!root.join(&id).exists());
    }

    #[test]
    #[ignore = "requires ffmpeg on PATH"]
    fn converted_video_keeps_encrypted_embedded_cues() {
        let (dir, paths, key, stamp) = setup();
        let root = root(&paths);
        let program = crate::paths::which("ffmpeg", &[]).unwrap();
        let file = dir.path().join("test.mkv");
        let sub = dir.path().join("fixture.srt");
        fs::write(
            &sub,
            "1\n00:00:00,000 --> 00:00:01,000\nPrivate line\n隐藏翻译\n",
        )
        .unwrap();
        assert!(std::process::Command::new(&program)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=black:s=160x120:d=2",
                "-i"
            ])
            .arg(&sub)
            .args([
                "-map", "0:v", "-map", "1:s", "-map", "1:s", "-c:v", "mpeg4", "-c:s:0", "srt",
                "-c:s:1", "ass"
            ])
            .arg(&file)
            .status()
            .unwrap()
            .success());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let pending = stage(
            &root,
            Source::new(&paths, &file, None).unwrap(),
            &key,
            json!({}),
            Some(&program),
            |_| Ok(()),
        )
        .unwrap();
        let id = pending.movie.id.clone();
        assert!(pending.commit(&root, stamp, |_| Ok(())).unwrap());
        let saved = Movie::open(&root, &id, &key).unwrap();
        let data = saved.captions(&key).unwrap();
        for name in ["internal-0", "internal-1"] {
            assert!(data[name]["text"].as_str().unwrap().contains("隐藏翻译"));
        }
        for entry in fs::read_dir(&saved.dir).unwrap() {
            let bytes = fs::read(entry.unwrap().path()).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains("Private line"));
        }
        assert!(!file.exists() && sub.exists());
    }
    #[test]
    fn retry_refuses_replaced_sources_and_discards_the_direct_attempt() {
        let (dir, paths, key, _) = setup();
        let file = dir.path().join("source.mov");
        let root = root(&paths);
        fs::write(&file, b"original").unwrap();
        let pending = stage(
            &root,
            Source::new(&paths, &file, None).unwrap(),
            &key,
            json!({}),
            None,
            |_| Ok(()),
        )
        .unwrap();
        fs::rename(&file, dir.path().join("previous.mov")).unwrap();
        fs::write(&file, b"replaced").unwrap();
        assert!(pending.retry_source().is_err());
        assert_eq!(fs::read(&file).unwrap(), b"replaced");
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    #[ignore = "requires ffmpeg and ffprobe on PATH"]
    fn transcode_pipes_into_encryption_and_commits_only_verified_output() {
        use std::process::{Command, Stdio};
        let (dir, paths, key, stamp) = setup();
        let root = root(&paths);
        let file = dir.path().join("私密样片.avi");
        let ffmpeg = crate::paths::which("ffmpeg", &[]).unwrap();
        assert!(Command::new(&ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=640x360:r=30:d=6",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=44100:cl=stereo:d=6",
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-map",
                "1:a",
                "-c:v",
                "mpeg4",
                "-q:v",
                "4",
                "-c:a",
                "pcm_s16le"
            ])
            .arg(&file)
            .status()
            .unwrap()
            .success());
        let original = digest(&fs::read(&file).unwrap());
        let source = || Source::new(&paths, &file, None).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let cancelled = stage(&root, source(), &key, json!({}), Some(&ffmpeg), |n| {
            if n > 0 {
                Err(locked())
            } else {
                Ok(())
            }
        });
        assert!(cancelled.is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(digest(&fs::read(&file).unwrap()), original);
        let direct = stage(&root, source(), &key, json!({}), None, |_| Ok(())).unwrap();
        let staged = stage(
            &root,
            direct.retry_source().unwrap(),
            &key,
            json!({}),
            Some(&ffmpeg),
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        assert_eq!(staged.movie.meta.extension, "mp4");
        assert!(staged.movie.meta.converted_seconds.unwrap() > 5.);
        let id = staged.movie.id.clone();
        assert!(file.exists());
        assert!(staged.commit(&root, stamp, |_| Ok(())).unwrap());
        assert!(!file.exists());
        let movie = Movie::open(&root, &id, &key).unwrap();
        let playback = reader::Playback::new(Arc::new(movie), true);
        let request = hyper::Request::get("/test").body(vec![]).unwrap();
        let bytes = playback.0.request(&request, || true).unwrap().0.into_body();
        drop(playback);
        assert_eq!(&bytes[4..8], b"ftyp");
        let mut probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-count_packets",
                "-show_entries",
                "stream=codec_name",
                "-of",
                "json",
                "pipe:0",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        probe.stdin.take().unwrap().write_all(&bytes).unwrap();
        let report = probe.wait_with_output().unwrap();
        assert!(report.status.success());
        let streams = serde_json::from_slice::<Value>(&report.stdout).unwrap();
        assert_eq!(
            streams["streams"],
            json!([{"codec_name":"h264"},{"codec_name":"aac"},{"codec_name":"aac"}])
        );
        let mut decoder = Command::new(&ffmpeg)
            .args([
                "-xerror", "-v", "error", "-i", "pipe:0", "-map", "0", "-f", "null", "-",
            ])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        decoder.stdin.take().unwrap().write_all(&bytes).unwrap();
        assert!(decoder.wait().unwrap().success());
        let saved = root.join(id);
        assert_eq!(fs::read_dir(&saved).unwrap().count(), 3);
        assert_ne!(&fs::read(saved.join("stream")).unwrap()[..16], &bytes[..16]);
        fs::write(&file, b"broken video").unwrap();
        assert!(stage(&root, source(), &key, json!({}), Some(&ffmpeg), |_| Ok(())).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"broken video");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    }

    #[test]
    fn password_required_on_reopen_and_cannot_reinitialize() {
        let dir = tempfile::tempdir().unwrap();
        let pw = || Zeroizing::new("long passphrase 示例".to_owned());
        let root = dir.path();
        assert!(authenticate(root, Zeroizing::new("short".into()), true).is_err());
        let (master, _) = authenticate(root, pw(), true).unwrap();
        assert!(authenticate(root, pw(), true).is_err());
        assert!(authenticate(root, Zeroizing::new("a different password".into()), false).is_err());
        let (previous, stamp) = authenticate(root, pw(), false).unwrap();
        assert!(previous == master);
        let new_password = Zeroizing::new("new private passphrase".to_owned());
        change_password(root, stamp, &master, new_password.clone()).unwrap();
        assert!(authenticate(root, pw(), false).is_err());
        assert!(authenticate(root, new_password, false).unwrap().0 == master);
        fs::write(root.join("key"), b"bad").unwrap();
        assert!(authenticate(root, pw(), false).is_err());
    }

    #[test]
    fn sealed_movie_supports_ranges_seeking_reopening_and_authentication() {
        let (dir, paths, master, stamp) = setup();
        let root = root(&paths);
        let path = dir.path().join("private-family-name.mov");
        let bytes: Vec<u8> = (0..BLOCK * 2 + 311).map(|i| (i % 227) as u8).collect();
        fs::write(&path, &bytes).unwrap();
        let pending = stage(
            &root,
            Source::new(&paths, &path, None).unwrap(),
            &master,
            json!({}),
            None,
            |_| Ok(()),
        )
        .unwrap();
        assert!(path.exists());
        let id = pending.movie.id.clone();
        let preview = reader::Playback::new(pending.movie.clone(), false);
        let request = hyper::Request::get("/test")
            .header("range", format!("bytes={}-{}", BLOCK - 4, BLOCK + 7))
            .body(vec![])
            .unwrap();
        let (result, plan) = preview.0.request(&request, || true).unwrap();
        assert_eq!(
            result.body(),
            &bytes[BLOCK as usize - 4..BLOCK as usize + 8]
        );
        assert!(plan.is_none());
        drop(preview);
        assert!(pending.commit(&root, stamp, |_| Ok(())).unwrap());
        assert!(!path.exists());
        assert!(Movie::open(&root, "../key", &master).is_err());
        assert!(Movie::open(&root, &id, &Zeroizing::new([1; 32])).is_err());
        let movie = Movie::open(&root, &id, &master).unwrap();
        assert_eq!(movie.meta.title, "private-family-name.mov");
        let save = movie.prepare_progress(&master, stamp, 44.5).unwrap();
        save().unwrap();
        assert_eq!(list(&root, &master).unwrap()["items"][0]["position"], 44.5);
        for file in fs::read_dir(&movie.dir).unwrap() {
            let path = file.unwrap().path();
            let stored = fs::read(&path).unwrap();
            for sensitive in [b"private-family-name".as_slice(), &bytes[..64]] {
                assert!(!stored
                    .windows(sensitive.len())
                    .any(|chunk| chunk == sensitive));
            }
        }
        let req = |range: &str| {
            hyper::Request::get("/token")
                .header("range", range)
                .body(vec![])
                .unwrap()
        };
        let playback = reader::Playback::new(Arc::new(movie), true);
        let (res, plan) = playback.0.request(&req("bytes=-100"), || true).unwrap();
        assert_eq!(res.status(), 206);
        assert_eq!(res.headers()["cache-control"], "private, no-store");
        assert_eq!(res.body(), &bytes[bytes.len() - 100..]);
        assert!(plan.is_none());
        for invalid in [
            "bytes=5000000-",
            "bytes=18446744073709551615-",
            "bytes=1-2,4-7",
        ] {
            assert_eq!(
                playback
                    .0
                    .request(&req(invalid), || true)
                    .unwrap()
                    .0
                    .status(),
                416
            );
        }
        let path = root.join(&id).join("stream");
        let mut altered = fs::read(&path).unwrap();
        altered[100] ^= 1;
        fs::write(path, altered).unwrap();
        assert!(playback.0.request(&req("bytes=0-0"), || true).is_err());
        drop(playback);
        Movie::open(&root, &id, &master).unwrap().delete().unwrap();
        assert!(!root.join(id).exists());
    }

    #[test]
    fn cancelled_or_unverified_import_preserves_original() {
        let (dir, paths, key, stamp) = setup();
        let root = root(&paths);
        let path = dir.path().join("source.mp4");
        fs::write(&path, b"some original bytes").unwrap();
        let source = || Source::new(&paths, &path, None).unwrap();
        assert!(stage(&root, source(), &key, json!({}), None, |_| Err(locked())).is_err());
        let pending = stage(&root, source(), &key, json!({}), None, |_| Ok(())).unwrap();
        drop(pending);
        assert!(path.exists());
        let pending = stage(&root, source(), &key, json!({}), None, |_| Ok(())).unwrap();
        fs::write(&path, b"edited movie").unwrap();
        assert!(pending.commit(&root, stamp, |_| Ok(())).is_err());
        let pending = stage(&root, source(), &key, json!({}), None, |_| Ok(())).unwrap();
        fs::write(root.join("key"), b"changed").unwrap();
        assert!(pending.commit(&root, stamp, |_| Ok(())).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"edited movie");
        fs::hard_link(&path, dir.path().join("other.mp4")).unwrap();
        assert!(Source::new(&paths, &path, None).is_err());
        assert_eq!(list(&root, &key).unwrap()["items"], json!([]));
    }

    #[test]
    fn changes_during_preview_and_lock_during_verification_preserve_source() {
        let (dir, paths, key, stamp) = setup();
        let root = root(&paths);
        let path = dir.path().join("test.mp4");
        fs::write(&path, b"original bytes").unwrap();
        let start = || {
            stage(
                &root,
                Source::new(&paths, &path, None).unwrap(),
                &key,
                json!({}),
                None,
                |_| Ok(()),
            )
            .unwrap()
        };
        for name in ["stream", "index", "0"] {
            let pending = start();
            let file = pending.stage.path().join(name);
            let mut contents = fs::read(&file).unwrap();
            contents[0] ^= 1;
            fs::write(file, contents).unwrap();
            assert!(pending.commit(&root, stamp, |_| Ok(())).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"original bytes");
        }
        let pending = start();
        fs::remove_file(pending.stage.path().join("stream")).unwrap();
        assert!(pending.commit(&root, stamp, |_| Ok(())).is_err());
        assert!(start().commit(&root, stamp, |_| Err(locked())).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original bytes");
        assert_eq!(list(&root, &key).unwrap()["items"], json!([]));
    }

    #[test]
    fn moving_a_library_item_removes_public_media_and_captions() {
        let (dir, paths, key, stamp) = setup();
        let root = root(&paths);
        let file = dir.path().join("library.mp4");
        fs::write(&file, b"test bytes").unwrap();
        let roots = Roots::load(&paths).unwrap();
        let mut item = roots.stage(&paths, &file).unwrap();
        let info = item.commit(None, 0, 60.).unwrap();
        let id = info["id"].as_str().unwrap();
        let log = Cache::library(&item.folder, &item.path, 0).unwrap();
        log.snapshot(
            &json!({"language":"zh","segments":[{"text":"保密字幕"}]}),
            "zh",
        )
        .unwrap();
        let staged = stage(
            &root,
            Source::new(&paths, &item.path, Some(id)).unwrap(),
            &key,
            json!({"position":12.34,"patches":{"edits":"保密校对"}}),
            None,
            |_| Ok(()),
        )
        .unwrap();
        let new_id = staged.movie.id.clone();
        assert!(staged.commit(&root, stamp, |_| Ok(())).unwrap());
        assert!(!item.folder.exists());
        assert!(roots.entries().unwrap().is_empty());
        let movie = Movie::open(&root, &new_id, &key).unwrap();
        assert_eq!(movie.position(&key).unwrap(), 12.34);
        let records = movie.captions(&key).unwrap();
        assert_eq!(
            records["subtitles-0.jsonl"]["segments"][0]["text"],
            "保密字幕"
        );
        assert_eq!(records["edits"]["patches"]["edits"], "保密校对");
        for entry in fs::read_dir(&movie.dir).unwrap() {
            let data = fs::read(entry.unwrap().path()).unwrap();
            assert!(!String::from_utf8_lossy(&data).contains("保密"));
        }
        let backup = dir.path().join("public.zip");
        assert_eq!(crate::data::backup(&paths, &backup, json!({})).unwrap(), 0);
        let cancelled =
            Movie::open(&root, &new_id, &key)
                .unwrap()
                .prepare_restore(&paths, &key, |p| if p > 0 { Err(locked()) } else { Ok(()) });
        assert!(cancelled.is_err());
        assert!(roots.entries().unwrap().is_empty());
        assert!(movie.dir.exists());
        let result = movie
            .prepare_restore(&paths, &key, |_| Ok(()))
            .unwrap()
            .publish()
            .unwrap();
        assert_eq!(result["removed"], true);
        assert_eq!(result["edits"]["patches"]["edits"], "保密校对");
        assert_eq!(result["item"]["position"], 12.34);
        assert!(!root.join(&new_id).exists());
        let restored = roots.open(result["item"]["id"].as_str().unwrap()).unwrap();
        assert_eq!(fs::read(&restored.path).unwrap(), b"test bytes");
        let cache = Cache::library(&restored.folder, &restored.path, 0).unwrap();
        assert_eq!(
            cache.load().unwrap().unwrap()["segments"][0]["text"],
            "保密字幕"
        );
    }
}
