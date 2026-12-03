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
//! Ordering syncs cannot keep a commit made after the barrier's seal from reaching the disk
//! before the bytes it names: the kernel writes a page of the log back whenever it likes, and a
//! power loss may then leave a pack or entry file at its length with a hole of zeros inside. So a
//! frame naming bytes not on the disk yet says so, and a barrier that synced the bytes the
//! frames of a segment name renames it `area.log.<n>.synced`. Opening the area checks the bytes
//! the other such frames name (those of `area.log` and of segments no barrier finished) against
//! their chunks' hashes ([`Logged::unsure`]): what it reads costs the commits since the last
//! barrier, not the area's size.
//!
//! A frame is the length of its writes, a checksum of them and the writes: a frame cut off by a
//! kill in the middle of its `write`, or not whole on disk, ends the log there. An append that
//! fails is cut off again before the next one, so it never hides the frames after it. The
//! length's top bit says the frame named bytes not on the disk when it was appended.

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
/// Set in a frame's length when its writes name bytes not on the disk yet.
const NAMES_UNSYNCED: u32 = 1 << 31;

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
    /// bytes are, and in `outboard_at` where each outboard's are, in the order the write lists
    /// them.
    fn encode(&self, out: &mut Vec<u8>, inline_at: &mut Vec<usize>, outboard_at: &mut Vec<usize>) {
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
                outboard_at.push(out.len().saturating_add(8));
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
                    write.encode(out, inline_at, outboard_at);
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

/// What segment `n` is renamed to once a barrier synced every byte its frames name.
const SYNCED: &str = ".synced";

/// A sealed segment on disk.
struct Segment {
    n: u64,
    path: PathBuf,
    /// Whether a barrier synced the bytes its frames name.
    synced: bool,
}

/// The log's sealed segments under `dir`, oldest first.
fn segments(dir: &Path) -> io::Result<Vec<Segment>> {
    let mut segments = Vec::new();
    for file in std::fs::read_dir(dir)? {
        let file = file?;
        let name = file.file_name();
        let Some(rest) = name
            .to_str()
            .and_then(|name| name.strip_prefix(LOG)?.strip_prefix('.'))
        else {
            continue;
        };
        let (number, synced) = rest
            .strip_suffix(SYNCED)
            .map_or((rest, false), |number| (number, true));
        if let Ok(n) = u64::from_str_radix(number, 16) {
            segments.push(Segment {
                n,
                path: file.path(),
                synced,
            });
        }
    }
    segments.sort_unstable_by_key(|segment| segment.n);
    Ok(segments)
}

/// Where in the log a commit's bytes landed, in the order the write lists them: each inline
/// blob's bytes and each outboard's.
pub(super) struct BytesInLog {
    pub(super) inline: Vec<u64>,
    pub(super) outboards: Vec<u64>,
}

/// A write the log holds.
#[derive(Debug)]
pub(super) struct Logged {
    pub(super) write: Write<'static>,
    /// Whether it names bytes no barrier is known to have synced: it was appended naming bytes
    /// not on the disk, and no barrier marked its segment synced since.
    pub(super) unsure: bool,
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
    /// Segments sealed that no barrier marked synced yet, oldest first.
    unmarked: Vec<u64>,
    /// Every segment numbered below this is gone: a checkpoint wrote it into the database.
    removed_below: u64,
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
            .map_or(0, |segment| segment.n.saturating_add(1));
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
            unmarked: Vec::new(),
            removed_below: 0,
        })
    }

    /// The writes the log holds, its segments' first, in the order they were committed, each
    /// file's up to its first frame that is not whole.
    pub(super) fn read(&self) -> io::Result<Vec<Logged>> {
        let mut writes = Vec::new();
        for segment in segments(&self.dir)? {
            writes.extend(read_frames(&segment.path, !segment.synced)?);
        }
        writes.extend(read_frames(&self.dir.join(LOG), true)?);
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
        self.unmarked.push(self.next_segment);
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

    /// The sealed segments no barrier marked synced, for one to mark once it synced the bytes
    /// their frames name ([`Self::mark_synced`]): every frame of them was appended before this,
    /// so the bytes it names were taken by this barrier or an earlier one.
    pub(super) fn take_unmarked(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.unmarked)
    }

    /// Segments [`Self::take_unmarked`] took that a barrier did not mark.
    pub(super) fn unmarked_again(&mut self, segments: Vec<u64>) {
        let later = std::mem::replace(&mut self.unmarked, segments);
        self.unmarked.extend(later);
    }

    /// Mark `segments` synced: the bytes their frames name are on the disk, so opening the
    /// area does not check them. A rename is a name only: it is on the disk once the directory
    /// is synced, and until then opening checks the segment. Answers whether it renamed any.
    pub(super) fn mark_synced(&self, segments: &[u64]) -> io::Result<bool> {
        let mut renamed = false;
        // A segment a checkpoint removed stays gone: this runs under the log's lock, which a
        // checkpoint removes segments under, so none comes back under the other name.
        for &n in segments.iter().filter(|&&n| n >= self.removed_below) {
            let name = segment_name(n);
            let marked = format!("{name}{SYNCED}");
            match std::fs::rename(self.dir.join(&name), self.dir.join(marked)) {
                Ok(()) => renamed = true,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(renamed)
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
        self.unmarked.retain(|n| *n >= below);
        for segment in segments(&self.dir)? {
            if segment.n >= below {
                break;
            }
            match std::fs::remove_file(segment.path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        self.removed_below = self.removed_below.max(below);
        self.checkpointing_below = None;
        Ok(())
    }
}

/// The writes the log at `path` holds, up to its first frame that is not whole; none when there
/// is no such log. One that named bytes not on the disk when it was appended is unsure while
/// no barrier marked the file synced (`unsynced`).
fn read_frames(path: &Path, unsynced: bool) -> io::Result<Vec<Logged>> {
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
        let len = u32::from_le_bytes(len.try_into().unwrap_or_default());
        let names_unsynced = len & NAMES_UNSYNCED != 0;
        let len = (len & !NAMES_UNSYNCED) as usize;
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
        writes.push(Logged {
            write,
            unsure: names_unsynced && unsynced,
        });
        at = at.saturating_add(HEADER).saturating_add(len);
    }
    Ok(writes)
}

impl CommitLog {
    /// Adds `write` to the log, in one `write` of the file, noting whether it `names_unsynced`
    /// bytes. Where in the log each inline blob's bytes and each outboard's are, in the order the
    /// write lists them.
    pub(super) fn append(
        &mut self,
        write: &Write<'_>,
        names_unsynced: bool,
    ) -> io::Result<BytesInLog> {
        // The writes are encoded once, straight after room for the frame's header, which is
        // filled in once their length and checksum are known: a blob's bytes are copied once.
        let mut frame = Vec::with_capacity(HEADER.saturating_add(write.encoded_len()));
        frame.resize(HEADER, 0);
        let mut inline_at = Vec::new();
        let mut outboard_at = Vec::new();
        write.encode(&mut frame, &mut inline_at, &mut outboard_at);
        let (header, writes) = frame.split_at_mut(HEADER);
        let len = u32::try_from(writes.len())
            .ok()
            .filter(|len| len & NAMES_UNSYNCED == 0)
            .ok_or_else(|| io::Error::other("a commit too large for the log"))?;
        let sum = checksum(writes);
        let (at_len, at_sum) = header.split_at_mut(4);
        let flagged = if names_unsynced {
            len | NAMES_UNSYNCED
        } else {
            len
        };
        at_len.copy_from_slice(&flagged.to_le_bytes());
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
        let logged = |at: usize| base.saturating_add(at.saturating_sub(HEADER) as u64);
        Ok(BytesInLog {
            inline: inline_at.into_iter().map(logged).collect(),
            outboards: outboard_at.into_iter().map(logged).collect(),
        })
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
        self.unmarked.clear();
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

    fn read(log: &CommitLog) -> Vec<Write<'static>> {
        log.read()
            .unwrap()
            .into_iter()
            .map(|logged| logged.write)
            .collect()
    }

    #[test]
    fn every_write_reads_back_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = CommitLog::open(dir.path()).unwrap();
        for write in writes() {
            log.append(&write, false).unwrap();
        }
        assert_eq!(read(&CommitLog::open(dir.path()).unwrap()), writes());
    }

    /// A frame naming bytes not on the disk is unsure until a barrier marks its segment synced.
    #[test]
    fn a_frame_naming_unsynced_bytes_is_unsure_until_its_segment_is_marked() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = CommitLog::open(dir.path()).unwrap();
        let unsure = |log: &CommitLog| -> Vec<bool> {
            log.read().unwrap().iter().map(|l| l.unsure).collect()
        };
        log.append(&writes()[0], true).unwrap();
        log.append(&writes()[1], false).unwrap();
        assert_eq!(unsure(&log), [true, false]);
        log.seal().unwrap();
        log.append(&writes()[2], true).unwrap();
        assert_eq!(unsure(&log), [true, false, true]);
        let marks = log.take_unmarked();
        assert!(log.mark_synced(&marks).unwrap());
        assert_eq!(
            unsure(&CommitLog::open(dir.path()).unwrap()),
            [false, false, true],
            "the segment marked synced is sure; what was appended after its seal is not"
        );
        assert_eq!(
            read(&CommitLog::open(dir.path()).unwrap()),
            writes()[..3],
            "a marked segment is still read, in order"
        );
    }

    #[test]
    fn a_frame_cut_off_ends_the_log_and_loses_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = CommitLog::open(dir.path()).unwrap();
        let mut last = 0;
        for write in writes() {
            last = usize::try_from(log.len()).unwrap();
            log.append(&write, false).unwrap();
        }
        let whole = std::fs::read(dir.path().join("area.log")).unwrap();
        let cut = last + HEADER + 1;
        std::fs::write(dir.path().join("area.log"), &whole[..cut]).unwrap();
        let back = read(&CommitLog::open(dir.path()).unwrap());
        assert_eq!(back, writes()[..writes().len() - 1]);
        // A frame whose bytes are not the ones written (a page never written) ends it too.
        let mut damaged = whole;
        damaged[last + HEADER] ^= 0xff;
        std::fs::write(dir.path().join("area.log"), &damaged).unwrap();
        let back = read(&CommitLog::open(dir.path()).unwrap());
        assert_eq!(back.len(), writes().len() - 1);
    }

    #[test]
    fn a_commit_says_where_the_log_holds_its_bytes() {
        use std::io::{Read as _, Seek as _, SeekFrom};
        let dir = tempfile::tempdir().unwrap();
        let mut log = CommitLog::open(dir.path()).unwrap();
        let blob = vec![7_u8; 70_000];
        let outboard = vec![9_u8; 60_000];
        let write = Write::Batch(vec![
            Write::Inline(vec![([1; 32], Cow::Borrowed(blob.as_slice()))]),
            Write::Outboard([2; 32], Cow::Borrowed(outboard.as_slice())),
        ]);
        let at = log.append(&write, false).unwrap();
        let mut file = File::open(dir.path().join("area.log")).unwrap();
        let mut read_at = |at: u64, len: usize| {
            let mut bytes = vec![0; len];
            file.seek(SeekFrom::Start(at)).unwrap();
            file.read_exact(&mut bytes).unwrap();
            bytes
        };
        assert_eq!((at.inline.len(), at.outboards.len()), (1, 1));
        assert_eq!(read_at(at.inline[0], blob.len()), blob);
        assert_eq!(
            read_at(at.outboards[0], outboard.len()),
            outboard,
            "the outboard the overlay is told about is in the log"
        );
    }

    #[test]
    fn a_cleared_log_holds_nothing_and_takes_new_writes() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = CommitLog::open(dir.path()).unwrap();
        log.append(&writes()[0], false).unwrap();
        log.clear().unwrap();
        assert_eq!(log.len(), 0);
        log.append(&writes()[1], false).unwrap();
        assert_eq!(read(&log), vec![writes()[1].clone()]);
    }
}
