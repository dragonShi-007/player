//! A playback URL owns its cache. Workers may outlive the URL, but never
//! retain a decrypted block, an open key or a write permit across disk I/O.
use super::*;
use hyper::{Request, Response};
use std::{collections::VecDeque, ops::Range, sync::Mutex};

const CAPACITY: usize = 8; // MiB of plaintext, including look-ahead
const LOOK_AHEAD: u64 = 2;
const LARGE_READ: u64 = BLOCK / 2;

struct Block {
    number: u64,
    bytes: Zeroizing<Vec<u8>>,
}

struct State {
    movie: Option<Arc<Movie>>,
    blocks: VecDeque<Block>, // least recently used first
    generation: u64,
    last_end: Option<u64>,
}

impl State {
    fn current(&self) -> AppResult<&Movie> {
        self.movie.as_deref().ok_or_else(locked)
    }

    fn touch(&mut self, number: u64) -> bool {
        let Some(index) = self.blocks.iter().position(|b| b.number == number) else {
            return false;
        };
        let block = self.blocks.remove(index).unwrap();
        self.blocks.push_back(block);
        true
    }
}

/// This owner is never cloned. Replacing a route, closing playback or
/// destroying the session synchronously revokes every worker's reader.
pub struct Playback(pub Arc<Reader>);

impl Playback {
    pub fn new(movie: Arc<Movie>, preload: bool) -> Self {
        Self(Arc::new(Reader {
            stream: movie.dir.join("stream"),
            len: movie.meta.len,
            preload,
            io: Mutex::new(()),
            state: Mutex::new(State {
                movie: Some(movie),
                blocks: VecDeque::with_capacity(CAPACITY),
                generation: 0,
                last_end: None,
            }),
        }))
    }

    pub fn movie(&self) -> AppResult<Arc<Movie>> {
        self.0
            .state
            .lock()
            .unwrap()
            .movie
            .clone()
            .ok_or_else(locked)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        state.movie = None;
        // Drop Zeroizing buffers now, even with outstanding Arc<Reader>s.
        state.blocks.clear();
    }
}

pub struct Reader {
    stream: PathBuf,
    len: u64,
    preload: bool,
    // Serialize disk reads, including speculative ones, but never wait for
    // disk on the window thread to revoke a session.
    io: Mutex<()>,
    state: Mutex<State>,
}

pub struct Ahead {
    generation: u64,
    blocks: Range<u64>,
}

impl Reader {
    // Called under the IO gate. Disk reads are ciphertext only. Recheck
    // authorization under the same mutex as eviction, decryption and revoke.
    fn fill(&self, file: &mut Option<File>, number: u64, ahead: Option<u64>) -> AppResult<()> {
        {
            let mut state = self.state.lock().unwrap();
            state.current()?;
            if ahead.is_some_and(|g| g != state.generation) {
                return Err(locked());
            }
            if state.touch(number) {
                return Ok(());
            }
        }
        if file.is_none() {
            *file = Some(File::open(&self.stream)?);
        }
        let mut bytes = Movie::read_block(file.as_mut().unwrap(), self.len, number)?;
        let mut state = self.state.lock().unwrap();
        state.current()?;
        if ahead.is_some_and(|g| g != state.generation) {
            return Err(locked());
        }
        if state.blocks.len() == CAPACITY {
            // Wipe before decrypting the replacement, not after exceeding the cap.
            state.blocks.pop_front();
        }
        state.current()?.decrypt_block(number, &mut bytes)?;
        state.blocks.push_back(Block { number, bytes });
        Ok(())
    }

    pub(crate) fn length(&self) -> u64 {
        self.len
    }

    // Copy directly into mpv's buffer. At most one encrypted block is
    // needed per call. Playback::drop revokes even a retained native reader.
    pub(crate) fn read_at(&self, offset: u64, out: &mut [u8]) -> AppResult<usize> {
        let _io = self.io.lock().unwrap();
        if offset >= self.len || out.is_empty() {
            return Ok(0);
        }
        let number = offset / BLOCK;
        self.fill(&mut None, number, None)?;
        let state = self.state.lock().unwrap();
        state.current()?;
        let block = state
            .blocks
            .iter()
            .find(|b| b.number == number)
            .ok_or_else(damaged)?;
        let start = (offset % BLOCK) as usize;
        let n = out.len().min(block.bytes.len() - start);
        out[..n].copy_from_slice(&block.bytes[start..start + n]);
        Ok(n)
    }

    pub fn request(
        &self,
        req: &Request<Vec<u8>>,
        authorized: impl FnOnce() -> bool,
    ) -> AppResult<(Response<Vec<u8>>, Option<Ahead>)> {
        let (plan, ahead) = {
            let mut state = self.state.lock().unwrap();
            let plan = response_plan(state.current()?, req)?;
            let range = plan.body();
            if range.is_empty() {
                return Ok((plan.map(|_| Vec::new()), None));
            }
            // A new request (including a seek) supersedes all older plans.
            state.generation = state.generation.wrapping_add(1);
            let sequential = state.last_end == Some(range.start);
            state.last_end = Some(range.end);
            let next = range.end.div_ceil(BLOCK);
            let end = (next + LOOK_AHEAD).min(self.len.div_ceil(BLOCK));
            let warm = self.preload
                && next < end
                && (range.end - range.start >= LARGE_READ
                    || sequential && range.end - range.start >= 4096);
            let ahead = warm.then_some(Ahead {
                generation: state.generation,
                blocks: next..end,
            });
            (plan, ahead)
        };
        let _io = self.io.lock().unwrap();
        let range = plan.body();
        let required = range.start / BLOCK..range.end.div_ceil(BLOCK);
        // A 4 MiB response touches at most five blocks. Touch them in order
        // under the gate so they remain resident until the copy is complete.
        let mut file = None;
        for block in required.clone() {
            self.fill(&mut file, block, None)?;
        }
        // Don't assemble plaintext for a stale/expired URL. Never acquire the
        // session mutex while holding the cache mutex (revocation takes both).
        if !authorized() {
            return Err(locked());
        }
        let state = self.state.lock().unwrap();
        state.current()?;
        let mut body = Zeroizing::new(Vec::with_capacity((range.end - range.start) as usize));
        for number in required {
            let block = state
                .blocks
                .iter()
                .find(|b| b.number == number)
                .ok_or_else(damaged)?;
            let from = range.start.saturating_sub(number * BLOCK) as usize;
            let to = (range.end - number * BLOCK).min(BLOCK) as usize;
            body.extend_from_slice(&block.bytes[from..to]);
        }
        // Tauri takes ownership of the requested bytes. No second response
        // copy is retained here or by the read-ahead worker.
        Ok((plan.map(|_| std::mem::take(&mut *body)), ahead))
    }

    // Reuse the URI worker only after handing off the response. Yield to
    // demand reads between blocks; prefetch never extends the session's TTL.
    pub fn prefetch(&self, ahead: Ahead) {
        let mut file = None;
        for number in ahead.blocks {
            let Ok(_io) = self.io.try_lock() else { break };
            if self
                .fill(&mut file, number, Some(ahead.generation))
                .is_err()
            {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(count: u64) -> (tempfile::TempDir, Playback) {
        let dir = tempfile::tempdir().unwrap();
        let len = count * BLOCK + 31;
        let mut file = File::create_new(dir.path().join("stream")).unwrap();
        let mut stream = Sealer::new(&mut file, len).unwrap();
        for number in 0..count {
            stream.append(vec![number as u8; BLOCK as usize]).unwrap();
        }
        stream.append(vec![count as u8; 31]).unwrap();
        let (key, _) = stream.finish();
        let owner = test_owner_at(&dir, key, len);
        (dir, owner)
    }

    fn test_owner_at(dir: &tempfile::TempDir, key: Key, len: u64) -> Playback {
        let movie = Movie {
            id: String::new(),
            key,
            dir: dir.path().to_owned(),
            meta: Metadata {
                len,
                title: "private".into(),
                poster: None,
                extension: "mp4".into(),
                converted_seconds: None,
                position: 0.,
                track: 0,
                files: vec![],
            },
        };
        Playback::new(Arc::new(movie), true)
    }

    #[tokio::test]
    async fn mpv_encrypted_stream_seeks_and_revokes() {
        use crate::mpv::{Action, Decoder};
        use std::io::Read;
        let Some(path) = std::env::var_os("DAOWAVE_MPV_SAMPLE") else {
            return;
        };
        let mut input = File::open(path).unwrap();
        let len = input.metadata().unwrap().len();
        // Do not duplicate multi-gigabyte stress samples.
        if len > 64 << 20 {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut output = File::create(dir.path().join("stream")).unwrap();
        let mut sealer = Sealer::new(&mut output, len).unwrap();
        for i in 0..len.div_ceil(BLOCK) {
            let mut bytes = vec![0; (len - i * BLOCK).min(BLOCK) as usize];
            input.read_exact(&mut bytes).unwrap();
            sealer.append(bytes).unwrap();
        }
        let (key, _) = sealer.finish();
        let owner = test_owner_at(&dir, key, len);
        let reader = owner.0.clone();
        let (client, _) = Decoder::private(reader.clone(), 0).unwrap();
        assert_eq!(
            client.frame(160, 90, true).await.unwrap().len(),
            160 * 90 * 4
        );
        client.control(Action::Seek(1.)).unwrap();
        drop(owner);
        assert!(reader.read_at(0, &mut [0; 32]).is_err());
        assert!(resident(&reader).is_empty());
    }

    fn get(start: u64, size: u64) -> Request<Vec<u8>> {
        Request::get("/ticket")
            .header("range", format!("bytes={}-{}", start, start + size - 1))
            .body(vec![])
            .unwrap()
    }

    fn resident(reader: &Reader) -> Vec<u64> {
        let state = reader.state.lock().unwrap();
        assert!(state.blocks.iter().map(|b| b.bytes.len()).sum::<usize>() <= 8 * 1024 * 1024);
        state.blocks.iter().map(|b| b.number).collect()
    }

    #[test]
    fn native_reads_stop_at_block_edges_and_revoke_with_owner() {
        let (_dir, owner) = fixture(3);
        let reader = owner.0.clone();
        let mut bytes = [0; 16];
        assert_eq!(reader.read_at(BLOCK - 5, &mut bytes).unwrap(), 5);
        assert_eq!(reader.read_at(BLOCK, &mut bytes).unwrap(), 16);
        assert_eq!(reader.read_at(reader.length(), &mut bytes).unwrap(), 0);
        drop(owner);
        assert!(reader.read_at(BLOCK, &mut bytes).is_err());
        assert!(resident(&reader).is_empty());
    }

    #[test]
    fn sequential_hits_work_without_disk_and_seek_supersedes_old_prefetch() {
        let (dir, owner) = fixture(9);
        let reader = &owner.0;
        let head = Request::head("/ticket").body(vec![]).unwrap();
        assert!(reader.request(&head, || true).unwrap().1.is_none());
        assert!(resident(reader).is_empty());
        assert!(reader.request(&get(0, 4096), || true).unwrap().1.is_none());
        let (_, next) = reader.request(&get(4096, 4096), || true).unwrap();
        reader.prefetch(next.unwrap());
        assert_eq!(resident(reader), vec![0, 1, 2]);

        // Even after the file goes offline, a cross-block cache hit is valid.
        let other = dir.path().join("offline");
        fs::rename(&reader.stream, &other).unwrap();
        let (res, _) = reader.request(&get(BLOCK - 2, 4), || true).unwrap();
        assert_eq!(res.body(), &[0, 0, 1, 1]);
        assert!(reader.request(&get(4 * BLOCK, 4), || true).is_err());
        fs::rename(other, &reader.stream).unwrap();
        let (_, old) = reader.request(&get(2 * BLOCK, BLOCK), || true).unwrap();
        let (_, recent) = reader.request(&get(7 * BLOCK, BLOCK), || true).unwrap();
        reader.prefetch(old.unwrap());
        assert!(!resident(reader).contains(&3));
        reader.prefetch(recent.unwrap());
        assert!(resident(reader).ends_with(&[8, 9]));
        let (tail, plan) = reader.request(&get(9 * BLOCK, 32), || true).unwrap();
        assert_eq!(tail.body(), &[9; 31]);
        assert!(plan.is_none());
    }

    #[test]
    fn lru_respects_cap_including_lookahead_and_rechecks_evicted_ciphertext() {
        let (_dir, owner) = fixture(11);
        let reader = &owner.0;
        for n in 0..8 {
            reader.request(&get(n * BLOCK, 1), || true).unwrap();
        }
        assert_eq!(resident(reader), (0..8).collect::<Vec<_>>());
        reader.request(&get(0, 1), || true).unwrap();
        let (_, plan) = reader.request(&get(8 * BLOCK, BLOCK), || true).unwrap();
        reader.prefetch(plan.unwrap());
        assert_eq!(resident(reader), [4, 5, 6, 7, 0, 8, 9, 10]);
        let mut out = fs::OpenOptions::new()
            .write(true)
            .open(&reader.stream)
            .unwrap();
        out.seek(SeekFrom::Start(BLOCK + TAG)).unwrap();
        out.write_all(&[0; 16]).unwrap();
        drop(out);
        assert!(reader.request(&get(BLOCK, 1), || true).is_err());
        assert!(!resident(reader).contains(&1));
        let (res, _) = reader
            .request(&get(4 * BLOCK + 2, 6 * BLOCK), || true)
            .unwrap();
        assert_eq!(res.body().len(), 4 * BLOCK as usize);
        assert_eq!(res.body()[0], 4);
        assert_eq!(res.body().last(), Some(&8));
        assert_eq!(resident(reader).len(), CAPACITY);
    }

    #[test]
    fn lock_during_a_request_revokes_retained_workers_and_drops_the_key() {
        let (_dir, owner) = fixture(3);
        let movie = Arc::downgrade(&owner.movie().unwrap());
        let worker = owner.0.clone();
        let (_, ahead) = worker.request(&get(0, BLOCK), || true).unwrap();
        assert_eq!(resident(&worker), [0]);
        // Suspend the worker between disk I/O and response assembly. Revoke
        // without waiting for its I/O gate, then let it finish the request.
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let request = scope.spawn(|| {
                worker.request(&get(BLOCK, 16), || {
                    barrier.wait();
                    barrier.wait();
                    true
                })
            });
            barrier.wait();
            drop(owner);
            barrier.wait();
            assert!(request.join().unwrap().is_err());
        });
        assert!(movie.upgrade().is_none());
        worker.prefetch(ahead.unwrap());
        assert!(worker.request(&get(0, 1), || true).is_err());
        assert!(resident(&worker).is_empty());
    }
}
