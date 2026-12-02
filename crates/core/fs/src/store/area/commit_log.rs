//! The area's write-ahead log: every commit of the area is a frame appended to `area.log`, with
//! one `write`, and nothing else is written for it until a checkpoint. The index database holds
//! what was committed up to the last checkpoint; the log holds every commit since, and the
//! area's [`super::overlay`] answers for them in memory meanwhile.
//!
//! What a commit promises:
//! - once it answers, a process killed at any instant keeps it: the frame is in the kernel's
//!   hands, and opening the area applies the log again;
//! - a commit that waits for the disk, and every commit before a barrier ([`super::FileArea::sync_db`]),
//!   survives a power loss too: the barrier syncs the log, one sequential flush for all the
//!   commits since the last;
//! - a commit that does not wait (a store syncing on a window) can be lost to a power loss until
//!   the next barrier, which a window runs every [`crate::fs::SYNC_WINDOW`].
//!
//! A commit may name bytes not on the disk yet (a window's pack appends and entry files). A
//! barrier syncs those bytes before the log, and first seals the file commits are appended to as
//! a segment, `area.log.<n>`: a commit made while it syncs goes into a new `area.log`, which no
//! sync of the sealed one covers, so a record never reaches the disk before the bytes it names.
//!
//! A checkpoint seals the log too, and once the bytes its segments name are synced writes what
//! they held into the database in one transaction that waits for the disk, and removes them.
//! Opening the area applies the segments in order and then `area.log`, and checkpoints them.
//!
//! A frame is the length of its writes, a checksum of them and the writes: a frame cut off by a
//! kill in the middle of its `write`, or not whole on disk, ends the log there. An append that
//! fails is cut off again before the next one, so it never hides the frames after it.

use std::borrow::Cow;
use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::AreaKey;

/// What one commit of the area writes, as the log keeps it and the database applies it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Write<'a> {
    /// Small blobs stored inline under their hashes.
    Inline(Vec<(AreaKey, Cow<'a, [u8]>)>),
    RemoveInline(AreaKey),
    Outboard(AreaKey, Cow<'a, [u8]>),
    Reference(Cow<'a, str>, AreaKey),
    /// An entry's chunk index: each chunk's hash, offset and length.
    Chunks(AreaKey, Cow<'a, [([u8; 32], u64, u32)]>),
    Origin(AreaKey, Cow<'a, str>),
    /// Entries' stored states, each already encoded.
    Entries(Vec<(AreaKey, Cow<'a, [u8]>)>),
    /// An entry gone: its stored state, outboard, origin, chunk index and pack location.
    Unpersist(AreaKey),
    /// Where in which pack an entry's bytes are (`(pack, base)`), or that they are in a file of
    /// its own again.
    Packed(AreaKey, Option<(u64, u64)>),
    /// Writes committed as one, as an entry and its chunk index are.
    Batch(Vec<Write<'a>>),
}

const INLINE: u8 = 1;
const REMOVE_INLINE: u8 = 2;
const OUTBOARD: u8 = 3;
const REFERENCE: u8 = 4;
const CHUNKS: u8 = 5;
const ORIGIN: u8 = 6;
const ENTRIES: u8 = 7;
const UNPERSIST: u8 = 8;
const BATCH: u8 = 9;
const PACKED: u8 = 10;

/// A frame's length and checksum before its writes.
const HEADER: usize = 8;

impl Write<'_> {
    /// The inline blobs this write removes.
    pub(super) fn removes_inline(&self) -> Vec<AreaKey> {
        match self {
            Self::RemoveInline(key) => vec![*key],
            Self::Batch(writes) => writes.iter().flat_map(Write::removes_inline).collect(),
            _ => Vec::new(),
        }
    }

    /// About how many bytes [`Self::encode`] adds: the blobs' and keys' at least, so a frame is
    /// allocated once.
    fn encoded_len(&self) -> usize {
        let blobs = |list: &[(AreaKey, Cow<'_, [u8]>)]| {
            list.iter()
                .map(|(_, value)| value.len().saturating_add(48))
                .sum::<usize>()
                .saturating_add(9)
        };
        match self {
            Self::Inline(list) | Self::Entries(list) => blobs(list),
            Self::Outboard(_, data) => data.len().saturating_add(41),
            Self::Chunks(_, chunks) => chunks.len().saturating_mul(44).saturating_add(41),
            Self::Batch(writes) => writes
                .iter()
                .map(Write::encoded_len)
                .sum::<usize>()
                .saturating_add(9),
            Self::RemoveInline(_)
            | Self::Reference(..)
            | Self::Origin(..)
            | Self::Unpersist(_)
            | Self::Packed(..) => 64,
        }
    }

    /// Encode the write onto `out`, noting in `inline_at` where in `out` each inline blob's
    /// bytes are, in the order the write lists them.
    fn encode(&self, out: &mut Vec<u8>, inline_at: &mut Vec<usize>) {
        fn bytes(out: &mut Vec<u8>, bytes: &[u8]) {
            out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            out.extend_from_slice(bytes);
        }
        fn blobs(
            out: &mut Vec<u8>,
            tag: u8,
            blobs: &[(AreaKey, Cow<'_, [u8]>)],
            mut at: Option<&mut Vec<usize>>,
        ) {
            out.push(tag);
            out.extend_from_slice(&(blobs.len() as u64).to_le_bytes());
            for (key, value) in blobs {
                out.extend_from_slice(key);
                if let Some(at) = at.as_deref_mut() {
                    at.push(out.len().saturating_add(8));
                }
                bytes(out, value);
            }
        }
        match self {
            Self::Inline(list) => blobs(out, INLINE, list, Some(inline_at)),
            Self::Entries(list) => blobs(out, ENTRIES, list, None),
            Self::RemoveInline(key) => {
                out.push(REMOVE_INLINE);
                out.extend_from_slice(key);
            }
            Self::Outboard(key, data) => {
                out.push(OUTBOARD);
                out.extend_from_slice(key);
                bytes(out, data);
            }
            Self::Reference(tag, key) => {
                out.push(REFERENCE);
                bytes(out, tag.as_bytes());
                out.extend_from_slice(key);
            }
            Self::Chunks(key, chunks) => {
                out.push(CHUNKS);
                out.extend_from_slice(key);
                out.extend_from_slice(&(chunks.len() as u64).to_le_bytes());
                for (hash, offset, len) in chunks.iter() {
                    out.extend_from_slice(hash);
                    out.extend_from_slice(&offset.to_le_bytes());
                    out.extend_from_slice(&len.to_le_bytes());
                }
            }
            Self::Origin(key, origin) => {
                out.push(ORIGIN);
                out.extend_from_slice(key);
                bytes(out, origin.as_bytes());
            }
            Self::Unpersist(key) => {
                out.push(UNPERSIST);
                out.extend_from_slice(key);
            }
            Self::Packed(key, at) => {
                out.push(PACKED);
                out.extend_from_slice(key);
                match at {
                    Some((pack, base)) => {
                        out.push(1);
                        out.extend_from_slice(&pack.to_le_bytes());
                        out.extend_from_slice(&base.to_le_bytes());
                    }
                    None => out.push(0),
                }
            }
            Self::Batch(writes) => {
                out.push(BATCH);
                out.extend_from_slice(&(writes.len() as u64).to_le_bytes());
                for write in writes {
                    write.encode(out, inline_at);
                }
            }
        }
    }

    fn decode(frame: &mut Reader<'_>) -> Option<Write<'static>> {
        Some(match frame.u8()? {
            INLINE => Write::Inline(frame.blobs()?),
            ENTRIES => Write::Entries(frame.blobs()?),
            REMOVE_INLINE => Write::RemoveInline(frame.key()?),
            OUTBOARD => Write::Outboard(frame.key()?, Cow::Owned(frame.bytes()?.to_vec())),
            REFERENCE => {
                let tag = String::from_utf8(frame.bytes()?.to_vec()).ok()?;
                Write::Reference(Cow::Owned(tag), frame.key()?)
            }
            CHUNKS => {
                let key = frame.key()?;
                let count = frame.count(44)?;
                let mut chunks = Vec::with_capacity(count);
                for _ in 0..count {
                    chunks.push((frame.key()?, frame.u64()?, frame.u32()?));
                }
                Write::Chunks(key, Cow::Owned(chunks))
            }
            ORIGIN => {
                let key = frame.key()?;
                let origin = String::from_utf8(frame.bytes()?.to_vec()).ok()?;
                Write::Origin(key, Cow::Owned(origin))
            }
            UNPERSIST => Write::Unpersist(frame.key()?),
            PACKED => {
                let key = frame.key()?;
                let at = match frame.u8()? {
                    0 => None,
                    1 => Some((frame.u64()?, frame.u64()?)),
                    _ => return None,
                };
                Write::Packed(key, at)
            }
            BATCH => {
                let count = frame.count(1)?;
                let mut writes = Vec::with_capacity(count);
                for _ in 0..count {
                    writes.push(Write::decode(frame)?);
                }
                Write::Batch(writes)
            }
            _ => return None,
        })
    }
}

/// Reads a frame's writes, `None` once they do not read.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn key(&mut self) -> Option<AreaKey> {
        self.take(32)?.try_into().ok()
    }

    /// A count of items at least `each` bytes long, never more than the frame holds.
    fn count(&mut self, each: usize) -> Option<usize> {
        let count = usize::try_from(self.u64()?).ok()?;
        (count.checked_mul(each)? <= self.0.len()).then_some(count)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = usize::try_from(self.u64()?).ok()?;
        self.take(len)
    }

    fn blobs(&mut self) -> Option<Vec<(AreaKey, Cow<'static, [u8]>)>> {
        let count = self.count(40)?;
        let mut blobs = Vec::with_capacity(count);
        for _ in 0..count {
            blobs.push((self.key()?, Cow::Owned(self.bytes()?.to_vec())));
        }
        Some(blobs)
    }
}

fn checksum(writes: &[u8]) -> [u8; 4] {
    let hash = blake3::hash(writes);
    let (sum, _) = hash
        .as_bytes()
        .split_first_chunk::<4>()
        .unwrap_or((&[0; 4], &[]));
    *sum
}

/// The log a commit is appended to.
const LOG: &str = "area.log";

/// The name of the log's segment `n`: a file the log appended to until a barrier or a
/// checkpoint sealed it, numbered in the order they were sealed.
fn segment_name(n: u64) -> String {
    format!("{LOG}.{n:016x}")
}

/// The log's sealed segments under `dir`, oldest first.
fn segments(dir: &Path) -> io::Result<Vec<(u64, PathBuf)>> {
    let mut segments = Vec::new();
    for file in std::fs::read_dir(dir)? {
        let file = file?;
        let number = file
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(LOG)?.strip_prefix('.'))
            .and_then(|n| u64::from_str_radix(n, 16).ok());
        if let Some(n) = number {
            segments.push((n, file.path()));
        }
    }
    segments.sort_unstable_by_key(|(n, _)| *n);
    Ok(segments)
}

/// The log of an area kept under one directory: the file commits are appended to, and the
/// segments sealed before it that no checkpoint wrote into the database yet.
pub(super) struct CommitLog {
    dir: PathBuf,
    file: Arc<File>,
    /// Bytes the file appended to holds.
    len: u64,
    /// Bytes of it known to be on the disk.
    synced: u64,
    /// Bytes and frames committed, and segments sealed, since a checkpoint last set the log
    /// aside.
    held: u64,
    frames: u64,
    sealed: u64,
    /// Changes whenever the file appended to does: a sync of an earlier one says nothing of it.
    generation: u64,
    /// Syncs of the file appended to under way.
    syncing: u32,
    /// The number the next segment sealed takes.
    next_segment: u64,
    /// Sealed segments not known to be on the disk, oldest first.
    unsynced_segments: Vec<(u64, Arc<File>)>,
    /// Whether a segment was sealed since the directory was last synced: until it is, a power
    /// loss could bring back a sealed segment under the new file's name.
    names_unsynced: bool,
    /// The segments a checkpoint is writing into the database: every one numbered below this.
    checkpointing_below: Option<u64>,
}

/// What a sync of the file appended to flushes: the file as it stood, and how far it reached.
pub(super) struct ToSync {
    file: Arc<File>,
    len: u64,
    generation: u64,
}

impl ToSync {
    /// Flush the log up to where it reached. No lock is held meanwhile: commits go on, and a
    /// sync that began after them covers them.
    pub(super) fn sync(&self) -> io::Result<()> {
        super::sync_data(&self.file)
    }
}

fn open_log(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)
}

impl CommitLog {
    pub(super) fn open(dir: &Path) -> io::Result<Self> {
        let file = open_log(&dir.join(LOG))?;
        // The log's name is on the disk before a sync of the log answers for what it holds.
        tilo_files::native::atomic::sync_directory(dir)?;
        let len = file.metadata()?.len();
        let next_segment = segments(dir)?
            .last()
            .map_or(0, |(n, _)| n.saturating_add(1));
        Ok(Self {
            dir: dir.to_path_buf(),
            file: Arc::new(file),
            len,
            synced: 0,
            held: len,
            frames: 0,
            sealed: 0,
            generation: 0,
            syncing: 0,
            next_segment,
            unsynced_segments: Vec::new(),
            names_unsynced: false,
            checkpointing_below: None,
        })
    }

    /// The writes the log holds, its segments' first, in the order they were committed, each
    /// file's up to its first frame that is not whole.
    pub(super) fn read(&self) -> io::Result<Vec<Write<'static>>> {
        let mut writes = Vec::new();
        for (_, path) in segments(&self.dir)? {
            writes.extend(read_frames(&path)?);
        }
        writes.extend(read_frames(&self.dir.join(LOG))?);
        Ok(writes)
    }

    /// What a sync of the file appended to flushes now; `None` when the disk holds all of it
    /// already. Until [`Self::sync_ended`], a commit naming bytes not on the disk seals the
    /// file before it is appended ([`Self::syncing`]).
    pub(super) fn begin_sync(&mut self) -> Option<ToSync> {
        (self.synced < self.len).then(|| {
            self.syncing = self.syncing.saturating_add(1);
            ToSync {
                file: Arc::clone(&self.file),
                len: self.len,
                generation: self.generation,
            }
        })
    }

    /// A sync [`Self::begin_sync`] began ended, and reached the disk when `done`.
    pub(super) fn sync_ended(&mut self, synced: &ToSync, done: bool) {
        if synced.generation == self.generation {
            self.syncing = self.syncing.saturating_sub(1);
            if done {
                self.synced = self.synced.max(synced.len);
            }
        }
    }

    /// Whether a sync of the file appended to is under way.
    pub(super) const fn syncing(&self) -> bool {
        self.syncing > 0
    }

    /// Whether frames wait for a sync.
    pub(super) fn has_unsynced(&self) -> bool {
        self.synced < self.len || !self.unsynced_segments.is_empty()
    }

    /// Seal the file appended to as the next segment, and go on in a new one.
    pub(super) fn seal(&mut self) -> io::Result<()> {
        if self.len == 0 {
            return Ok(());
        }
        let segment = self.dir.join(segment_name(self.next_segment));
        std::fs::rename(self.dir.join(LOG), &segment)?;
        let file = match open_log(&self.dir.join(LOG)) {
            Ok(file) => Arc::new(file),
            Err(error) => {
                let _ = std::fs::rename(&segment, self.dir.join(LOG));
                return Err(error);
            }
        };
        let sealed = std::mem::replace(&mut self.file, file);
        // A sync under way may have begun before the last frames were appended.
        if self.synced < self.len || self.syncing > 0 {
            self.unsynced_segments.push((self.next_segment, sealed));
        }
        self.next_segment = self.next_segment.saturating_add(1);
        self.sealed = self.sealed.saturating_add(1);
        self.len = 0;
        self.synced = 0;
        self.syncing = 0;
        self.generation = self.generation.wrapping_add(1);
        self.names_unsynced = true;
        Ok(())
    }

    /// The sealed segments not known to be on the disk, and whether the directory needs a sync
    /// for their names, for a barrier to sync; it hands back what it could not
    /// ([`Self::unsynced_again`]).
    pub(super) fn take_unsynced_segments(&mut self) -> (Vec<(u64, Arc<File>)>, bool) {
        (
            std::mem::take(&mut self.unsynced_segments),
            std::mem::take(&mut self.names_unsynced),
        )
    }

    /// Segments [`Self::take_unsynced_segments`] took that did not reach the disk.
    pub(super) fn unsynced_again(&mut self, segments: Vec<(u64, Arc<File>)>, names: bool) {
        let later = std::mem::replace(&mut self.unsynced_segments, segments);
        self.unsynced_segments.extend(later);
        self.names_unsynced |= names;
    }

    /// Set the log aside for a checkpoint: everything committed so far is in segments the
    /// checkpoint writes into the database, and commits go on in a new file.
    pub(super) fn set_aside(&mut self) -> io::Result<()> {
        self.seal()?;
        self.checkpointing_below = Some(self.next_segment);
        self.held = 0;
        self.frames = 0;
        self.sealed = 0;
        Ok(())
    }

    /// The database holds what the log set aside held: its segments go, oldest first, so one
    /// a failure leaves is never applied after a later one.
    pub(super) fn checkpointed(&mut self) -> io::Result<()> {
        let Some(below) = self.checkpointing_below else {
            return Ok(());
        };
        self.unsynced_segments.retain(|(n, _)| *n >= below);
        for (n, path) in segments(&self.dir)? {
            if n >= below {
                break;
            }
            match std::fs::remove_file(path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        self.checkpointing_below = None;
        Ok(())
    }
}

/// The writes the log at `path` holds, up to its first frame that is not whole; none when there
/// is no such log.
fn read_frames(path: &Path) -> io::Result<Vec<Write<'static>>> {
    let mut bytes = Vec::new();
    match File::open(path) {
        Ok(mut file) => drop(file.read_to_end(&mut bytes)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut writes = Vec::new();
    let mut at = 0;
    while let Some((header, after)) = bytes
        .get(at..)
        .and_then(<[u8]>::split_first_chunk::<HEADER>)
    {
        let (len, sum) = header.split_at(4);
        let len = u32::from_le_bytes(len.try_into().unwrap_or_default()) as usize;
        let Some(frame) = after.get(..len) else {
            break;
        };
        if checksum(frame) != sum {
            break;
        }
        let mut reader = Reader(frame);
        let Some(write) = Write::decode(&mut reader) else {
            break;
        };
        writes.push(write);
        at = at.saturating_add(HEADER).saturating_add(len);
    }
    Ok(writes)
}

impl CommitLog {
    /// Adds `write` to the log, in one `write` of the file. Where in the log each inline blob's
    /// bytes are, in the order the write lists them.
    pub(super) fn append(&mut self, write: &Write<'_>) -> io::Result<Vec<u64>> {
        // The writes are encoded once, straight after room for the frame's header, which is
        // filled in once their length and checksum are known: a blob's bytes are copied once.
        let mut frame = Vec::with_capacity(HEADER.saturating_add(write.encoded_len()));
        frame.resize(HEADER, 0);
        let mut inline_at = Vec::new();
        write.encode(&mut frame, &mut inline_at);
        let (header, writes) = frame.split_at_mut(HEADER);
        let len = u32::try_from(writes.len())
            .map_err(|_| io::Error::other("a commit too large for the log"))?;
        let sum = checksum(writes);
        let (at_len, at_sum) = header.split_at_mut(4);
        at_len.copy_from_slice(&len.to_le_bytes());
        at_sum.copy_from_slice(&sum);
        if let Err(error) = (&*self.file).write_all(&frame) {
            // Whatever part of the frame got out is cut off again: a frame after it would read as
            // the end of the log.
            let _ = self.file.set_len(self.len);
            return Err(error);
        }
        let base = self.len.saturating_add(HEADER as u64);
        self.len = self.len.saturating_add(frame.len() as u64);
        self.held = self.held.saturating_add(frame.len() as u64);
        self.frames = self.frames.saturating_add(1);
        Ok(inline_at
            .into_iter()
            .map(|at| base.saturating_add(at.saturating_sub(HEADER) as u64))
            .collect())
    }

    /// The directory the log's files are in.
    pub(super) fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file the log appends to now.
    pub(super) fn file(&self) -> Arc<File> {
        Arc::clone(&self.file)
    }

    /// Bytes the file appended to holds.
    #[cfg(test)]
    pub(super) const fn len(&self) -> u64 {
        self.len
    }

    /// Whether anything was committed since a checkpoint last set the log aside.
    pub(super) const fn holds_any(&self) -> bool {
        self.held > 0 || self.sealed > 0
    }

    /// Whether the log holds `times` as many bytes, frames or segments as a checkpoint takes.
    pub(super) const fn due(&self, times: u64) -> bool {
        self.held >= super::CHECKPOINT_AT.saturating_mul(times)
            || self.frames >= super::CHECKPOINT_FRAMES.saturating_mul(times)
            || self.sealed >= super::CHECKPOINT_SEGMENTS.saturating_mul(times)
    }

    /// Empties the log: the database holds all of it on disk now.
    pub(super) fn clear(&mut self) -> io::Result<()> {
        if self.len > 0 {
            self.file.set_len(0)?;
        }
        self.checkpointing_below = Some(self.next_segment);
        self.checkpointed()?;
        self.len = 0;
        self.synced = 0;
        self.held = 0;
        self.frames = 0;
        self.sealed = 0;
        self.unsynced_segments.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writes() -> Vec<Write<'static>> {
        vec![
            Write::Inline(vec![
                ([1; 32], Cow::Owned(b"a chunk".to_vec())),
                ([2; 32], Cow::Owned(vec![7; 70_000])),
            ]),
            Write::RemoveInline([3; 32]),
            Write::Outboard([4; 32], Cow::Owned(vec![1, 2, 3])),
            Write::Reference(Cow::Owned("media/one".into()), [5; 32]),
            Write::Chunks(
                [6; 32],
                Cow::Owned(vec![([7; 32], 0, 10), ([8; 32], 10, 20)]),
            ),
            Write::Origin([9; 32], Cow::Owned("https://example.org/a".into())),
            Write::Entries(vec![([10; 32], Cow::Owned(vec![0, 1]))]),
            Write::Unpersist([11; 32]),
            Write::Packed([12; 32], Some((3, 4096))),
            Write::Packed([13; 32], None),
        ]
    }

    #[test]
    fn every_write_reads_back_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = CommitLog::open(dir.path()).unwrap();
        for write in writes() {
            log.append(&write).unwrap();
        }
        assert_eq!(
            CommitLog::open(dir.path()).unwrap().read().unwrap(),
            writes()
        );
    }

    #[test]
    fn a_frame_cut_off_ends_the_log_and_loses_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = CommitLog::open(dir.path()).unwrap();
        let mut last = 0;
        for write in writes() {
            last = usize::try_from(log.len()).unwrap();
            log.append(&write).unwrap();
        }
        let whole = std::fs::read(dir.path().join("area.log")).unwrap();
        let cut = last + HEADER + 1;
        std::fs::write(dir.path().join("area.log"), &whole[..cut]).unwrap();
        let read = CommitLog::open(dir.path()).unwrap().read().unwrap();
        assert_eq!(read, writes()[..writes().len() - 1]);
        // A frame whose bytes are not the ones written (a page never written) ends it too.
        let mut damaged = whole;
        damaged[last + HEADER] ^= 0xff;
        std::fs::write(dir.path().join("area.log"), &damaged).unwrap();
        let read = CommitLog::open(dir.path()).unwrap().read().unwrap();
        assert_eq!(read.len(), writes().len() - 1);
    }

    #[test]
    fn a_cleared_log_holds_nothing_and_takes_new_writes() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = CommitLog::open(dir.path()).unwrap();
        log.append(&writes()[0]).unwrap();
        log.clear().unwrap();
        assert_eq!(log.len(), 0);
        log.append(&writes()[1]).unwrap();
        assert_eq!(log.read().unwrap(), vec![writes()[1].clone()]);
    }
}
