//! The content store's one physical store.
//!
//! Content larger than a few chunks lives in one file per entry, at the entry's own byte offsets,
//! sparse until its ranges arrive. An entry is keyed by 32 bytes (a content id, a whole blob's hash,
//! or a caller's key such as a cloud account's revision); its residency is a [`RangeSet`] of the bytes
//! present, persisted, so partial content survives restarts and a transfer resumes where it stopped; a
//! chunk index maps every chunk hash to where it lives, so a chunk is served and deduplicated without a
//! second copy; a retention class decides eviction, in which [`Retention::Cached`] and
//! [`Retention::Fetchable`] entries go by budget, least recently used first, and
//! [`Retention::LocalOnly`] and [`Retention::Pinned`] entries never do.
//!
//! Small blobs (manifests, the chunks of small files fetched as blobs, thumbnails) are inline: their
//! bytes are rows of the index database, which the budget never evicts. A version a mount closes is
//! an entry of its own however small, but one no larger than [`PACKED_MAX`] is not a file of its
//! own: its bytes are appended to a pack, one file many versions share, so a copy of a hundred
//! thousand small files writes and syncs a few packs instead of creating, renaming and syncing a
//! file for each. A whole blob too large to inline is a [`Kind::Blob`] entry with its BAO outboard
//! persisted beside it, so peers are served ranges from the outboard rather than by hashing the
//! file again.
//!
//! A pack is appended to until it holds [`PACK_TARGET`] bytes, and never written over. Each
//! version in it is live until it is removed (by eviction, retention or a newer version); the
//! pack goes once none is, and one at least half dead is compacted: its live versions are
//! copied into the current pack, synced, recorded there, and the pack goes once a barrier made
//! that record durable. An entry's chunk index is relative to the entry, so a version's chunks
//! are found the same wherever its bytes are.
//!
//! A pack append keeps the area's promises ([`commit_log`]): the bytes are in the kernel's hands
//! before the commit that names them, so a close survives a kill once it answered, and a
//! window's barrier syncs the packs it appended to before the log, so a power loss takes at most
//! the window.
//!
//! Callers write only verified bytes, and a chunk served to a peer is checked against its hash
//! first; a version read here is not hashed again. What keeps a record's bytes the ones it names
//! across a power loss is the log ([`commit_log`]): a barrier syncs them before the records, and
//! opening checks the bytes of the records no barrier finished against their chunks' hashes,
//! dropping a version whose bytes the disk lost as it drops one whose pack is too short.

mod commit_log;
mod overlay;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tilo_files::native::FileAt as _;

use bytes::Bytes;
use fs_content::RangeSet;
use redb::{Database, MultimapTableDefinition, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use tilo_lock::{MutexRecover as _, RwLockRecover as _};

use self::commit_log::{CommitLog, Logged, Write};
use self::overlay::{Held, Layers, Overlay};
use crate::generations::Generations;

const ENTRIES: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("area_entries");
/// Small blobs, keyed by their own hash, their bytes the value: manifests, the chunks of small
/// files, thumbnails. They are inside the index database rather than files of their own.
const INLINE: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("area_inline");
/// Whole blobs' BAO outboards, post order without a length suffix, keyed by the blob's hash, so a
/// peer's range request is answered from the outboard instead of hashing the file again.
const OUTBOARDS: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("area_outboards");
/// A caller's own names for blobs (document media's per-workspace references, a legacy import's
/// journal), read only by exact name and never scanned or evicted.
const REFERENCE_TAGS: TableDefinition<&str, [u8; 32]> = TableDefinition::new("area_reference_tags");
/// Chunk hash to `key ‖ offset (u64 LE) ‖ len (u32 LE)`.
const CHUNKS: MultimapTableDefinition<[u8; 32], [u8; 44]> =
    MultimapTableDefinition::new("area_chunks");
const MEMBERS: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("area_members");
/// Entry key to where a [`Retention::Fetchable`] entry's bytes are fetched from.
const ORIGINS: TableDefinition<[u8; 32], &str> = TableDefinition::new("area_origins");
/// Entry key to the pack its bytes are in and where they start, `(pack, base)`, for an entry
/// whose bytes are packed with others rather than in a file of its own.
const PACKED: TableDefinition<[u8; 32], (u64, u64)> = TableDefinition::new("area_packed");

/// The largest version packed with others: every one that is not file-backed content
/// ([`crate::content::FILE_BACKED_MIN`]), whose chunks are read and cloned by range.
pub const PACKED_MAX: u64 = crate::content::FILE_BACKED_MIN;
/// How large a pack grows before versions go into a new one: what compacting one copies at most.
const PACK_TARGET: u64 = 32 * 1024 * 1024;

const OPEN_FILES: usize = 256;
const COPY_BUFFER: usize = 1024 * 1024;
/// Pages of the index database kept in memory, read and written. Small blobs live inside those pages,
/// so redb's own default (1 GiB) would let the process that keeps a synced folder grow toward a
/// gigabyte of cached pages; the hot blob cache in front of it and the OS page cache serve repeats.
pub const META_CACHE_BYTES: usize = 32 * 1024 * 1024;
/// Newly resident bytes of one entry that may be recorded in memory only: a crash loses at most this
/// much of a transfer's progress.
const SYNC_BATCH: u64 = 256 * 1024 * 1024;
/// How large the log may grow before a barrier writes what it holds into the database
/// ([`FileArea::checkpoint`]): what opening after a kill applies again, and a bound on what the
/// area holds in memory beside the database (outboards and entries are kept there as bytes, so
/// a process with a few areas would grow by several times this between checkpoints).
const CHECKPOINT_AT: u64 = 4 * 1024 * 1024;
/// How many commits the log may hold before a barrier writes them into the database: what the
/// overlay holds in memory, a few hundred bytes a commit, however small the commits are.
const CHECKPOINT_FRAMES: u64 = 4096;
/// How many segments the log may hold before a barrier writes them into the database: a barrier
/// that syncs bytes the log names seals one ([`commit_log`]), each a file kept open until then.
const CHECKPOINT_SEGMENTS: u64 = 64;

pub type AreaKey = [u8; 32];

/// What an entry holds: a file version's content, keyed by its content id, or a whole blob imported
/// or fetched by its own hash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Content,
    Blob,
}

/// What an installed entry holds beyond its bytes: its kind, the BLAKE3 of its complete bytes (for
/// sharing extents between entries with the same content), and the chunk index of a content entry.
struct Shape<'a> {
    kind: Kind,
    digest: Option<[u8; 32]>,
    chunks: &'a [([u8; 32], u64, u32)],
    /// A version's encoded manifest, stored inline in the same commit as the entry's state.
    manifest: Option<&'a [u8]>,
}

/// The most recently used cached entries, which the budget keeps even when an always-on device holds
/// them: the file being read and the ones predicted next.
pub const WORKING_SET_ENTRIES: usize = 8;

/// Names the entries an always-on device is known to hold, asked once per eviction pass.
pub type HeldElsewhere = Arc<dyn Fn() -> HashSet<AreaKey> + Send + Sync>;

/// Told of a key that started being held here or stopped, with whether it is held now: what
/// counts the bytes this computer holds of a tree as content arrives and goes.
pub type PresenceTold = Arc<dyn Fn(&AreaKey, bool) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Retention {
    /// A copy of content held elsewhere: evicted first, least recently used first, when the budget is
    /// exceeded.
    Cached,
    /// Content this device may be the only holder of. Never evicted by the budget.
    LocalOnly,
    Pinned,
    /// A copy of public content this device can fetch again from where it came from
    /// ([`FileArea::origin`]). Evicted with the cached entries, but only its bytes go: the entry, its
    /// size and its origin stay, so reading it again fetches them.
    Fetchable,
}

impl Retention {
    pub const fn evictable(self) -> bool {
        matches!(self, Self::Cached | Self::Fetchable)
    }

    /// This retention once the entry is kept offline: only what the budget could take changes.
    /// [`Self::LocalOnly`] stays, so a later unpin never makes content only this device holds
    /// evictable.
    #[must_use]
    pub const fn kept_offline(self) -> Self {
        if self.evictable() { Self::Pinned } else { self }
    }

    /// This retention once no pin keeps the entry offline: a pinned copy is a cached one again.
    #[must_use]
    pub const fn released(self) -> Self {
        match self {
            Self::Pinned => Self::Cached,
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkLocation {
    pub key: AreaKey,
    pub offset: u64,
    pub len: u32,
}

impl ChunkLocation {
    fn encode(&self) -> [u8; 44] {
        let mut out = [0_u8; 44];
        let (key, rest) = out.split_at_mut(32);
        key.copy_from_slice(&self.key);
        let (offset, len) = rest.split_at_mut(8);
        offset.copy_from_slice(&self.offset.to_le_bytes());
        len.copy_from_slice(&self.len.to_le_bytes());
        out
    }

    fn decode(raw: &[u8; 44]) -> Self {
        let (key, rest) = raw.split_at(32);
        let (offset, len) = rest.split_at(8);
        Self {
            key: key.try_into().unwrap_or([0; 32]),
            offset: u64::from_le_bytes(offset.try_into().unwrap_or([0; 8])),
            len: u32::from_le_bytes(len.try_into().unwrap_or([0; 4])),
        }
    }

    pub const fn range(&self) -> Range<u64> {
        self.offset..self.offset.saturating_add(self.len as u64)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryInfo {
    pub size: u64,
    pub resident: u64,
    pub retention: Retention,
    /// What the entry is: a whole blob, or a file version whose inline is its manifest.
    pub kind: Kind,
}

impl EntryInfo {
    pub const fn complete(&self) -> bool {
        self.resident >= self.size
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Residency {
    Complete(PathBuf),
    Missing(Vec<Range<u64>>),
}

#[derive(Serialize, Deserialize)]
struct Stored {
    size: u64,
    resident: Vec<(u64, u64)>,
    retention: Retention,
    last_use: u64,
    /// BLAKE3 of the complete bytes of a keyed entry, for sharing extents between entries with the
    /// same bytes.
    digest: Option<[u8; 32]>,
    kind: Kind,
}

struct Entry {
    size: u64,
    resident: RangeSet,
    retention: Retention,
    last_use: u64,
    digest: Option<[u8; 32]>,
    kind: Kind,
    /// Bytes recorded resident in memory since the last durable record.
    unsynced: u64,
    durable: RangeSet,
    /// Changes whenever the entry's file is created anew, so a write into an earlier file is never
    /// recorded against the new one.
    generation: u64,
    /// Where its bytes are when they are packed with others' rather than in a file of its own.
    packed: Option<Packed>,
}

/// Where a packed entry's bytes start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Packed {
    pack: u64,
    base: u64,
}

/// A pack's file and how much of it is live.
struct Pack {
    file: Arc<File>,
    /// Bytes handed out in it, written or being written.
    len: u64,
    /// Bytes of the entries it holds.
    live: u64,
    /// Appends handed room in it whose entry is not recorded yet.
    pending: u32,
}

impl Entry {
    fn stored(&self) -> Stored {
        self.stored_with(&self.resident)
    }

    fn stored_with(&self, resident: &RangeSet) -> Stored {
        Stored {
            size: self.size,
            resident: resident.iter().map(|r| (r.start, r.end)).collect(),
            retention: self.retention,
            last_use: self.last_use,
            digest: self.digest,
            kind: self.kind,
        }
    }

    fn info(&self) -> EntryInfo {
        EntryInfo {
            size: self.size,
            resident: self.resident.total(),
            retention: self.retention,
            kind: self.kind,
        }
    }
}

/// Bytes commits named before they were on the disk, which a barrier syncs before the log: the
/// packs appended to, whether a pack was created, and the entry files written.
#[derive(Default)]
struct Unsynced {
    packs: Vec<u64>,
    packs_dir: bool,
    written: Vec<AreaKey>,
}

impl Unsynced {
    const fn is_empty(&self) -> bool {
        self.packs.is_empty() && !self.packs_dir && self.written.is_empty()
    }
}

#[derive(Default)]
struct State {
    entries: HashMap<AreaKey, Entry>,
    handles: HashMap<AreaKey, Arc<File>>,
    clock: u64,
    generations: u64,
    digests: HashMap<[u8; 32], AreaKey>,
    packs: HashMap<u64, Pack>,
    /// The pack versions are appended to now.
    current_pack: Option<u64>,
    next_pack: u64,
    /// Packs appended to since the last barrier, which syncs them before the log.
    unsynced_packs: Vec<u64>,
    /// Whether a pack was created since the last barrier, whose name the barrier syncs.
    packs_dir_unsynced: bool,
    /// Packs no entry is in any more: each goes once a barrier made that durable.
    dead_packs: Vec<u64>,
}

impl State {
    fn next_generation(&mut self) -> u64 {
        self.generations = self.generations.saturating_add(1);
        self.generations
    }

    fn tick(&mut self) -> u64 {
        self.clock = self.clock.saturating_add(1);
        self.clock
    }

    /// Note that `size` bytes of `at`'s pack are no longer live.
    fn release(&mut self, at: Packed, size: u64) {
        if let Some(pack) = self.packs.get_mut(&at.pack) {
            pack.live = pack.live.saturating_sub(size);
        }
        self.maybe_dead(at.pack);
    }

    /// Queue `pack` to go when nothing is in it, nothing is being appended to it and it is not
    /// the one appended to.
    fn maybe_dead(&mut self, id: u64) {
        let dead = self.current_pack != Some(id)
            && self
                .packs
                .get(&id)
                .is_some_and(|pack| pack.live == 0 && pack.pending == 0);
        if dead && !self.dead_packs.contains(&id) {
            self.dead_packs.push(id);
        }
    }

    /// Note that `pack` holds bytes the next barrier syncs.
    fn note_unsynced(&mut self, id: u64) {
        if !self.unsynced_packs.contains(&id) {
            self.unsynced_packs.push(id);
        }
    }

    /// Keep `file` open for `key`, letting another entry's go once [`OPEN_FILES`] are open: a
    /// copy of a hundred thousand small files writes an entry for each, and holding every one
    /// open would keep a descriptor and its inode per file for as long as the area lives.
    fn hold_open(&mut self, key: AreaKey, file: Arc<File>) {
        if self.handles.len() >= OPEN_FILES
            && !self.handles.contains_key(&key)
            && let Some(victim) = self.handles.keys().next().copied()
        {
            self.handles.remove(&victim);
        }
        self.handles.insert(key, file);
    }
}

pub struct FileArea {
    data: PathBuf,
    /// Where the packs are, each named by its number in hex.
    packs: PathBuf,
    db: std::sync::RwLock<Option<Arc<Database>>>,
    state: Mutex<State>,
    /// Serialises persistence so an older snapshot of an entry never overwrites a newer one.
    commit: Mutex<()>,
    /// Serialises creating and replacing entries: two creators of one entry must not both create its
    /// file, or the later would truncate bytes the earlier already wrote and recorded.
    create: Mutex<()>,
    staging: AtomicU64,
    budget: AtomicU64,
    read_bytes: AtomicU64,
    /// Which cached entries the budget gives up first; `None` is plain least-recently-used.
    held_elsewhere: std::sync::RwLock<Option<HeldElsewhere>>,
    /// Told of each key that starts or stops being held here, once one is set.
    presence: std::sync::RwLock<Option<PresenceTold>>,
    /// Whether a read of the index asked what is held failed: a count over the answer says it
    /// could not be taken rather than read as nothing held.
    read_failed: std::sync::atomic::AtomicBool,
    /// Whether data is synced and the index is on disk. An ephemeral area is gone with its process, so
    /// syncing it would only cost a disk flush per write.
    durable: bool,
    /// Whether each write's commit waits for the disk; a deferred-durability group clears this and
    /// syncs once at its end.
    sync_writes: AtomicBool,
    /// The write-ahead log every commit since the last checkpoint is in ([`commit_log`]); `None`
    /// for an ephemeral area, whose commits go straight into its database. Its lock is held
    /// across each commit, so the log's order is the overlay's.
    log: Mutex<Option<CommitLog>>,
    /// What the log holds, answered in memory until a checkpoint writes it into the database.
    overlay: std::sync::RwLock<Layers>,
    /// Held across a checkpoint, so one runs at a time.
    checkpoints: Mutex<()>,
    /// Held while the bytes the log names are synced before it ([`Self::make_durable`]), so
    /// nothing makes a record durable while another still syncs its bytes.
    durability: Mutex<()>,
    /// Held shared by an fsync outside a barrier until its failure is told
    /// ([`Generations::fail`]), and alone by a barrier once its own syncs ended: a failure the
    /// one took from the file the other synced too is told before the barrier answers for it.
    outside: std::sync::RwLock<()>,
    /// The commits to the log, and how many of them a sync made durable.
    pub(crate) generations: Generations,
    /// Held across a compaction of the packs, so one runs at a time.
    compacting: Mutex<()>,
    /// How many checkpoints ended: a read of the database and then the overlay that one ended
    /// between reads again ([`Self::over_db`]).
    checkpointed: AtomicU64,
    /// Entries whose files were written since the last sync of a window, in the order they were
    /// written: the data half of that barrier. Only a store syncing on a window adds to it;
    /// [`Self::sync_written`] fsyncs them before the index that names them.
    written: Mutex<Vec<AreaKey>>,
    /// Bytes opening hashed to check the log's tail ([`check_tail`]).
    #[cfg(test)]
    tail_hashed: u64,
}

impl FileArea {
    /// Note that a read of the index asked what is held could not be made: the count says so
    /// rather than answer 0.
    fn note_read_failed(&self, error: &dyn std::fmt::Display) {
        if !self
            .read_failed
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            tracing::warn!(%error, "the content area's index does not read; the folder says it could not count");
        }
    }

    /// Whether a read of the index asked what is held failed.
    #[must_use]
    pub fn hold_read_failed(&self) -> bool {
        self.read_failed.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Forget a failed read: a count that starts asks again.
    pub fn clear_read_failure(&self) {
        self.read_failed
            .store(false, std::sync::atomic::Ordering::Release);
    }
}

fn db_error(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

fn range_set(ranges: &[(u64, u64)]) -> RangeSet {
    let mut set = RangeSet::new();
    for (start, end) in ranges {
        set.insert(*start..*end);
    }
    set
}

/// Flush `file`'s bytes to the disk: every sync of the area's data and logs is this.
fn sync_data(file: &File) -> io::Result<()> {
    #[cfg(test)]
    let len = file.metadata()?.len();
    file.sync_data()?;
    #[cfg(test)]
    power::flushed(file, len);
    Ok(())
}

/// Sync the packs and entry files `writes` name, which a process killed before its barrier
/// left unsynced, and the directories that hold them.
fn sync_named(data: &Path, packs: &Path, writes: &[Write<'_>]) -> io::Result<()> {
    fn named(write: &Write<'_>, packs: &mut HashSet<u64>, entries: &mut HashSet<AreaKey>) {
        match write {
            Write::Packed(_, Some((pack, _))) => drop(packs.insert(*pack)),
            Write::Entries(list) => entries.extend(list.iter().map(|(key, _)| *key)),
            Write::Batch(writes) => {
                for write in writes {
                    named(write, packs, entries);
                }
            }
            _ => {}
        }
    }
    let (mut named_packs, mut entries) = (HashSet::new(), HashSet::new());
    for write in writes {
        named(write, &mut named_packs, &mut entries);
    }
    let files = named_packs
        .iter()
        .map(|pack| packs.join(format!("{pack:016x}")))
        .chain(entries.iter().map(|key| data.join(hex::encode(key))));
    for path in files {
        match File::open(&path) {
            Ok(file) => sync_data(&file)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if !named_packs.is_empty() {
        tilo_files::native::atomic::sync_directory(packs)?;
    }
    if !entries.is_empty() {
        tilo_files::native::atomic::sync_directory(data)?;
    }
    Ok(())
}

/// Where the bytes of a version a log record names, made before they were on the disk, are:
/// its pack and where in it they start, or a file of its own; and its chunks.
struct Unsure {
    packed: Option<(u64, u64)>,
    chunks: Vec<([u8; 32], u64, u32)>,
}

/// The versions whose records `logged` holds while no barrier is known to have synced their
/// bytes ([`Logged::unsure`]), as the last of those records left them. A later record that
/// moves or removes the version's bytes (a compaction, which syncs before it records; an
/// eviction; a removal) or stores it again with its bytes synced settles it.
fn unsure_versions(logged: &[Logged]) -> HashMap<AreaKey, Unsure> {
    fn apply(write: &Write<'_>, unsure: bool, versions: &mut HashMap<AreaKey, Unsure>) {
        match write {
            Write::Chunks(key, chunks) if unsure => {
                let version = versions.entry(*key).or_insert(Unsure {
                    packed: None,
                    chunks: Vec::new(),
                });
                version.chunks = chunks.to_vec();
                version.packed = None;
            }
            Write::Packed(key, Some(at)) if unsure => {
                if let Some(version) = versions.get_mut(key) {
                    version.packed = Some(*at);
                }
            }
            Write::Chunks(key, _) | Write::Packed(key, _) | Write::Unpersist(key) => {
                versions.remove(key);
            }
            // An entry file whose bytes were dropped since holds none to check.
            Write::Entries(list) => {
                for (key, state) in list {
                    if postcard::from_bytes::<Stored>(state)
                        .is_ok_and(|stored| stored.resident.is_empty())
                    {
                        versions.remove(key);
                    }
                }
            }
            Write::Batch(writes) => {
                for write in writes {
                    apply(write, unsure, versions);
                }
            }
            _ => {}
        }
    }
    let mut versions = HashMap::new();
    for logged in logged {
        apply(&logged.write, logged.unsure, &mut versions);
    }
    versions
}

/// Check the bytes of the versions `unsure` names against their chunks' hashes: those of a
/// version whose record reached the disk before its bytes, which a power loss can leave a
/// hole of zeros in or cut short. Answers the versions whose bytes are not their chunks, and
/// how many bytes it hashed.
fn check_tail(data: &Path, packs: &Path, unsure: &HashMap<AreaKey, Unsure>) -> (Vec<AreaKey>, u64) {
    let mut opened: HashMap<u64, Option<File>> = HashMap::new();
    let mut lost = Vec::new();
    let mut hashed = 0_u64;
    for (key, version) in unsure {
        let own;
        let (file, base) = if let Some((pack, base)) = version.packed {
            let file = opened
                .entry(pack)
                .or_insert_with(|| File::open(packs.join(format!("{pack:016x}"))).ok());
            (file.as_ref(), base)
        } else {
            own = File::open(data.join(hex::encode(key))).ok();
            (own.as_ref(), 0)
        };
        let whole = file.is_some_and(|file| {
            let mut bytes = Vec::new();
            version.chunks.iter().all(|(hash, offset, len)| {
                bytes.resize(*len as usize, 0);
                hashed = hashed.saturating_add(u64::from(*len));
                file.read_exact_at(&mut bytes, base.saturating_add(*offset))
                    .is_ok_and(|()| blake3::hash(&bytes).as_bytes() == hash)
            })
        });
        if !whole {
            lost.push(*key);
        }
    }
    (lost, hashed)
}

/// A power cut, simulated: how long each file was when it was last flushed to the disk.
#[cfg(test)]
pub(crate) mod power {
    use std::collections::HashMap;
    use std::fs::File;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::Path;
    use std::sync::Mutex;

    static FLUSHED: Mutex<Option<HashMap<(u64, u64), u64>>> = Mutex::new(None);

    /// `file` was flushed with `len` bytes.
    pub(super) fn flushed(file: &File, len: u64) {
        let Ok(meta) = file.metadata() else { return };
        let at = (meta.dev(), meta.ino());
        let mut flushed = FLUSHED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let held = flushed
            .get_or_insert_with(HashMap::new)
            .entry(at)
            .or_default();
        *held = (*held).max(len);
        drop(flushed);
    }

    /// What a power cut leaves of the file at `path`: as many bytes as it had when last flushed.
    pub(crate) fn left_of(path: &Path) -> u64 {
        let meta = std::fs::metadata(path).unwrap();
        FLUSHED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .and_then(|flushed| flushed.get(&(meta.dev(), meta.ino())).copied())
            .unwrap_or(0)
            .min(meta.len())
    }
}

impl FileArea {
    /// Sync `file` outside a barrier: a failure fails the area ([`Generations::fail`]), as the
    /// pages it dropped may hold what a later barrier would answer for.
    fn sync(&self, file: &File) -> io::Result<()> {
        self.generations.check()?;
        if self.durable {
            let _outside = self.outside.read_recover();
            sync_data(file).inspect_err(|error| self.generations.fail(error))
        } else {
            Ok(())
        }
    }

    /// A sync failed with `error`. What it covered may be lost, and a sync after it that
    /// succeeds says nothing of that: after a failed `fsync`, Linux may drop the dirty pages it
    /// covered and count them clean, so the next `fsync` of the same file answers success. The
    /// area syncs nothing more and answers nothing as on the disk until it is opened again,
    /// which checks what its log names against the disk.
    fn fail(&self, error: &io::Error) {
        self.generations.fail(error);
    }

    /// Whether the area may still sync: not once a sync failed ([`Self::fail`]).
    fn check(&self) -> io::Result<()> {
        self.generations.check()
    }

    fn database(&self) -> io::Result<Arc<Database>> {
        self.db
            .read_recover()
            .clone()
            .ok_or_else(|| io::Error::other("the content area is closed"))
    }

    /// Releases the area's index database, so the same directory can be opened again in this process
    /// while handles to this area remain. Every later operation fails.
    pub fn close(&self) {
        self.db.write_recover().take();
    }

    /// Opens (or creates) the area under `dir`, holding at most `budget` resident bytes of cached
    /// entries.
    pub fn open(dir: &Path, budget: u64) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let db = crate::redb_open::open(&dir.join(INDEX_FILE), |builder| {
            builder.set_cache_size(META_CACHE_BYTES);
        })?;
        Self::open_with(dir, db, budget, Some(CommitLog::open(dir)?))
    }

    /// An area whose files live under `dir` but whose index is in memory and whose data is never
    /// synced: for a store that does not outlive its process.
    pub fn open_ephemeral(dir: &Path, budget: u64) -> io::Result<Self> {
        let db = Database::builder()
            .create_with_backend(redb::backends::InMemoryBackend::new())
            .map_err(db_error)?;
        Self::open_with(dir, db, budget, None)
    }

    fn open_with(
        dir: &Path,
        db: Database,
        budget: u64,
        log: Option<CommitLog>,
    ) -> io::Result<Self> {
        let durable = log.is_some();
        #[cfg(test)]
        let mut tail_hashed = 0;
        let data = data_dir(dir);
        std::fs::create_dir_all(&data)?;
        let packs = dir.join("packs");
        std::fs::create_dir_all(&packs)?;
        {
            let txn = db.begin_write().map_err(db_error)?;
            txn.open_table(ENTRIES).map_err(db_error)?;
            txn.open_table(INLINE).map_err(db_error)?;
            txn.open_table(OUTBOARDS).map_err(db_error)?;
            txn.open_table(REFERENCE_TAGS).map_err(db_error)?;
            txn.open_multimap_table(CHUNKS).map_err(db_error)?;
            txn.open_table(MEMBERS).map_err(db_error)?;
            txn.open_table(ORIGINS).map_err(db_error)?;
            txn.open_table(PACKED).map_err(db_error)?;
            // What the log kept since the last checkpoint goes in, as it was committed, before
            // anything reads the index.
            if let Some(log) = &log {
                let logged = log.read()?;
                // A power loss may have kept a record of a version and not its bytes, which the
                // record named before they were on the disk: such a version goes, in the same
                // transaction, as one whose pack is too short does when the index is read.
                let (lost, hashed) = check_tail(&data, &packs, &unsure_versions(&logged));
                #[cfg(test)]
                {
                    tail_hashed = hashed;
                }
                tracing::debug!(hashed, lost = lost.len(), "checked the area log's tail");
                if !lost.is_empty() {
                    tracing::warn!(
                        versions = lost.len(),
                        "a power loss kept versions' records and not their bytes: they are \
                         dropped, and read as not stored here"
                    );
                }
                let writes: Vec<Write<'static>> = logged
                    .into_iter()
                    .map(|logged| logged.write)
                    .chain(lost.into_iter().map(Write::Unpersist))
                    .collect();
                // A process killed before its barrier left the bytes the log names unsynced: they
                // are on the disk before the database names them.
                sync_named(&data, &packs, &writes)?;
                let mut kept = Overlay::default();
                for write in writes {
                    kept.record(&write, &mut std::iter::empty(), &mut std::iter::empty());
                }
                kept.checkpoint(&txn)?;
            }
            txn.commit().map_err(db_error)?;
        }
        let mut log = log;
        if let Some(log) = &mut log {
            log.clear()?;
        }
        let logged_to = log.as_ref().map(CommitLog::file);
        let area = Self {
            data,
            packs,
            db: std::sync::RwLock::new(Some(Arc::new(db))),
            state: Mutex::new(State::default()),
            commit: Mutex::new(()),
            create: Mutex::new(()),
            staging: AtomicU64::new(0),
            budget: AtomicU64::new(budget),
            read_bytes: AtomicU64::new(0),
            held_elsewhere: std::sync::RwLock::new(None),
            presence: std::sync::RwLock::new(None),
            read_failed: std::sync::atomic::AtomicBool::new(false),
            durable,
            sync_writes: AtomicBool::new(true),
            log: Mutex::new(log),
            overlay: std::sync::RwLock::new(Layers {
                current: Overlay::logged_to(logged_to),
                checkpointing: None,
            }),
            checkpoints: Mutex::new(()),
            durability: Mutex::new(()),
            outside: std::sync::RwLock::new(()),
            generations: Generations::default(),
            compacting: Mutex::new(()),
            checkpointed: AtomicU64::new(0),
            written: Mutex::new(Vec::new()),
            #[cfg(test)]
            tail_hashed,
        };
        area.load()?;
        Ok(area)
    }

    /// Reads the persisted entries, dropping those whose bytes are gone (a file of its own, or
    /// its part of a pack, not as long as the entry), files that belong to no entry (left by a
    /// crash before the entry was recorded) and packs no entry is in.
    fn load(&self) -> io::Result<()> {
        let mut entries = HashMap::new();
        let mut clock = 0_u64;
        {
            let txn = self.database()?.begin_read().map_err(db_error)?;
            let packed = txn.open_table(PACKED).map_err(db_error)?;
            let table = txn.open_table(ENTRIES).map_err(db_error)?;
            for row in table.iter().map_err(db_error)? {
                let (key, value) = row.map_err(db_error)?;
                let Ok(stored) = postcard::from_bytes::<Stored>(value.value()) else {
                    continue;
                };
                clock = clock.max(stored.last_use);
                let key = key.value();
                let packed = packed.get(key).map_err(db_error)?.map(|at| {
                    let (pack, base) = at.value();
                    Packed { pack, base }
                });
                entries.insert(
                    key,
                    Entry {
                        size: stored.size,
                        resident: range_set(&stored.resident),
                        retention: stored.retention,
                        last_use: stored.last_use,
                        digest: stored.digest,
                        kind: stored.kind,
                        unsynced: 0,
                        durable: range_set(&stored.resident),
                        generation: 0,
                        packed,
                    },
                );
            }
        }
        let (mut packs, mut next_pack) = self.open_packs()?;
        let mut gone = Vec::new();
        entries.retain(|key, entry| {
            let present = match entry.packed {
                Some(at) => {
                    // A pack named by an entry is never numbered again, even once it is gone.
                    next_pack = next_pack.max(at.pack.saturating_add(1));
                    packs.get_mut(&at.pack).is_some_and(|pack| {
                        let whole = at.base.saturating_add(entry.size) <= pack.len;
                        if whole {
                            pack.live = pack.live.saturating_add(entry.size);
                        }
                        whole
                    })
                }
                None => std::fs::metadata(self.path_of(key)).is_ok_and(|m| m.len() == entry.size),
            };
            if !present {
                gone.push(*key);
            }
            present
        });
        for key in gone {
            self.unpersist(&key)?;
        }
        if let Ok(files) = std::fs::read_dir(&self.data) {
            for file in files.flatten() {
                let name = file.file_name();
                let known = name
                    .to_str()
                    .and_then(parse_hex)
                    .and_then(|key| entries.get(&key))
                    .is_some_and(|entry| entry.packed.is_none());
                if !known {
                    let _ = std::fs::remove_file(file.path());
                }
            }
        }
        let mut state = self.lock();
        state.digests = entries
            .iter()
            .filter_map(|(key, entry)| entry.digest.map(|d| (d, *key)))
            .collect();
        state.entries = entries;
        state.clock = clock;
        state.next_pack = next_pack;
        state.dead_packs = packs
            .iter()
            .filter(|(_, pack)| pack.live == 0)
            .map(|(id, _)| *id)
            .collect();
        state.packs = packs;
        drop(state);
        // The database is what this open read: a pack none of its entries is in goes now.
        self.remove_dead_packs(self.take_dead_packs());
        Ok(())
    }

    /// The packs on disk, nothing live in them yet, and the number after the highest.
    fn open_packs(&self) -> io::Result<(HashMap<u64, Pack>, u64)> {
        let mut packs = HashMap::new();
        let mut next = 1_u64;
        for file in std::fs::read_dir(&self.packs)?.flatten() {
            let id = file
                .file_name()
                .to_str()
                .and_then(|name| u64::from_str_radix(name, 16).ok());
            let Some(id) = id else {
                let _ = std::fs::remove_file(file.path());
                continue;
            };
            let opened = File::open(file.path())?;
            let len = opened.metadata()?.len();
            next = next.max(id.saturating_add(1));
            packs.insert(
                id,
                Pack {
                    file: Arc::new(opened),
                    len,
                    live: 0,
                    pending: 0,
                },
            );
        }
        Ok((packs, next))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock_recover()
    }

    /// Commits `write` at the area's current durability, answering whether it removed anything
    /// ([`Write::RemoveInline`]): see [`commit_log`] for what each promises. Outside a window
    /// each commit waits for the disk; in one, the window's barrier ([`Self::sync_db`]) syncs
    /// them all at once.
    fn commit_write(&self, write: &Write<'_>) -> io::Result<bool> {
        self.commit_at(write, self.sync_writes.load(Ordering::Relaxed), false)
    }

    /// [`Self::commit_write`] for a write naming bytes not on the disk yet, which the next
    /// barrier syncs ([`Unsynced`]): they were noted for it before this commits.
    fn commit_naming_unsynced(&self, write: &Write<'_>) -> io::Result<bool> {
        self.commit_at(write, self.sync_writes.load(Ordering::Relaxed), true)
    }

    /// Adds `write` to the log and the overlay, and waits for the disk to hold the log when
    /// `sync`. An ephemeral area, which has no log, writes it into its database at once. A write
    /// that `names_unsynced` bytes never goes into a file of the log a sync is flushing: that
    /// file is sealed first ([`CommitLog::seal`]).
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the log's lock is held across the commit, so the log's order is the overlay's"
    )]
    fn commit_at(&self, write: &Write<'_>, sync: bool, names_unsynced: bool) -> io::Result<bool> {
        let _commits = tracing::trace_span!("area.commit", sync).entered();
        let mut log = self.log.lock_recover();
        let removed = write
            .removes_inline()
            .iter()
            .any(|key| self.has_inline(key));
        // A store whose sync failed takes nothing more: no write after is answered as kept.
        self.generations.check()?;
        let Some(kept) = log.as_mut() else {
            let mut overlay = Overlay::default();
            overlay.record(write, &mut std::iter::empty(), &mut std::iter::empty());
            let mut txn = self.database()?.begin_write().map_err(db_error)?;
            txn.set_durability(redb::Durability::None)
                .map_err(db_error)?;
            overlay.checkpoint(&txn)?;
            txn.commit().map_err(db_error)?;
            return Ok(removed);
        };
        if names_unsynced && kept.syncing() {
            self.seal(kept)?;
        }
        let logged = kept.append(write, names_unsynced)?;
        self.generations.wrote();
        let mut inline_at = logged.inline.into_iter();
        let mut outboard_at = logged.outboards.into_iter();
        self.overlay
            .write_recover()
            .current
            .record(write, &mut inline_at, &mut outboard_at);
        let due = kept.due(1);
        // A window's barrier checkpoints the log; one that falls far behind a writer is caught
        // up by the writer, so the overlay never holds more than a few checkpoints' worth.
        let behind = kept.due(4);
        drop(log);
        if sync {
            self.make_durable()?;
        }
        // A checkpoint already under way takes this log's commits soon after; waiting for it
        // would hold a close for the database's whole write.
        if ((sync && due) || behind)
            && let Some(one) = match self.checkpoints.try_lock() {
                Ok(one) => Some(one),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => None,
            }
        {
            self.checkpoint_holding(one)?;
        }
        Ok(removed)
    }

    /// Seal the file the log appends to (`kept`, under its lock), so commits go on in a new
    /// one, which the overlay's inline blobs are read from from now on.
    fn seal(&self, kept: &mut CommitLog) -> io::Result<()> {
        kept.seal()?;
        self.overlay.write_recover().current.log = Some(kept.file());
        Ok(())
    }

    /// Make every commit so far durable: the bytes the log names, then the log. Commits go on
    /// meanwhile; one that names bytes not yet on the disk is left to the next call.
    ///
    /// When there are such bytes, the file the log appends to is sealed as they are taken, so no
    /// commit after that lands in what is synced here. Otherwise that file is synced in place,
    /// and concurrent calls share the disk's flush. One runs at a time, so a call never syncs a
    /// record whose bytes another is still syncing.
    ///
    /// # Errors
    /// The bytes or the log could not be synced, and the area keeps nothing more
    /// ([`Self::fail`]); or an earlier sync failed.
    fn make_durable(&self) -> io::Result<()> {
        let _one = match self.durability.try_lock() {
            Ok(one) => one,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                tracing::trace!("a sync waits for the one under way");
                self.durability.lock_recover()
            }
        };
        // After a failed sync nothing is answered as on the disk, marked checked or written
        // into the database: the next start checks the log against the disk.
        self.generations.check()?;
        let (unsynced, current, (segments, names), marks, dir) = {
            let mut log = self.log.lock_recover();
            let Some(kept) = log.as_mut() else {
                return Ok(());
            };
            let unsynced = self.take_unsynced();
            let current = if unsynced.is_empty() {
                kept.begin_sync()
            } else {
                if let Err(error) = self.seal(kept) {
                    drop(log);
                    self.unsynced_again(unsynced);
                    return Err(error);
                }
                None
            };
            let segments = kept.take_unsynced_segments();
            let marks = kept.take_unmarked();
            (unsynced, current, segments, marks, kept.dir().to_path_buf())
        };
        let synced = self.sync_unsynced(&unsynced).and_then(|()| {
            let _syncs = tracing::trace_span!("area.sync_log").entered();
            for (_, segment) in &segments {
                sync_data(segment)?;
            }
            // An fsync outside this barrier may have taken the failure of a file this synced:
            // it is told before anything here is answered for.
            drop(self.outside.write_recover());
            self.generations.check()?;
            // Every byte the frames of the segments sealed before this took name is on the disk
            // now: opening need not check them.
            let marked = self
                .log
                .lock_recover()
                .as_ref()
                .map_or(Ok(false), |kept| kept.mark_synced(&marks))?;
            if names || marked {
                tilo_files::native::atomic::sync_directory(&dir)?;
            }
            current.as_ref().map_or(Ok(()), commit_log::ToSync::sync)
        });
        if let Some(current) = &current
            && let Some(kept) = self.log.lock_recover().as_mut()
        {
            kept.sync_ended(current, synced.is_ok());
        }
        // Nothing it took is synced again: the next sync of the same files could answer
        // success for pages the disk dropped.
        if let Err(error) = &synced {
            self.generations.fail(error);
        }
        synced
    }

    /// Write what the log holds into the database, in one transaction that waits for the disk,
    /// and let the log go. Commits go on meanwhile, into a new log and the overlay's next layer;
    /// reads see the layer being written until the database holds it.
    ///
    /// # Errors
    /// The database could not be written. The layer stays, and the log that holds it: the next
    /// checkpoint writes it again.
    fn checkpoint(&self) -> io::Result<()> {
        self.checkpoint_holding(self.checkpoints.lock_recover())
    }

    /// [`Self::checkpoint`] with its lock (`_one`) taken. The bytes the layer names are synced
    /// before the database's write, which holds up no commit.
    fn checkpoint_holding(&self, _one: MutexGuard<'_, ()>) -> io::Result<()> {
        let _checkpoints = tracing::trace_span!("area.checkpoint").entered();
        let durability = self.durability.lock_recover();
        self.generations.check()?;
        let left = self.overlay.read_recover().checkpointing.clone();
        let (layer, unsynced) = if let Some(layer) = left {
            (layer, self.take_unsynced())
        } else {
            let mut log = self.log.lock_recover();
            let Some(kept) = log.as_mut() else {
                return Ok(());
            };
            if !kept.holds_any() {
                return Ok(());
            }
            let unsynced = self.take_unsynced();
            if let Err(error) = kept.set_aside() {
                drop(log);
                self.unsynced_again(unsynced);
                return Err(error);
            }
            let mut layers = self.overlay.write_recover();
            let next = Overlay::logged_to(Some(kept.file()));
            let layer = Arc::new(std::mem::replace(&mut layers.current, next));
            layers.checkpointing = Some(Arc::clone(&layer));
            drop(layers);
            drop(log);
            (layer, unsynced)
        };
        // Each byte the layer names was noted before its record was committed, so it is in what
        // was just taken, or a barrier this waited for synced it.
        if let Err(error) = self.sync_unsynced(&unsynced) {
            self.generations.fail(&error);
            return Err(error);
        }
        drop(durability);
        drop(self.outside.write_recover());
        self.generations.check()?;
        if !layer.is_empty() {
            let mut txn = self.database()?.begin_write().map_err(db_error)?;
            txn.set_durability(redb::Durability::Immediate)
                .map_err(db_error)?;
            layer.checkpoint(&txn)?;
            // A commit that waits for the disk and fails may have failed its `fsync`.
            txn.commit()
                .map_err(db_error)
                .inspect_err(|error| self.fail(error))?;
        }
        let mut layers = self.overlay.write_recover();
        layers.checkpointing = None;
        self.checkpointed.fetch_add(1, Ordering::Release);
        drop(layers);
        if let Some(log) = self.log.lock_recover().as_mut() {
            log.checkpointed()?;
        }
        Ok(())
    }

    /// Makes every commit so far durable ([`Self::make_durable`]), and writes the log into the
    /// database once it grew past [`CHECKPOINT_AT`], [`CHECKPOINT_FRAMES`] or
    /// [`CHECKPOINT_SEGMENTS`]; a checkpoint that failed is made again.
    ///
    /// A pack no entry was in before it began goes once it made that durable, and a pack at
    /// least half dead is compacted after ([`Self::compact_packs`]).
    pub fn sync_db(&self) -> io::Result<()> {
        let _syncs = tracing::trace_span!("area.sync_db").entered();
        let dead = self.take_dead_packs();
        if let Err(error) = self.sync_index() {
            self.lock().dead_packs.extend(dead);
            return Err(error);
        }
        self.remove_dead_packs(dead);
        self.compact_packs().map(drop)
    }

    /// Makes every commit so far durable: [`Self::sync_db`] without what it does to packs.
    fn sync_index(&self) -> io::Result<()> {
        self.make_durable()?;
        let due = self
            .log
            .lock_recover()
            .as_ref()
            .is_some_and(|log| log.due(1));
        let one = self.checkpoints.lock_recover();
        if due || self.overlay.read_recover().checkpointing.is_some() {
            return self.checkpoint_holding(one);
        }
        drop(one);
        Ok(())
    }

    /// Take the bytes commits named that are not on the disk yet, for a barrier to sync before
    /// the log; one that could not begin hands it back ([`Self::unsynced_again`]). Once a sync
    /// of it began, nothing it took is handed back ([`Self::fail`]).
    fn take_unsynced(&self) -> Unsynced {
        let written = std::mem::take(&mut *self.written.lock_recover());
        let mut state = self.lock();
        Unsynced {
            packs: std::mem::take(&mut state.unsynced_packs),
            packs_dir: std::mem::take(&mut state.packs_dir_unsynced),
            written,
        }
    }

    fn unsynced_again(&self, unsynced: Unsynced) {
        self.written.lock_recover().extend(unsynced.written);
        let mut state = self.lock();
        for id in unsynced.packs {
            state.note_unsynced(id);
        }
        state.packs_dir_unsynced |= unsynced.packs_dir;
    }

    /// Sync the bytes [`Self::take_unsynced`] took: each pack once however many versions it
    /// took, the name of a pack created since, and the entry files written, a few at a time,
    /// and their names.
    fn sync_unsynced(&self, unsynced: &Unsynced) -> io::Result<()> {
        let packs: Vec<(u64, Arc<File>)> = {
            let state = self.lock();
            unsynced
                .packs
                .iter()
                .filter_map(|id| Some((*id, Arc::clone(&state.packs.get(id)?.file))))
                .collect()
        };
        for (id, file) in &packs {
            sync_data(file).map_err(|error| {
                io::Error::new(error.kind(), format!("pack {id:016x}: {error}"))
            })?;
        }
        if unsynced.packs_dir {
            tilo_files::native::atomic::sync_directory(&self.packs)?;
        }
        if unsynced.written.is_empty() {
            return Ok(());
        }
        self.sync_entry_files(&unsynced.written)?;
        // An entry file is renamed into place once written: its name is on the disk before a
        // record of it is.
        tilo_files::native::atomic::sync_directory(&self.data)
    }

    /// Sync the files of the entries `keys`. A window of a copy closes one small entry per file,
    /// and syncing them one after another makes the window cost their count. The filesystem
    /// batches the fsyncs of a group into one commit anyway, so a few syncers take the same
    /// window in a fraction of the time.
    fn sync_entry_files(&self, keys: &[AreaKey]) -> io::Result<()> {
        let syncers = std::thread::available_parallelism()
            .map_or(4, |cores| cores.get().clamp(2, 8))
            .min(keys.len().max(1));
        let per = keys.len().div_ceil(syncers).max(1);
        std::thread::scope(|scope| {
            // Every worker starts before any is waited for.
            let mut workers = Vec::with_capacity(syncers);
            for chunk in keys.chunks(per) {
                workers.push(scope.spawn(move || {
                    chunk.iter().try_for_each(|key| {
                        // An entry removed or replaced since it was written has nothing left
                        // to sync; one replaced before this barrier queued its bytes again
                        // under the same key.
                        if self.entry(key).is_none() {
                            return Ok(());
                        }
                        self.backing(key)
                            .and_then(|(file, _)| self.sync(&file))
                            .map_err(|error| {
                                io::Error::new(
                                    error.kind(),
                                    format!("{}: {error}", self.path_of(key).display()),
                                )
                            })
                    })
                }));
            }
            workers.into_iter().try_for_each(|worker| {
                worker.join().unwrap_or_else(|_| {
                    Err(io::Error::other("a barrier's sync worker did not finish"))
                })
            })
        })
    }

    /// The packs queued to go, for a barrier to remove once it made what emptied them durable.
    fn take_dead_packs(&self) -> Vec<u64> {
        std::mem::take(&mut self.lock().dead_packs)
    }

    /// Remove the packs in `dead` that are still empty and appended to by no one.
    fn remove_dead_packs(&self, dead: Vec<u64>) {
        for id in dead {
            let gone = {
                let mut state = self.lock();
                let empty = state.current_pack != Some(id)
                    && state
                        .packs
                        .get(&id)
                        .is_some_and(|pack| pack.live == 0 && pack.pending == 0);
                empty && state.packs.remove(&id).is_some()
            };
            if gone {
                let _ = std::fs::remove_file(self.pack_path(id));
            }
        }
    }

    fn pack_path(&self, id: u64) -> PathBuf {
        self.packs.join(format!("{id:016x}"))
    }

    /// Room for `len` bytes at the end of the current pack, a new one once it holds
    /// [`PACK_TARGET`]: the pack, its file and where the room starts. The append is pending in
    /// the pack, which therefore stays, until [`Self::settle`] says what became of it.
    fn reserve(&self, len: u64) -> io::Result<(u64, Arc<File>, u64)> {
        let mut state = self.lock();
        let full = state
            .current_pack
            .and_then(|id| state.packs.get(&id))
            .is_none_or(|pack| pack.len > 0 && pack.len.saturating_add(len) > PACK_TARGET);
        if full {
            let id = state.next_pack;
            let file = OpenOptions::new()
                .create_new(true)
                .read(true)
                .write(true)
                .open(self.pack_path(id))?;
            state.next_pack = id.saturating_add(1);
            state.packs.insert(
                id,
                Pack {
                    file: Arc::new(file),
                    len: 0,
                    live: 0,
                    pending: 0,
                },
            );
            state.packs_dir_unsynced = self.durable;
            if let Some(last) = state.current_pack.replace(id) {
                state.maybe_dead(last);
            }
        }
        let id = state
            .current_pack
            .ok_or_else(|| io::Error::other("no pack to append to"))?;
        let pack = state
            .packs
            .get_mut(&id)
            .ok_or_else(|| io::Error::other("the current pack is gone"))?;
        let base = pack.len;
        pack.len = pack.len.saturating_add(len);
        pack.pending = pack.pending.saturating_add(1);
        let file = Arc::clone(&pack.file);
        drop(state);
        Ok((id, file, base))
    }

    /// An append [`Self::reserve`] made room for is no longer pending: `live` bytes of it are an
    /// entry's now, or none when it failed or its entry went meanwhile.
    fn settle(state: &mut State, id: u64, live: u64) {
        if let Some(pack) = state.packs.get_mut(&id) {
            pack.pending = pack.pending.saturating_sub(1);
            pack.live = pack.live.saturating_add(live);
        }
        state.maybe_dead(id);
    }

    /// Appends `bytes` to the current pack: where they start, and whether they are left to the
    /// window's barrier rather than synced now, as they are when commits wait for the disk.
    fn append_packed(&self, bytes: &[u8]) -> io::Result<(Packed, bool)> {
        let len = bytes.len() as u64;
        let (pack, file, base) = self.reserve(len)?;
        let windowed = !self.sync_writes.load(Ordering::Relaxed);
        let written = file
            .write_all_at(bytes, base)
            .and_then(|()| if windowed { Ok(()) } else { self.sync(&file) });
        let mut state = self.lock();
        if let Err(error) = written {
            Self::settle(&mut state, pack, 0);
            return Err(error);
        }
        // Noted after the bytes are written, under the lock a barrier takes the list under: a
        // barrier that took it before this syncs the pack after these bytes, or the next one
        // does.
        let unsynced = self.durable && windowed;
        if unsynced {
            state.note_unsynced(pack);
        }
        drop(state);
        Ok((Packed { pack, base }, unsynced))
    }

    /// Copies the live entries of every pack at least half dead into the current pack, syncs
    /// them and records where they went; each such pack goes at the next barrier. Answers how
    /// many entries moved.
    ///
    /// # Errors
    /// A pack could not be read, or the copies written, synced or recorded; an entry whose new
    /// place was not recorded stays where it was.
    pub fn compact_packs(&self) -> io::Result<usize> {
        let _one = self.compacting.lock_recover();
        let candidates: Vec<u64> = {
            let mut state = self.lock();
            let candidates: Vec<u64> = state
                .packs
                .iter()
                .filter(|(_, pack)| {
                    pack.pending == 0 && pack.live > 0 && pack.live.saturating_mul(2) <= pack.len
                })
                .map(|(id, _)| *id)
                .collect();
            // Nothing more is appended to a pack being compacted.
            if state
                .current_pack
                .is_some_and(|current| candidates.contains(&current))
            {
                state.current_pack = None;
            }
            candidates
        };
        let mut moved = 0_usize;
        for id in candidates {
            moved = moved.saturating_add(self.compact_pack(id)?);
        }
        Ok(moved)
    }

    fn compact_pack(&self, id: u64) -> io::Result<usize> {
        let _compacts = tracing::trace_span!("area.compact_pack").entered();
        let (source, members) = {
            let state = self.lock();
            let Some(pack) = state.packs.get(&id) else {
                return Ok(0);
            };
            let members: Vec<(AreaKey, Packed, u64)> = state
                .entries
                .iter()
                .filter_map(|(key, entry)| {
                    let at = entry.packed?;
                    (at.pack == id).then_some((*key, at, entry.size))
                })
                .collect();
            let source = Arc::clone(&pack.file);
            drop(state);
            (source, members)
        };
        let mut copies: Vec<(AreaKey, Packed, Packed, u64)> = Vec::with_capacity(members.len());
        let written = (|| {
            let mut bytes = Vec::new();
            let mut synced: Vec<(u64, Arc<File>)> = Vec::new();
            for (key, from, size) in &members {
                bytes.resize(usize::try_from(*size).map_err(io::Error::other)?, 0);
                source.read_exact_at(&mut bytes, from.base)?;
                let (pack, file, base) = self.reserve(*size)?;
                copies.push((*key, *from, Packed { pack, base }, *size));
                file.write_all_at(&bytes, base)?;
                if !synced.iter().any(|(id, _)| *id == pack) {
                    synced.push((pack, file));
                }
            }
            // The copies are on the disk before any record names them, so the pack they came
            // from may go once the records are.
            for (_, file) in &synced {
                self.sync(file)?;
            }
            // The flag is left set: the next barrier syncs the name again before it makes the
            // records of other closes into that pack durable, which this sync may not cover.
            let new_pack = self.lock().packs_dir_unsynced;
            if new_pack {
                let _outside = self.outside.read_recover();
                tilo_files::native::atomic::sync_directory(&self.packs)
                    .inspect_err(|error| self.generations.fail(error))?;
            }
            Ok::<_, io::Error>(())
        })();
        let _commit = self.commit.lock_recover();
        let mut moving = Vec::with_capacity(copies.len());
        {
            let mut state = self.lock();
            for (key, from, to, size) in copies {
                // An entry removed or replaced meanwhile leaves its copy dead.
                let still = written.is_ok()
                    && state
                        .entries
                        .get(&key)
                        .is_some_and(|entry| entry.packed == Some(from));
                if still {
                    moving.push((key, from, to, size));
                } else {
                    Self::settle(&mut state, to.pack, 0);
                }
            }
            drop(state);
        }
        written?;
        // Recorded before the entries are read from their new place: a removal waits for the
        // commit lock held here, so its record comes after this one.
        let writes = moving
            .iter()
            .map(|(key, _, to, _)| Write::Packed(*key, Some((to.pack, to.base))))
            .collect::<Vec<_>>();
        if !writes.is_empty()
            && let Err(error) = self.commit_write(&Write::Batch(writes))
        {
            let mut state = self.lock();
            for (_, _, to, _) in &moving {
                Self::settle(&mut state, to.pack, 0);
            }
            return Err(error);
        }
        let mut state = self.lock();
        for (key, from, to, size) in &moving {
            let moved = match state.entries.get_mut(key) {
                Some(entry) if entry.packed == Some(*from) => {
                    entry.packed = Some(*to);
                    true
                }
                _ => false,
            };
            if moved {
                Self::settle(&mut state, to.pack, *size);
                state.release(*from, *size);
            } else {
                Self::settle(&mut state, to.pack, 0);
            }
        }
        drop(state);
        Ok(moving.len())
    }

    /// Write everything the log holds into the database, so the log is empty: what a store that
    /// stops leaves, which opens without applying anything.
    fn checkpoint_all(&self) -> io::Result<()> {
        self.checkpoint()?;
        self.checkpoint()
    }

    /// Whether a commit waits for a sync ([`Self::sync_db`]) to be durable: one in the log, or
    /// in a checkpoint that failed.
    pub fn has_unsynced(&self) -> bool {
        self.log
            .lock_recover()
            .as_ref()
            .is_some_and(CommitLog::has_unsynced)
            || self.overlay.read_recover().checkpointing.is_some()
    }

    /// Whether each commit waits for the disk; see [`Self::sync_db`] for the deferred group's end.
    pub fn set_sync_writes(&self, sync: bool) {
        self.sync_writes.store(sync, Ordering::Relaxed);
    }

    pub fn path_of(&self, key: &AreaKey) -> PathBuf {
        self.data.join(hex::encode(key))
    }

    pub fn budget(&self) -> u64 {
        self.budget.load(Ordering::Relaxed)
    }

    pub fn set_budget(&self, bytes: u64) {
        self.budget.store(bytes, Ordering::Relaxed);
    }

    /// Tell the budget which entries an always-on device holds, so it gives those up before content
    /// that may be harder to fetch. It only orders cached entries: it never makes a local-only or
    /// pinned entry evictable, nor keeps the budget from being met.
    pub fn set_held_elsewhere(&self, held: HeldElsewhere) {
        *self.held_elsewhere.write_recover() = Some(held);
    }

    /// Tell `told` of each key that starts being held here and each that stops, with whether
    /// it is held now: the one place content is installed or dropped reports itself, so what
    /// counts the bytes this computer holds follows it without walking or asking.
    pub fn set_presence(&self, told: PresenceTold) {
        *self.presence.write_recover() = Some(told);
    }

    fn note_presence(&self, key: &AreaKey, held: bool) {
        if let Some(told) = self.presence.read_recover().as_ref() {
            told(key, held);
        }
    }

    /// Resident bytes of cached entries, which the budget limits.
    fn cached_bytes(state: &State) -> u64 {
        state
            .entries
            .values()
            .filter(|e| e.retention.evictable())
            .map(|e| e.resident.total())
            .sum()
    }

    pub fn entry(&self, key: &AreaKey) -> Option<EntryInfo> {
        self.lock().entries.get(key).map(Entry::info)
    }

    /// Every entry key.
    pub fn keys(&self) -> Vec<AreaKey> {
        self.lock().entries.keys().copied().collect()
    }

    /// Whether `key` is a whole blob rather than a file version's content.
    pub fn is_blob(&self, key: &AreaKey) -> bool {
        self.lock()
            .entries
            .get(key)
            .is_some_and(|entry| entry.kind == Kind::Blob)
    }

    /// Every whole-blob entry key.
    pub fn blob_keys(&self) -> Vec<AreaKey> {
        self.lock()
            .entries
            .iter()
            .filter(|(_, entry)| entry.kind == Kind::Blob)
            .map(|(key, _)| *key)
            .collect()
    }

    /// Every hash in the chunk index: a chunk is a blob wherever it lives.
    pub fn chunk_hashes(&self) -> Vec<[u8; 32]> {
        let (rows, layers) = self.over_db(|| {
            let mut rows: Vec<(AreaKey, Vec<[u8; 32]>)> = Vec::new();
            if let Ok(db) = self.database()
                && let Ok(txn) = db.begin_read()
                && let Ok(members) = txn.open_table(MEMBERS)
            {
                for row in members.iter().ok().into_iter().flatten() {
                    let Ok((key, list)) = row else { continue };
                    rows.push((
                        key.value(),
                        list.value()
                            .chunks_exact(76)
                            .filter_map(|member| <[u8; 32]>::try_from(member.get(..32)?).ok())
                            .collect(),
                    ));
                }
            }
            rows
        });
        let mut hashes: Vec<[u8; 32]> = rows
            .into_iter()
            .filter(|(key, _)| !layers.owns_members(key))
            .flat_map(|(_, hashes)| hashes)
            .collect();
        for layer in layers.each() {
            for listed in layer.members.values().flatten() {
                hashes.extend(listed.iter().map(|(hash, _, _)| *hash));
            }
        }
        drop(layers);
        hashes.sort_unstable();
        hashes.dedup();
        hashes
    }

    /// What `read` reads of the database, and the overlay's layers over it, read in that order
    /// and again when a checkpoint ended in between: a key a layer held is then either still in
    /// the layer or in what was read, never in neither.
    fn over_db<D>(&self, read: impl Fn() -> D) -> (D, std::sync::RwLockReadGuard<'_, Layers>) {
        loop {
            let before = self.checkpointed.load(Ordering::Acquire);
            let read = read();
            let layers = self.overlay.read_recover();
            if self.checkpointed.load(Ordering::Acquire) == before {
                return (read, layers);
            }
        }
    }

    /// Stores `blobs` inline under their hashes, in one commit. Inline content is inside the index
    /// database, so the budget never evicts it: a manifest or a chunk an entry needs stays readable
    /// while the entry does.
    pub fn put_inline(&self, blobs: impl IntoIterator<Item = (AreaKey, Bytes)>) -> io::Result<()> {
        let blobs: Vec<_> = blobs.into_iter().collect();
        let write = Write::Inline(
            blobs
                .iter()
                .map(|(key, bytes)| (*key, Cow::Borrowed(bytes.as_ref())))
                .collect(),
        );
        self.commit_write(&write)?;
        for (key, _) in &blobs {
            self.note_presence(key, true);
        }
        Ok(())
    }

    /// The inline bytes of `key`.
    pub fn get_inline(&self, key: &AreaKey) -> Option<Vec<u8>> {
        // What a layer says, that the bytes are gone included, is newer than the database. A
        // blob it holds in the log is read with the overlay let go.
        let said = self
            .overlay
            .read_recover()
            .find(|layer| layer.inline.get(key).cloned());
        if let Some(held) = said {
            return held.map(Held::into_vec);
        }
        let txn = self.database().ok()?.begin_read().ok()?;
        let table = txn.open_table(INLINE).ok()?;
        table.get(*key).ok()?.map(|bytes| bytes.value().to_vec())
    }

    pub fn has_inline(&self, key: &AreaKey) -> bool {
        let said = self
            .overlay
            .read_recover()
            .find(|layer| layer.inline.get(key).map(Option::is_some));
        if let Some(held) = said {
            return held;
        }
        let db = match self.database() {
            Ok(db) => db,
            Err(error) => {
                self.note_read_failed(&error);
                return false;
            }
        };
        let txn = match db.begin_read() {
            Ok(txn) => txn,
            Err(error) => {
                self.note_read_failed(&error);
                return false;
            }
        };
        match txn.open_table(INLINE) {
            Ok(table) => match table.get(*key) {
                Ok(bytes) => bytes.is_some(),
                Err(error) => {
                    self.note_read_failed(&error);
                    false
                }
            },
            Err(redb::TableError::TableDoesNotExist(_)) => false,
            Err(error) => {
                self.note_read_failed(&error);
                false
            }
        }
    }

    /// Every inline blob's hash.
    pub fn inline_keys(&self) -> Vec<AreaKey> {
        let (stored, layers) = self.over_db(|| {
            let mut keys: HashSet<AreaKey> = HashSet::new();
            if let Ok(db) = self.database()
                && let Ok(txn) = db.begin_read()
                && let Ok(table) = txn.open_table(INLINE)
            {
                keys.extend(
                    table
                        .iter()
                        .ok()
                        .into_iter()
                        .flatten()
                        .filter_map(|row| row.ok().map(|(key, _)| key.value())),
                );
            }
            keys
        });
        let mut keys = stored;
        // The oldest layer first, so a newer one's word on a key is the last.
        for layer in layers.each().collect::<Vec<_>>().into_iter().rev() {
            for (key, bytes) in &layer.inline {
                if bytes.is_some() {
                    keys.insert(*key);
                } else {
                    keys.remove(key);
                }
            }
        }
        drop(layers);
        keys.into_iter().collect()
    }

    /// Removes `key`'s inline bytes. Returns whether it held any.
    pub fn remove_inline(&self, key: &AreaKey) -> io::Result<bool> {
        let removed = self.commit_write(&Write::RemoveInline(*key))?;
        if removed {
            self.note_presence(key, false);
        }
        Ok(removed)
    }

    /// The persisted BAO outboard of whole blob `key`.
    pub fn outboard(&self, key: &AreaKey) -> Option<Vec<u8>> {
        let said = self
            .overlay
            .read_recover()
            .find(|layer| layer.outboards.get(key).cloned());
        if let Some(held) = said {
            return held.map(Held::into_vec);
        }
        let txn = self.database().ok()?.begin_read().ok()?;
        let table = txn.open_table(OUTBOARDS).ok()?;
        table.get(*key).ok()?.map(|data| data.value().to_vec())
    }

    fn put_outboard(&self, key: &AreaKey, data: &[u8]) -> io::Result<()> {
        self.commit_write(&Write::Outboard(*key, Cow::Borrowed(data)))
            .map(drop)
    }

    /// The blob `tag` names, if any.
    pub fn reference(&self, tag: &str) -> Option<AreaKey> {
        let said = self
            .overlay
            .read_recover()
            .find(|layer| layer.references.get(tag).copied());
        if let Some(key) = said {
            return Some(key);
        }
        let txn = self.database().ok()?.begin_read().ok()?;
        let table = txn.open_table(REFERENCE_TAGS).ok()?;
        Some(table.get(tag).ok()??.value())
    }

    /// Makes `tag` a name for blob `hash`.
    pub fn set_reference(&self, tag: &str, hash: &AreaKey) -> io::Result<()> {
        self.commit_write(&Write::Reference(Cow::Borrowed(tag), *hash))
            .map(drop)
    }

    /// `key`'s size and the ranges of it that are resident.
    pub fn resident(&self, key: &AreaKey) -> Option<(u64, Vec<Range<u64>>)> {
        self.lock().entries.get(key).map(|entry| {
            (
                entry.size,
                entry.resident.iter().cloned().collect::<Vec<Range<u64>>>(),
            )
        })
    }

    /// Resident bytes of cached entries (what the budget limits) and of all
    /// entries.
    pub fn used(&self) -> (u64, u64) {
        let state = self.lock();
        state.entries.values().fold((0, 0), |(cached, all), e| {
            let resident = e.resident.total();
            (
                if e.retention == Retention::Cached {
                    cached.saturating_add(resident)
                } else {
                    cached
                },
                all.saturating_add(resident),
            )
        })
    }

    /// Parts of `range` of `key` that are not resident (all of it when the area has no such entry).
    pub fn missing(&self, key: &AreaKey, range: &Range<u64>) -> Vec<Range<u64>> {
        let state = self.lock();
        match state.entries.get(key) {
            Some(entry) => {
                let clipped = range.start.min(entry.size)..range.end.min(entry.size);
                entry.resident.missing(&clipped)
            }
            None if range.is_empty() => Vec::new(),
            None => vec![range.clone()],
        }
    }

    /// Where `range` of `key` (an entry of `size` bytes) can be read, marking the entry as used.
    pub fn residency(&self, key: &AreaKey, size: u64, range: &Range<u64>) -> Residency {
        let clipped = range.start.min(size)..range.end.min(size);
        let missing = {
            let mut state = self.lock();
            let now = state.tick();
            match state.entries.get_mut(key) {
                Some(entry) if entry.size == size => {
                    entry.last_use = now;
                    Some(entry.resident.missing(&clipped))
                }
                _ => None,
            }
        };
        match missing {
            Some(missing) if missing.is_empty() => Residency::Complete(self.path_of(key)),
            Some(missing) => Residency::Missing(missing),
            None if size == 0 => match self.ensure(key, 0, Retention::Cached, &[]) {
                Ok(()) => Residency::Complete(self.path_of(key)),
                Err(_) => Residency::Missing(Vec::new()),
            },
            None if clipped.is_empty() => Residency::Missing(Vec::new()),
            None => Residency::Missing(vec![clipped]),
        }
    }

    /// Makes sure `key` has an entry of `size` bytes, creating an empty sparse one if needed. An entry
    /// with another size is replaced, and a stricter retention than the entry has is applied.
    /// `chunks` indexes the chunks of a content entry as `(hash, offset, len)`.
    pub fn ensure(
        &self,
        key: &AreaKey,
        size: u64,
        retention: Retention,
        chunks: &[([u8; 32], u64, u32)],
    ) -> io::Result<()> {
        let _create = self.create.lock_recover();
        let existing = {
            let mut state = self.lock();
            state.entries.get_mut(key).map(|entry| {
                let same = entry.size == size;
                // Only what the budget could take is held back; nothing asked for here makes an entry
                // evictable.
                let stricter = same && entry.retention.evictable() && !retention.evictable();
                if stricter {
                    entry.retention = retention;
                }
                (same, stricter)
            })
        };
        match existing {
            Some((true, stricter)) => {
                return if stricter { self.persist(key) } else { Ok(()) };
            }
            Some((false, _)) => self.remove(key)?,
            None => {}
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(self.path_of(key))?;
        file.set_len(size)?;
        {
            let mut state = self.lock();
            let now = state.tick();
            let generation = state.next_generation();
            state.entries.insert(
                *key,
                Entry {
                    size,
                    resident: RangeSet::new(),
                    retention,
                    last_use: now,
                    digest: None,
                    kind: Kind::Content,
                    unsynced: 0,
                    durable: RangeSet::new(),
                    generation,
                    packed: None,
                },
            );
            state.hold_open(*key, Arc::new(file));
        }
        self.index_chunks(key, chunks)?;
        self.persist(key)
    }

    fn index_chunks(&self, key: &AreaKey, chunks: &[([u8; 32], u64, u32)]) -> io::Result<()> {
        if chunks.is_empty() {
            return Ok(());
        }
        let _commit = self.commit.lock_recover();
        self.commit_write(&Write::Chunks(*key, Cow::Borrowed(chunks)))
            .map(drop)
    }

    pub fn find_chunk(&self, hash: &[u8; 32]) -> Option<ChunkLocation> {
        let (stored, layers) = self.over_db(|| {
            let mut stored: Vec<ChunkLocation> = Vec::new();
            match self.database().map(|db| db.begin_read()) {
                Ok(Ok(txn)) => match txn.open_multimap_table(CHUNKS) {
                    Ok(index) => match index.get(*hash) {
                        Ok(values) => {
                            for value in values {
                                match value {
                                    Ok(value) => {
                                        stored.push(ChunkLocation::decode(&value.value()));
                                    }
                                    Err(error) => self.note_read_failed(&error),
                                }
                            }
                        }
                        Err(error) => self.note_read_failed(&error),
                    },
                    Err(redb::TableError::TableDoesNotExist(_)) => {}
                    Err(error) => self.note_read_failed(&error),
                },
                Ok(Err(error)) => self.note_read_failed(&error),
                Err(error) => self.note_read_failed(&error),
            }
            stored
        });
        // A layer's word on an entry's chunks is newer than an older layer's and the database's.
        let mut candidates: Vec<ChunkLocation> = Vec::new();
        let mut newer: Vec<&Overlay> = Vec::new();
        for layer in layers.each() {
            candidates.extend(
                layer
                    .chunk(hash)
                    .iter()
                    .filter(|location| {
                        !newer
                            .iter()
                            .any(|newer| newer.members.contains_key(&location.key))
                    })
                    .copied(),
            );
            newer.push(layer);
        }
        candidates.extend(
            stored
                .into_iter()
                .filter(|location| !layers.owns_members(&location.key)),
        );
        drop(newer);
        drop(layers);
        let state = self.lock();
        candidates.into_iter().find(|c| {
            state
                .entries
                .get(&c.key)
                .is_some_and(|e| e.resident.contains(&c.range()))
        })
    }

    /// The open file of `key`, an entry with a file of its own: a packed one has none
    /// ([`Self::backing`] says where its bytes are).
    pub fn file(&self, key: &AreaKey) -> io::Result<Arc<File>> {
        {
            let state = self.lock();
            let Some(entry) = state.entries.get(key) else {
                return Err(io::Error::new(io::ErrorKind::NotFound, "no such entry"));
            };
            if entry.packed.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "the entry is packed with others",
                ));
            }
            if let Some(file) = state.handles.get(key) {
                return Ok(Arc::clone(file));
            }
        }
        let file = Arc::new(
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(self.path_of(key))?,
        );
        self.lock().hold_open(*key, Arc::clone(&file));
        Ok(file)
    }

    /// The file `key`'s bytes are in and where in it they start: its own file at its start, or
    /// its pack where it was appended.
    pub fn backing(&self, key: &AreaKey) -> io::Result<(Arc<File>, u64)> {
        let packed = {
            let state = self.lock();
            let Some(entry) = state.entries.get(key) else {
                return Err(io::Error::new(io::ErrorKind::NotFound, "no such entry"));
            };
            let packed = entry.packed.map(|at| {
                state
                    .packs
                    .get(&at.pack)
                    .map(|pack| (Arc::clone(&pack.file), at.base))
            });
            drop(state);
            packed
        };
        match packed {
            Some(Some(found)) => Ok(found),
            Some(None) => Err(io::Error::other("a packed entry's pack is gone")),
            None => Ok((self.file(key)?, 0)),
        }
    }

    /// Writes `bytes` at `offset` of `key` without marking them resident.
    pub fn write_at(&self, key: &AreaKey, offset: u64, bytes: &[u8]) -> io::Result<()> {
        let size = self
            .entry(key)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such entry"))?
            .size;
        if offset.saturating_add(bytes.len() as u64) > size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "write past the end of the entry",
            ));
        }
        self.file(key)?.write_all_at(bytes, offset)
    }

    /// Records `ranges` of `key` (bytes already written to its file) as resident. They are readable at
    /// once; the record reaches disk after the file's data is synced, with `durable` now or otherwise
    /// once `SYNC_BATCH` bytes accumulated or the entry is complete, so a recorded range is never one
    /// a crash could lose.
    pub fn mark_resident(
        &self,
        key: &AreaKey,
        ranges: &[Range<u64>],
        durable: bool,
    ) -> io::Result<()> {
        self.mark_resident_in(key, None, ranges, durable)
    }

    pub fn generation(&self, key: &AreaKey) -> Option<u64> {
        self.lock().entries.get(key).map(|e| e.generation)
    }

    /// The file of `key` with its generation, for writes recorded later with
    /// [`Self::mark_resident_in`].
    pub fn file_in_generation(&self, key: &AreaKey) -> io::Result<(Arc<File>, u64)> {
        let generation = || self.lock().entries.get(key).map(|e| e.generation);
        let before = generation();
        let file = self.file(key)?;
        match (before, generation()) {
            (Some(a), Some(b)) if a == b => Ok((file, a)),
            _ => Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "the entry was replaced",
            )),
        }
    }

    /// [`Self::mark_resident`] for bytes written into the file of `generation`: when the entry has been
    /// replaced since, nothing is recorded.
    pub fn mark_resident_in(
        &self,
        key: &AreaKey,
        generation: Option<u64>,
        ranges: &[Range<u64>],
        durable: bool,
    ) -> io::Result<()> {
        if ranges.is_empty() {
            return Ok(());
        }
        let (snapshot, complete) = {
            let mut guard = self.lock();
            let state = &mut *guard;
            let now = state.tick();
            let entry = state
                .entries
                .get_mut(key)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such entry"))?;
            if generation.is_some_and(|g| g != entry.generation) {
                drop(guard);
                return Ok(());
            }
            let before = entry.resident.total();
            let was_complete = before >= entry.size;
            for range in ranges {
                entry
                    .resident
                    .insert(range.start.min(entry.size)..range.end.min(entry.size));
            }
            entry.last_use = now;
            let added = entry.resident.total().saturating_sub(before);
            entry.unsynced = entry.unsynced.saturating_add(added);
            let complete = !was_complete && entry.resident.total() >= entry.size;
            let due =
                durable || entry.unsynced >= SYNC_BATCH || entry.resident.total() >= entry.size;
            let snapshot = due.then(|| {
                entry.unsynced = 0;
                entry.stored()
            });
            drop(guard);
            (snapshot, complete)
        };
        if complete {
            self.note_presence(key, true);
        }
        match snapshot {
            Some(stored) => self.persist_synced(key, &stored),
            None => Ok(()),
        }
    }

    /// Syncs `key`'s data, then records `stored`, a snapshot taken before the sync: ranges recorded
    /// later are not covered by it.
    fn persist_synced(&self, key: &AreaKey, stored: &Stored) -> io::Result<()> {
        self.sync(self.backing(key)?.0.as_ref())?;
        self.persist_stored(key, stored)?;
        let mut state = self.lock();
        if let Some(entry) = state.entries.get_mut(key) {
            let recorded = range_set(&stored.resident);
            if recorded.total() > entry.durable.total() {
                entry.durable = recorded;
            }
        }
        drop(state);
        Ok(())
    }

    pub fn read_at(&self, key: &AreaKey, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        self.read_resident(key, offset..offset.saturating_add(len), |_| true)
    }

    /// Bytes `range` of a version of `size` bytes kept as the content entry `key`, its content
    /// id, when every one of them is here: one read of its file or its pack, wherever the
    /// version's chunks are. `None` when no such entry holds them, as for a version kept as loose
    /// chunks.
    pub fn read_version(&self, key: &AreaKey, size: u64, range: Range<u64>) -> Option<Vec<u8>> {
        self.read_resident(key, range, |entry| {
            entry.kind == Kind::Content && entry.size == size
        })
        .ok()
    }

    /// Bytes `range` of `key`, clipped to its size, when `accept` takes its entry and every byte
    /// is resident. The area's lock is taken once, for the residency, the use and where the
    /// bytes are; they are read with it let go.
    fn read_resident(
        &self,
        key: &AreaKey,
        range: Range<u64>,
        accept: impl FnOnce(&Entry) -> bool,
    ) -> io::Result<Vec<u8>> {
        let not_resident = || io::Error::new(io::ErrorKind::NotFound, "range is not resident");
        let (backing, range) = {
            let mut guard = self.lock();
            let now = guard.tick();
            let State {
                entries,
                packs,
                handles,
                ..
            } = &mut *guard;
            let entry = entries
                .get_mut(key)
                .filter(|entry| accept(entry))
                .ok_or_else(not_resident)?;
            let end = range.end.min(entry.size);
            let range = range.start.min(end)..end;
            if !entry.resident.missing(&range).is_empty() {
                return Err(not_resident());
            }
            entry.last_use = now;
            let backing = match entry.packed {
                Some(at) => Some((
                    packs
                        .get(&at.pack)
                        .map(|pack| Arc::clone(&pack.file))
                        .ok_or_else(|| io::Error::other("a packed entry's pack is gone"))?,
                    at.base,
                )),
                None => handles.get(key).map(|file| (Arc::clone(file), 0)),
            };
            drop(guard);
            (backing, range)
        };
        let (file, base) = match backing {
            Some(backing) => backing,
            None => (self.file(key)?, 0),
        };
        let len = range.end.saturating_sub(range.start);
        let mut out = vec![0_u8; usize::try_from(len).map_err(io::Error::other)?];
        file.read_exact_at(&mut out, base.saturating_add(range.start))?;
        self.read_bytes.fetch_add(len, Ordering::Relaxed);
        Ok(out)
    }

    pub fn read_bytes(&self) -> u64 {
        self.read_bytes.load(Ordering::Relaxed)
    }

    pub fn touch(&self, key: &AreaKey) {
        let mut state = self.lock();
        let now = state.tick();
        if let Some(entry) = state.entries.get_mut(key) {
            entry.last_use = now;
        }
    }

    /// Changes `key`'s retention.
    pub fn set_retention(&self, key: &AreaKey, retention: Retention) -> io::Result<()> {
        let changed = {
            let mut state = self.lock();
            match state.entries.get_mut(key) {
                Some(entry) if entry.retention != retention => {
                    entry.retention = retention;
                    true
                }
                _ => false,
            }
        };
        if changed { self.persist(key) } else { Ok(()) }
    }

    /// Keeps `key` offline ([`Retention::kept_offline`]), or stops keeping it
    /// ([`Retention::released`]).
    pub fn keep_offline(&self, key: &AreaKey, keep: bool) -> io::Result<()> {
        let Some(current) = self.lock().entries.get(key).map(|entry| entry.retention) else {
            return Ok(());
        };
        let wanted = if keep {
            current.kept_offline()
        } else {
            current.released()
        };
        self.set_retention(key, wanted)
    }

    /// Keeps exactly the entries in `kept` offline: an evictable one among them is pinned, and a pinned
    /// entry outside them (unpinned since, an earlier version of a pinned file, a deleted file) is
    /// released to the budget. Entries only this device holds are never touched. Returns how many
    /// entries changed.
    pub fn keep_offline_only(&self, kept: &HashSet<AreaKey>) -> io::Result<usize> {
        let changed: Vec<AreaKey> = {
            let mut state = self.lock();
            state
                .entries
                .iter_mut()
                .filter_map(|(key, entry)| {
                    let wanted = if kept.contains(key) {
                        entry.retention.kept_offline()
                    } else {
                        entry.retention.released()
                    };
                    (wanted != entry.retention).then(|| {
                        entry.retention = wanted;
                        *key
                    })
                })
                .collect()
        };
        for key in &changed {
            self.persist(key)?;
        }
        Ok(changed.len())
    }

    /// Makes `key` a complete entry holding the first `len` bytes of `source`: cloned where the
    /// filesystem shares extents, copied otherwise. `chunks` are indexed as by [`Self::ensure`].
    pub fn adopt_clone(
        &self,
        key: &AreaKey,
        source: &File,
        len: u64,
        retention: Retention,
        chunks: &[([u8; 32], u64, u32)],
    ) -> io::Result<()> {
        let staging = self.staging_path(key);
        let result = (|| {
            let target = OpenOptions::new()
                .create(true)
                .truncate(true)
                .read(true)
                .write(true)
                .open(&staging)?;
            clone_or_copy(source, &target, len)?;
            self.sync(&target)?;
            Ok::<_, io::Error>(target)
        })();
        let target = match result {
            Ok(target) => target,
            Err(error) => {
                let _ = std::fs::remove_file(&staging);
                return Err(error);
            }
        };
        self.install(
            key,
            &staging,
            target,
            len,
            retention,
            &Shape {
                kind: Kind::Content,
                digest: None,
                chunks,
                manifest: None,
            },
            true,
        )
    }

    pub fn adopt_bytes(
        &self,
        key: &AreaKey,
        bytes: &[u8],
        retention: Retention,
        chunks: &[([u8; 32], u64, u32)],
    ) -> io::Result<()> {
        self.adopt_entry_bytes(key, bytes, retention, chunks, None)
    }

    /// [`Self::adopt_bytes`] for a file version, whose encoded `manifest` (naming the entry's
    /// chunks) is stored in the same commit as the entry.
    ///
    /// A version no larger than [`PACKED_MAX`] is appended to the current pack: a copy of many
    /// small files writes each once, into a file it shares, and a window's barrier syncs that
    /// file once for all of them.
    pub fn adopt_version_bytes(
        &self,
        key: &AreaKey,
        bytes: &[u8],
        retention: Retention,
        chunks: &[([u8; 32], u64, u32)],
        manifest: Option<&[u8]>,
    ) -> io::Result<()> {
        let len = bytes.len() as u64;
        if len == 0 || len > PACKED_MAX {
            return self.adopt_entry_bytes(key, bytes, retention, chunks, manifest);
        }
        let (at, unsynced) = self.append_packed(bytes)?;
        let _create = self.create.lock_recover();
        if self.entry(key).is_some()
            && let Err(error) = self.remove(key)
        {
            Self::settle(&mut self.lock(), at.pack, 0);
            return Err(error);
        }
        let stored = {
            let mut guard = self.lock();
            let state = &mut *guard;
            let now = state.tick();
            let generation = state.next_generation();
            Self::settle(state, at.pack, len);
            let entry = Entry {
                size: len,
                resident: RangeSet::full(len),
                retention,
                last_use: now,
                digest: None,
                kind: Kind::Content,
                unsynced: 0,
                durable: RangeSet::full(len),
                generation,
                packed: Some(at),
            };
            let stored = entry.stored();
            state.entries.insert(*key, entry);
            drop(guard);
            stored
        };
        self.note_presence(key, true);
        // One commit for everything a version stores, as [`Self::install`] makes it, and where
        // its bytes are.
        let state = postcard::to_allocvec(&stored).map_err(db_error)?;
        let mut writes = Vec::with_capacity(4);
        if !chunks.is_empty() {
            writes.push(Write::Chunks(*key, Cow::Borrowed(chunks)));
        }
        if let Some(manifest) = manifest {
            writes.push(Write::Inline(vec![(*key, Cow::Borrowed(manifest))]));
        }
        writes.push(Write::Packed(*key, Some((at.pack, at.base))));
        writes.push(Write::Entries(vec![(*key, Cow::Owned(state))]));
        let batch = Write::Batch(writes);
        if unsynced {
            self.commit_naming_unsynced(&batch).map(drop)
        } else {
            self.commit_write(&batch).map(drop)
        }
    }

    /// [`Self::adopt_version_bytes`] into a file of the entry's own.
    fn adopt_entry_bytes(
        &self,
        key: &AreaKey,
        bytes: &[u8],
        retention: Retention,
        chunks: &[([u8; 32], u64, u32)],
        manifest: Option<&[u8]>,
    ) -> io::Result<()> {
        // A chunk file per version is what a copy of small files writes; syncing each one here
        // made a photo pay four fsyncs, tens of milliseconds each on a common disk. A store
        // syncing on a window leaves them to the barrier instead.
        let windowed = self.durable && !self.sync_writes.load(Ordering::Relaxed);
        let staging = self.staging_path(key);
        let result = (|| {
            let target = OpenOptions::new()
                .create(true)
                .truncate(true)
                .read(true)
                .write(true)
                .open(&staging)?;
            target.write_all_at(bytes, 0)?;
            if !windowed {
                self.sync(&target)?;
            }
            Ok::<_, io::Error>(target)
        })();
        let target = match result {
            Ok(target) => target,
            Err(error) => {
                let _ = std::fs::remove_file(&staging);
                return Err(error);
            }
        };
        self.install(
            key,
            &staging,
            target,
            bytes.len() as u64,
            retention,
            &Shape {
                kind: Kind::Content,
                digest: None,
                chunks,
                manifest,
            },
            !windowed,
        )
    }

    /// Make the entry files and packs written since the last barrier durable, and then the
    /// log that names them ([`Self::sync_db`]): a window's barrier, run before the mount syncs
    /// the journals that name the tree, so a name a barrier makes durable never points at bytes
    /// that are not. Costs the writes since the last barrier, not the store's size.
    ///
    /// A process killed before this still holds the bytes (the page cache outlives it), and
    /// the commits that record them are in the log; only a power loss can lose the window.
    ///
    /// Answers whether there was anything to sync, and so whether it made the index durable.
    ///
    /// # Errors
    /// An entry's file, a pack or the log could not be synced, now or before: no record naming
    /// what it wrote is made durable, and the area keeps nothing more until it opens again.
    pub fn sync_written(&self) -> io::Result<bool> {
        let _syncs = tracing::trace_span!("area.sync_written").entered();
        self.check()?;
        if !self.durable {
            self.written.lock_recover().clear();
            return Ok(false);
        }
        if !self.has_unsynced_data() {
            return Ok(false);
        }
        self.sync_db()?;
        Ok(true)
    }

    /// Whether a written entry file waits for the next barrier ([`Self::sync_written`]).
    pub fn has_unsynced_data(&self) -> bool {
        if !self.written.lock_recover().is_empty() {
            return true;
        }
        let state = self.lock();
        !state.unsynced_packs.is_empty() || state.packs_dir_unsynced
    }

    /// Makes `key` a complete entry by moving the file at `path` in (a copy when it lives on another
    /// filesystem). Returns the BLAKE3 of its bytes; another complete keyed entry with the same bytes
    /// shares extents with it where the filesystem allows.
    pub fn adopt_file(
        &self,
        key: &AreaKey,
        path: &Path,
        retention: Retention,
    ) -> io::Result<[u8; 32]> {
        let digest = hash_file(path)?;
        self.adopt_hashed_file(key, path, digest, retention)?;
        Ok(digest)
    }

    /// [`Self::adopt_file`] for a caller that already read the bytes' BLAKE3, so the file does not
    /// have to be read twice.
    pub fn adopt_hashed_file(
        &self,
        key: &AreaKey,
        path: &Path,
        digest: [u8; 32],
        retention: Retention,
    ) -> io::Result<()> {
        let staging = self.staging_path(key);
        if std::fs::rename(path, &staging).is_err() {
            std::fs::copy(path, &staging)?;
            std::fs::remove_file(path)?;
        }
        let target = OpenOptions::new().read(true).write(true).open(&staging)?;
        self.sync(&target)?;
        let len = target.metadata()?.len();
        self.share_extents(&digest, &target, len);
        self.install(
            key,
            &staging,
            target,
            len,
            retention,
            &Shape {
                kind: Kind::Content,
                digest: Some(digest),
                chunks: &[],
                manifest: None,
            },
            true,
        )
    }

    /// Makes `key` a complete whole-blob entry holding `bytes`, with `outboard` its BAO outboard.
    pub fn adopt_blob_bytes(&self, key: &AreaKey, bytes: &[u8], outboard: &[u8]) -> io::Result<()> {
        self.adopt_bytes(key, bytes, Retention::LocalOnly, &[])?;
        let mut state = self.lock();
        if let Some(entry) = state.entries.get_mut(key) {
            entry.kind = Kind::Blob;
            entry.digest = Some(*key);
        }
        state.digests.insert(*key, *key);
        drop(state);
        self.persist(key)?;
        self.put_outboard(key, outboard)
    }

    /// Makes `key` a complete whole-blob entry holding the first `len` bytes of `source`, cloned
    /// where the filesystem shares extents and copied otherwise, with `outboard` its BAO outboard.
    pub fn adopt_blob_clone(
        &self,
        key: &AreaKey,
        source: &File,
        len: u64,
        outboard: &[u8],
    ) -> io::Result<()> {
        self.adopt_clone(key, source, len, Retention::LocalOnly, &[])?;
        let mut state = self.lock();
        if let Some(entry) = state.entries.get_mut(key) {
            entry.kind = Kind::Blob;
            entry.digest = Some(*key);
        }
        state.digests.insert(*key, *key);
        drop(state);
        self.persist(key)?;
        self.put_outboard(key, outboard)
    }

    /// A fresh staging file under the area's data directory, for content that is hashed as it
    /// arrives: [`Self::install_staged_blob`] makes it a entry, and a caller that abandons the
    /// import removes the path.
    pub fn staging_file(&self) -> io::Result<(PathBuf, File)> {
        let n = self.staging.fetch_add(1, Ordering::Relaxed);
        let path = self.data.join(format!(".{n}.staging"));
        let file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&path)?;
        Ok((path, file))
    }

    /// Makes `staging` (readable in full, `len` bytes long) the whole-blob entry `key`, whose BLAKE3
    /// is `key`, with `outboard` its BAO outboard.
    pub fn install_staged_blob(
        &self,
        key: &AreaKey,
        staging: &Path,
        len: u64,
        outboard: &[u8],
    ) -> io::Result<()> {
        let target = OpenOptions::new().read(true).write(true).open(staging)?;
        self.sync(&target)?;
        self.install(
            key,
            staging,
            target,
            len,
            Retention::LocalOnly,
            &Shape {
                kind: Kind::Blob,
                digest: Some(*key),
                chunks: &[],
                manifest: None,
            },
            true,
        )?;
        self.put_outboard(key, outboard)
    }

    fn staging_path(&self, key: &AreaKey) -> PathBuf {
        let n = self.staging.fetch_add(1, Ordering::Relaxed);
        self.data.join(format!(".{}.{n}.staging", hex::encode(key)))
    }

    fn install(
        &self,
        key: &AreaKey,
        staging: &Path,
        file: File,
        len: u64,
        retention: Retention,
        shape: &Shape<'_>,
        synced: bool,
    ) -> io::Result<()> {
        let (kind, digest, chunks) = (shape.kind, shape.digest, shape.chunks);
        let manifest = shape.manifest;
        let _create = self.create.lock_recover();
        if self.entry(key).is_some() {
            self.remove(key)?;
        }
        std::fs::rename(staging, self.path_of(key))?;
        if !synced {
            // Queued before the record is committed: a barrier that took it syncs the bytes, and
            // the record is either in what that barrier makes durable after them, or in a later
            // part of the log ([`Self::make_durable`]).
            self.written.lock_recover().push(*key);
        }
        {
            let mut state = self.lock();
            let now = state.tick();
            let generation = state.next_generation();
            state.entries.insert(
                *key,
                Entry {
                    size: len,
                    resident: RangeSet::full(len),
                    retention,
                    last_use: now,
                    digest,
                    kind,
                    unsynced: 0,
                    durable: RangeSet::full(len),
                    generation,
                    packed: None,
                },
            );
            state.hold_open(*key, Arc::new(file));
            if let Some(digest) = digest {
                state.digests.insert(digest, *key);
            }
        }
        self.note_presence(key, true);
        // One commit for everything a version stores: the entry's state, its chunk index, and the
        // manifest naming them, so a closed file costs one transaction rather than three.
        let stored = self
            .lock()
            .entries
            .get(key)
            .map(|entry| entry.stored_with(&entry.durable));
        let Some(stored) = stored else {
            return Ok(());
        };
        let bytes = postcard::to_allocvec(&stored).map_err(db_error)?;
        let mut writes = Vec::with_capacity(3);
        if !chunks.is_empty() {
            writes.push(Write::Chunks(*key, Cow::Borrowed(chunks)));
        }
        if let Some(manifest) = manifest {
            writes.push(Write::Inline(vec![(*key, Cow::Borrowed(manifest))]));
        }
        writes.push(Write::Entries(vec![(*key, Cow::Owned(bytes))]));
        let batch = Write::Batch(writes);
        if synced {
            self.commit_write(&batch).map(drop)
        } else {
            self.commit_naming_unsynced(&batch).map(drop)
        }
    }

    fn share_extents(&self, digest: &[u8; 32], target: &File, len: u64) {
        let twin = self.lock().digests.get(digest).copied();
        let Some(twin) = twin else { return };
        let Ok(source) = self.file(&twin) else { return };
        if self
            .entry(&twin)
            .is_some_and(|e| e.complete() && e.size == len)
        {
            let _ = reflink(&source, target);
        }
    }

    /// Writes `len` bytes read from `body` at `offset` of `key` (an entry of `size` bytes, created if
    /// needed) and records them resident. A keyed entry that becomes complete is fingerprinted and
    /// shares extents with an identical one.
    pub fn fill_from(
        &self,
        key: &AreaKey,
        size: u64,
        offset: u64,
        body: &mut dyn Read,
        len: u64,
    ) -> io::Result<()> {
        self.ensure(key, size, Retention::Cached, &[])?;
        let file = self.file(key)?;
        let end = offset.saturating_add(len).min(size);
        let mut buffer = vec![0_u8; COPY_BUFFER];
        let mut at = offset;
        while at < end {
            let want = usize::try_from(end.saturating_sub(at))
                .unwrap_or(usize::MAX)
                .min(buffer.len());
            let chunk = buffer.get_mut(..want).unwrap_or_default();
            let read = body.read(chunk)?;
            if read == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "source ended early",
                ));
            }
            file.write_all_at(chunk.get(..read).unwrap_or_default(), at)?;
            at = at.saturating_add(read as u64);
        }
        self.mark_resident(key, std::slice::from_ref(&(offset..end)), false)?;
        if self.entry(key).is_some_and(|e| e.complete()) {
            let digest = hash_file(&self.path_of(key))?;
            self.share_extents(&digest, &file, size);
            {
                let mut state = self.lock();
                if let Some(entry) = state.entries.get_mut(key) {
                    entry.digest = Some(digest);
                }
                state.digests.entry(digest).or_insert(*key);
            }
            self.persist(key)?;
        }
        self.evict_to_budget(&[*key]);
        Ok(())
    }

    /// Copies `range` of `key` into `dest` at the same offsets: a clone of shared extents where the
    /// filesystem allows. Every byte must be resident.
    pub fn copy_to(&self, key: &AreaKey, range: &Range<u64>, dest: &File) -> io::Result<()> {
        if !self.missing(key, range).is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "range is not resident",
            ));
        }
        self.touch(key);
        let (source, base) = self.backing(key)?;
        copy_range(
            &source,
            base.saturating_add(range.start),
            dest,
            range.start,
            range.end.saturating_sub(range.start),
        )
    }

    /// Removes `key`, its file and its chunk index entries.
    ///
    /// `adopt_fetched` makes `key` a complete [`Retention::Fetchable`] entry holding `bytes`, fetched
    /// from `origin`, where a read fetches them again once the budget dropped them.
    pub fn adopt_fetched(&self, key: &AreaKey, bytes: &[u8], origin: &str) -> io::Result<()> {
        self.adopt_bytes(key, bytes, Retention::Fetchable, &[])?;
        let _commit = self.commit.lock_recover();
        self.commit_write(&Write::Origin(*key, Cow::Borrowed(origin)))
            .map(drop)
    }

    /// Where the bytes of a [`Retention::Fetchable`] entry are fetched from.
    pub fn origin(&self, key: &AreaKey) -> Option<String> {
        let said = self
            .overlay
            .read_recover()
            .find(|layer| layer.origins.get(key).cloned());
        if let Some(origin) = said {
            return origin;
        }
        let txn = self.database().ok()?.begin_read().ok()?;
        let table = txn.open_table(ORIGINS).ok()?;
        table
            .get(*key)
            .ok()?
            .map(|origin| origin.value().to_owned())
    }

    /// Drops the bytes of a [`Retention::Fetchable`] entry and keeps the entry, its size and its origin:
    /// reading it again fetches them.
    pub fn drop_bytes(&self, key: &AreaKey) -> io::Result<()> {
        let (size, packed) = {
            let mut state = self.lock();
            let generation = state.next_generation();
            let Some(entry) = state.entries.get_mut(key) else {
                return Ok(());
            };
            entry.resident = RangeSet::new();
            entry.durable = RangeSet::new();
            entry.unsynced = 0;
            entry.generation = generation;
            let size = entry.size;
            let packed = entry.packed.take();
            state.handles.remove(key);
            drop(state);
            (size, packed)
        };
        self.note_presence(key, false);
        // A sparse file of the entry's size: its blocks are freed, and the entry still loads after a
        // restart. A packed entry's bytes go from its pack, and the file is its own.
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(self.path_of(key))?;
        file.set_len(size)?;
        if let Some(at) = packed {
            {
                let _commit = self.commit.lock_recover();
                self.commit_write(&Write::Packed(*key, None))?;
            }
            self.lock().release(at, size);
        }
        self.persist(key)
    }

    pub fn remove(&self, key: &AreaKey) -> io::Result<()> {
        let (packed, existed) = {
            let mut state = self.lock();
            let entry = state.entries.remove(key);
            let existed = entry.is_some();
            if let Some(digest) = entry.as_ref().and_then(|entry| entry.digest)
                && state.digests.get(&digest) == Some(key)
            {
                state.digests.remove(&digest);
            }
            state.handles.remove(key);
            drop(state);
            (
                entry.and_then(|entry| Some((entry.packed?, entry.size))),
                existed,
            )
        };
        if existed {
            self.note_presence(key, false);
        }
        let Some((at, size)) = packed else {
            let _ = std::fs::remove_file(self.path_of(key));
            return self.unpersist(key);
        };
        // A packed entry's bytes stay in its pack, which the others in it keep; it goes once
        // none is left, after a barrier made this removal durable.
        let unpersisted = self.unpersist(key);
        self.lock().release(at, size);
        unpersisted
    }

    /// Drops cached entries until their resident bytes fit the budget: first those an always-on device
    /// holds, outside the [working set](WORKING_SET_ENTRIES), then the rest, least recently used first
    /// within each. A [`Retention::Fetchable`] entry loses only its bytes. `keep` are never dropped.
    /// Returns the bytes freed.
    pub fn evict_to_budget(&self, keep: &[AreaKey]) -> u64 {
        let mut uses: Vec<u64> = {
            let state = self.lock();
            if Self::cached_bytes(&state) <= self.budget() {
                return 0;
            }
            state
                .entries
                .values()
                .filter(|e| e.retention.evictable() && !e.resident.is_empty())
                .map(|e| e.last_use)
                .collect()
        };
        uses.sort_unstable_by(|a, b| b.cmp(a));
        let working_set_since = uses
            .get(WORKING_SET_ENTRIES.saturating_sub(1))
            .copied()
            .unwrap_or(0);
        // Asked outside the area's lock: the answer may take other locks.
        let held = self.held_elsewhere.read_recover().clone();
        let held_elsewhere = held.map(|held| held()).unwrap_or_default();
        let mut freed = 0_u64;
        loop {
            let victim = {
                let state = self.lock();
                if Self::cached_bytes(&state) <= self.budget() {
                    return freed;
                }
                state
                    .entries
                    .iter()
                    .filter(|(key, e)| {
                        e.retention.evictable() && !e.resident.is_empty() && !keep.contains(key)
                    })
                    .min_by_key(|(key, e)| {
                        let give_up_first =
                            e.last_use < working_set_since && held_elsewhere.contains(*key);
                        (!give_up_first, e.last_use)
                    })
                    .map(|(key, e)| (*key, e.resident.total(), e.retention))
            };
            let Some((key, bytes, retention)) = victim else {
                return freed;
            };
            let dropped = if retention == Retention::Fetchable {
                self.drop_bytes(&key)
            } else {
                self.remove(&key)
            };
            if dropped.is_err() {
                return freed;
            }
            freed = freed.saturating_add(bytes);
        }
    }

    fn persist(&self, key: &AreaKey) -> io::Result<()> {
        // Ranges not synced yet stay out of the record.
        let stored = self
            .lock()
            .entries
            .get(key)
            .map(|entry| entry.stored_with(&entry.durable));
        match stored {
            Some(stored) => self.persist_stored(key, &stored),
            None => Ok(()),
        }
    }

    fn persist_stored(&self, key: &AreaKey, stored: &Stored) -> io::Result<()> {
        let _commit = self.commit.lock_recover();
        if !self.lock().entries.contains_key(key) {
            return Ok(());
        }
        let bytes = postcard::to_allocvec(stored).map_err(db_error)?;
        self.commit_write(&Write::Entries(vec![(*key, Cow::Owned(bytes))]))
            .map(drop)
    }

    fn unpersist(&self, key: &AreaKey) -> io::Result<()> {
        let _commit = self.commit.lock_recover();
        self.commit_write(&Write::Unpersist(*key)).map(drop)
    }

    /// Syncs and records every entry's residency and last use, so progress and eviction order survive a
    /// restart.
    pub fn flush(&self) -> io::Result<()> {
        // Bytes a window left to its barrier are made durable here too, so a store that stops
        // before the next barrier still holds everything it accepted.
        let _ = self.sync_written()?;
        let unsynced: Vec<AreaKey> = self
            .lock()
            .entries
            .iter()
            .filter(|(_, e)| e.unsynced > 0)
            .map(|(key, _)| *key)
            .collect();
        let stored_before_sync: Vec<(AreaKey, Stored)> = {
            let mut state = self.lock();
            state
                .entries
                .iter_mut()
                .map(|(key, e)| {
                    e.unsynced = 0;
                    (*key, e.stored())
                })
                .collect()
        };
        for key in &unsynced {
            if let Ok((file, _)) = self.backing(key) {
                self.sync(&file)?;
            }
        }
        {
            let mut state = self.lock();
            for (key, stored) in &stored_before_sync {
                if let Some(entry) = state.entries.get_mut(key) {
                    entry.durable = range_set(&stored.resident);
                }
            }
        }
        let dead = self.take_dead_packs();
        let _commit = self.commit.lock_recover();
        let mut states = Vec::with_capacity(stored_before_sync.len());
        for (key, stored) in stored_before_sync {
            let bytes = postcard::to_allocvec(&stored).map_err(db_error)?;
            states.push((key, Cow::Owned(bytes)));
        }
        let flushed = self
            .commit_at(&Write::Entries(states), true, false)
            .and_then(|_| self.checkpoint_all());
        if flushed.is_err() {
            self.lock().dead_packs.extend(dead);
            return flushed;
        }
        self.remove_dead_packs(dead);
        Ok(())
    }
}

impl Drop for FileArea {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

fn parse_hex(name: &str) -> Option<AreaKey> {
    let mut key = [0_u8; 32];
    hex::decode_to_slice(name, &mut key).ok()?;
    Some(key)
}

/// The index database's file under an area's directory.
const INDEX_FILE: &str = "area.redb";

fn data_dir(dir: &Path) -> PathBuf {
    dir.join("data")
}

/// `key`'s whole file from the area under `dir`, read without opening the area: for another process
/// that must not take the area's database lock. `Ok(None)` when there is no regular file for `key` or
/// it is longer than `max_bytes`.
///
/// The bytes are neither verified nor known to be wholly resident (missing ranges of a sparse entry
/// read as zeros): the caller checks them against a hash it trusts.
pub fn read_entry_unlocked(
    dir: &Path,
    key: &AreaKey,
    max_bytes: u64,
) -> io::Result<Option<Vec<u8>>> {
    use tilo_files::native::FileStamp;
    let path = data_dir(dir).join(hex::encode(key));
    let listed = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !listed.is_file() || listed.len() > max_bytes {
        return Ok(None);
    }
    let Some(stamp) = FileStamp::of(&path)? else {
        return Ok(None);
    };
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    // The file read must be the one inspected: an entry replaced in between is simply not read this
    // time.
    let opened = file.metadata()?;
    if FileStamp::of_file(&file)? != stamp || opened.len() > max_bytes {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(usize::try_from(opened.len()).unwrap_or(0));
    file.take(max_bytes).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

pub fn hash_file(path: &Path) -> io::Result<[u8; 32]> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(File::open(path)?)?;
    Ok(*hasher.finalize().as_bytes())
}

#[cfg(target_os = "linux")]
fn reflink(source: &File, target: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;
    /// `_IOW(0x94, 9, int)`, typed as each C library takes ioctl's request.
    const FICLONE: libc::Ioctl = 0x4004_9409;
    // SAFETY: both descriptors are open files; FICLONE takes the source fd
    // as its argument and touches no memory of ours.
    let rc = unsafe { libc::ioctl(target.as_raw_fd(), FICLONE, source.as_raw_fd()) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
fn reflink(_source: &File, _target: &File) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no reflinks here",
    ))
}

/// Makes `target` hold the first `len` bytes of `source`, sharing extents where the filesystem can.
fn clone_or_copy(source: &File, target: &File, len: u64) -> io::Result<()> {
    if source.metadata()?.len() == len && reflink(source, target).is_ok() {
        return Ok(());
    }
    target.set_len(0)?;
    copy_range(source, 0, target, 0, len)?;
    target.set_len(len)
}

/// Copies `len` bytes from `source` at `from` to `dest` at `to`; the kernel clones shared extents
/// where it can (`copy_file_range`).
pub fn copy_range(source: &File, from: u64, dest: &File, to: u64, len: u64) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd as _;
        let (mut off_in, mut off_out) = (
            libc::loff_t::try_from(from).map_err(io::Error::other)?,
            libc::loff_t::try_from(to).map_err(io::Error::other)?,
        );
        let mut left = len;
        let mut kernel = true;
        while left > 0 && kernel {
            let step = usize::try_from(left).unwrap_or(usize::MAX).min(1 << 30);
            // SAFETY: both descriptors are open; the offsets are ours and
            // the kernel updates them.
            let n = unsafe {
                libc::copy_file_range(
                    source.as_raw_fd(),
                    &raw mut off_in,
                    dest.as_raw_fd(),
                    &raw mut off_out,
                    step,
                    0,
                )
            };
            match usize::try_from(n) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "source is shorter than the range",
                    ));
                }
                Ok(n) => left = left.saturating_sub(n as u64),
                Err(_) => {
                    let error = io::Error::last_os_error();
                    match error.raw_os_error() {
                        Some(libc::EINTR) => {}
                        Some(libc::EXDEV | libc::EINVAL | libc::EOPNOTSUPP | libc::ENOSYS) => {
                            kernel = false;
                        }
                        _ => return Err(error),
                    }
                }
            }
        }
        if left == 0 {
            return Ok(());
        }
        let done = len.saturating_sub(left);
        copy_buffered(
            source,
            from.saturating_add(done),
            dest,
            to.saturating_add(done),
            left,
        )
    }
    #[cfg(not(target_os = "linux"))]
    copy_buffered(source, from, dest, to, len)
}

fn copy_buffered(source: &File, from: u64, dest: &File, to: u64, len: u64) -> io::Result<()> {
    let mut buffer = vec![0_u8; COPY_BUFFER];
    let mut done = 0_u64;
    while done < len {
        let want = usize::try_from(len.saturating_sub(done))
            .unwrap_or(usize::MAX)
            .min(buffer.len());
        let chunk = buffer.get_mut(..want).unwrap_or_default();
        source.read_exact_at(chunk, from.saturating_add(done))?;
        dest.write_all_at(chunk, to.saturating_add(done))?;
        done = done.saturating_add(want as u64);
    }
    Ok(())
}

#[cfg(test)]
#[allow(
    clippy::single_range_in_vec_init,
    reason = "test fixtures record one range at a time"
)]
pub(crate) mod tests {
    use super::*;

    fn key(n: u8) -> AreaKey {
        [n; 32]
    }

    /// What a process killed now leaves on disk: the area's files as they are while it is open.
    fn left_by_a_kill(from: &Path, to: &Path) {
        copy_area(from, to, |_| None);
    }

    /// What a power cut now leaves on disk: each log, pack and entry file as long as it was when
    /// last flushed, and the index database as its last commit, which waits for the disk, left it.
    pub(crate) fn left_by_a_power_cut(from: &Path, to: &Path) {
        copy_area(from, to, |path| {
            (path.file_name() != Some(INDEX_FILE.as_ref())).then(|| power::left_of(path))
        });
    }

    /// Copy the area at `from` to `to`, each file cut to the length `keep` answers, if any.
    fn copy_area(from: &Path, to: &Path, keep: impl Fn(&Path) -> Option<u64> + Copy) {
        std::fs::create_dir_all(to).unwrap();
        for file in std::fs::read_dir(from).unwrap() {
            let file = file.unwrap();
            let path = file.path();
            if file.file_type().unwrap().is_dir() {
                copy_area(&path, &to.join(file.file_name()), keep);
                continue;
            }
            let mut bytes = std::fs::read(&path).unwrap();
            if let Some(len) = keep(&path) {
                bytes.truncate(usize::try_from(len).unwrap());
            }
            std::fs::write(to.join(file.file_name()), bytes).unwrap();
        }
    }

    /// Every pack location the index and the log of the area at `image` name lies within what
    /// that pack holds there.
    fn every_record_names_bytes_on_disk(image: &Path) {
        fn apply(
            write: &Write<'_>,
            packed: &mut HashMap<AreaKey, (u64, u64)>,
            sizes: &mut HashMap<AreaKey, u64>,
        ) {
            match write {
                Write::Packed(key, Some(at)) => drop(packed.insert(*key, *at)),
                Write::Packed(key, None) => drop(packed.remove(key)),
                Write::Unpersist(key) => {
                    packed.remove(key);
                    sizes.remove(key);
                }
                Write::Entries(list) => {
                    for (key, state) in list {
                        let stored = postcard::from_bytes::<Stored>(state).unwrap();
                        sizes.insert(*key, stored.size);
                    }
                }
                Write::Batch(writes) => {
                    for write in writes {
                        apply(write, packed, sizes);
                    }
                }
                _ => {}
            }
        }
        let mut packed = HashMap::new();
        let mut sizes = HashMap::new();
        {
            let db = Database::open(image.join(INDEX_FILE)).unwrap();
            let txn = db.begin_read().unwrap();
            for row in txn.open_table(PACKED).unwrap().iter().unwrap() {
                let (key, at) = row.unwrap();
                packed.insert(key.value(), at.value());
            }
            for row in txn.open_table(ENTRIES).unwrap().iter().unwrap() {
                let (key, state) = row.unwrap();
                let stored = postcard::from_bytes::<Stored>(state.value()).unwrap();
                sizes.insert(key.value(), stored.size);
            }
        }
        for logged in CommitLog::open(image).unwrap().read().unwrap() {
            apply(&logged.write, &mut packed, &mut sizes);
        }
        let mut missing = 0_usize;
        for (key, (pack, base)) in &packed {
            let held = std::fs::metadata(image.join("packs").join(format!("{pack:016x}")))
                .map_or(0, |meta| meta.len());
            if base.saturating_add(sizes[key]) > held {
                missing = missing.saturating_add(1);
            }
        }
        assert_eq!(
            missing,
            0,
            "of {} packed records on disk, {missing} name bytes the disk does not hold",
            packed.len()
        );
    }

    /// A version closed while a barrier syncs is left to the next one: a power cut once the
    /// barrier returned keeps every version closed before it, and no record of one whose bytes
    /// it did not sync.
    #[test]
    fn a_power_cut_after_a_barrier_keeps_its_versions_and_no_record_without_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = Arc::new(FileArea::open(&live, u64::MAX).unwrap());
        area.set_sync_writes(false);
        let versions = versions(200);
        let (before, during) = versions.split_at(100);
        for version in before {
            adopt_version(&area, version);
        }
        // The barrier is held once it synced the data it took and before it syncs the log, and
        // the rest close meanwhile.
        let hold = crate::sync_hold::Hold::at("area.sync_log");
        std::thread::scope(|scope| {
            let barrier = scope.spawn(|| hold.run(|| area.sync_written()));
            let seen = hold.next();
            for version in during {
                adopt_version(&area, version);
            }
            hold.release();
            assert_eq!(
                seen,
                Some(crate::sync_hold::Seen::Held),
                "the barrier is held"
            );
            assert!(barrier.join().unwrap().unwrap());
        });
        let cut = dir.path().join("cut");
        left_by_a_power_cut(&live, &cut);
        every_record_names_bytes_on_disk(&cut);
        reads_back(&FileArea::open(&cut, u64::MAX).unwrap(), before);
    }

    /// A barrier with no entry file to sync ([`FileArea::sync_db`]) syncs the packs a window
    /// appended to before the log naming them.
    #[test]
    fn a_power_cut_after_sync_db_keeps_its_versions() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        let versions = versions(100);
        for version in &versions {
            adopt_version(&area, version);
        }
        area.sync_db().unwrap();
        let cut = dir.path().join("cut");
        left_by_a_power_cut(&live, &cut);
        every_record_names_bytes_on_disk(&cut);
        reads_back(&FileArea::open(&cut, u64::MAX).unwrap(), &versions);
    }

    /// A barrier that failed is final for the area: after a failed `fsync` the disk may have
    /// dropped the bytes and count their pages clean, so a barrier after it that succeeds would
    /// make durable a record naming bytes that are gone. The failure here is the directory that
    /// names a window's entry files, gone while the barrier syncs it; once it is back, a barrier
    /// could succeed again, and must not, nor may a write after it be answered as kept.
    #[test]
    fn a_failed_barrier_fails_every_barrier_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        // Bigger than a pack takes: the version is a file of its own, which the barrier syncs
        // and then the directory naming it.
        let big = |n: u8| {
            let bytes = vec![n; usize::try_from(PACKED_MAX).unwrap() + 1];
            (*blake3::hash(&bytes).as_bytes(), bytes)
        };
        adopt_version(&area, &big(1));
        let data = data_dir(&live);
        let away = dir.path().join("away");
        std::fs::rename(&data, &away).unwrap();
        assert!(
            area.sync_written().is_err(),
            "a barrier synced a directory that is gone"
        );
        std::fs::rename(&away, &data).unwrap();
        assert!(
            area.sync_written().is_err(),
            "a barrier after a failed one answered its bytes as on the disk"
        );
        let (key, bytes) = big(2);
        let chunk = *blake3::hash(&bytes).as_bytes();
        let len = u32::try_from(bytes.len()).unwrap();
        assert!(
            area.adopt_version_bytes(
                &key,
                &bytes,
                Retention::LocalOnly,
                &[(chunk, 0, len)],
                Some(b"a manifest"),
            )
            .is_err(),
            "a write after a failed barrier was accepted"
        );
        assert!(
            area.sync_written().is_err() && area.sync_db().is_err(),
            "a write after a failed barrier was answered as on the disk"
        );
    }

    /// An area opened after a kill writes its log into the database: the bytes the log names,
    /// which the killed process left unsynced, are synced first.
    #[test]
    fn opening_after_a_kill_syncs_the_bytes_before_the_database_names_them() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        let versions = versions(100);
        for version in &versions {
            adopt_version(&area, version);
        }
        let killed = dir.path().join("killed");
        left_by_a_kill(&live, &killed);
        let reopened = FileArea::open(&killed, u64::MAX).unwrap();
        let cut = dir.path().join("cut");
        left_by_a_power_cut(&killed, &cut);
        drop(reopened);
        every_record_names_bytes_on_disk(&cut);
        reads_back(&FileArea::open(&cut, u64::MAX).unwrap(), &versions);
    }

    /// A writer far ahead of the barrier checkpoints the log itself: the database it writes
    /// names only bytes on the disk.
    #[test]
    fn a_checkpoint_a_writer_makes_names_only_synced_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        // Versions with large manifests, so a few hundred fill the log.
        let manifest = vec![7_u8; 64 * 1024];
        let mut n = 0_u64;
        while area.checkpointed.load(Ordering::Acquire) == 0 {
            n = n.saturating_add(1);
            assert!(n < CHECKPOINT_FRAMES, "no writer checkpointed the log");
            let bytes = [n.to_le_bytes(); 4].concat();
            let key = *blake3::hash(&bytes).as_bytes();
            let chunk = (*blake3::hash(&bytes).as_bytes(), 0, 32);
            area.adopt_version_bytes(
                &key,
                &bytes,
                Retention::LocalOnly,
                &[chunk],
                Some(&manifest),
            )
            .unwrap();
        }
        let cut = dir.path().join("cut");
        left_by_a_power_cut(&live, &cut);
        every_record_names_bytes_on_disk(&cut);
    }

    /// Zero `len` bytes of the file at `path` from `at`, inside its length: a page the disk
    /// never got although the file's length did.
    fn zero(path: &Path, at: u64, len: u64) {
        let file = OpenOptions::new().write(true).open(path).unwrap();
        assert!(
            at.saturating_add(len) <= file.metadata().unwrap().len(),
            "inside what survived"
        );
        file.write_all_at(&vec![0; usize::try_from(len).unwrap()], at)
            .unwrap();
    }

    /// A power cut can keep a record the log took after a barrier's seal and lose the page of
    /// the pack it names, the pack keeping its length: opening finds those bytes are not the
    /// version's, drops it as it drops one whose pack is too short, and no read returns the
    /// zeros. It hashes only what no barrier synced.
    #[test]
    fn a_tail_naming_zeroed_bytes_drops_its_versions_and_no_read_returns_them() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        let mut all = versions(150);
        // A version too large for a pack, in an entry file of its own.
        let mut large = vec![0_u8; 2 * 1024 * 1024];
        blake3::Hasher::new()
            .update(b"large")
            .finalize_xof()
            .fill(&mut large);
        all.push((*blake3::hash(&large).as_bytes(), large));
        let (synced, tail) = all.split_at(100);
        for version in synced {
            adopt_version(&area, version);
        }
        assert!(area.sync_written().unwrap());
        for version in tail {
            adopt_version(&area, version);
        }
        let (packed, own) = (&tail[7], &tail[tail.len() - 1]);
        let pack = area.lock().entries[&packed.0].packed.unwrap();
        assert!(area.lock().entries[&own.0].packed.is_none());
        let cut = dir.path().join("cut");
        left_by_a_kill(&live, &cut);
        zero(
            &cut.join("packs").join(format!("{:016x}", pack.pack)),
            pack.base,
            packed.1.len() as u64,
        );
        zero(&data_dir(&cut).join(hex::encode(own.0)), 4096, 8192);

        let opened = FileArea::open(&cut, u64::MAX).unwrap();
        assert_eq!(
            opened.tail_hashed,
            tail.iter()
                .map(|(_, bytes)| bytes.len() as u64)
                .sum::<u64>(),
            "opening hashes the versions no barrier synced, and only those"
        );
        let survivors: Vec<_> = tail
            .iter()
            .filter(|(key, _)| *key != packed.0 && *key != own.0)
            .cloned()
            .collect();
        reads_back(&opened, synced);
        reads_back(&opened, &survivors);
        for (key, bytes) in [packed, own] {
            let len = bytes.len() as u64;
            assert!(opened.entry(key).is_none(), "the version is dropped");
            assert!(opened.read_at(key, 0, len).is_err());
            assert_eq!(opened.read_version(key, len, 0..len), None);
            assert!(opened.backing(key).is_err());
            assert_eq!(opened.find_chunk(blake3::hash(bytes).as_bytes()), None);
        }
        drop(opened);
        let again = FileArea::open(&cut, u64::MAX).unwrap();
        assert!(again.entry(&packed.0).is_none(), "the drop is durable");
        assert!(again.entry(&own.0).is_none());
        reads_back(&again, &survivors);
    }

    /// A barrier marks what it synced: opening after a kill that followed it hashes nothing,
    /// and neither does opening after a clean close.
    #[test]
    fn opening_hashes_nothing_a_barrier_synced() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        let versions = versions(100);
        for version in &versions {
            adopt_version(&area, version);
        }
        assert!(area.sync_written().unwrap());
        let killed = dir.path().join("killed");
        left_by_a_kill(&live, &killed);
        let opened = FileArea::open(&killed, u64::MAX).unwrap();
        assert_eq!(opened.tail_hashed, 0);
        reads_back(&opened, &versions);
        drop(area);
        let reopened = FileArea::open(&live, u64::MAX).unwrap();
        assert_eq!(reopened.tail_hashed, 0);
        reads_back(&reopened, &versions);
    }

    /// Versions as a copy of small files closes them: 1 KiB to about 60 KiB, each unlike the
    /// others, keyed apart from their one chunk.
    fn versions(count: usize) -> Vec<(AreaKey, Vec<u8>)> {
        (0..count)
            .map(|n| {
                let len = n.wrapping_mul(7919).checked_rem(60 * 1024).unwrap();
                let mut bytes = vec![0_u8; len.saturating_add(1024)];
                blake3::Hasher::new()
                    .update(&(n as u64).to_le_bytes())
                    .finalize_xof()
                    .fill(&mut bytes);
                let key = *blake3::hash(&[b"version".as_slice(), &bytes].concat()).as_bytes();
                (key, bytes)
            })
            .collect()
    }

    fn adopt_version(area: &FileArea, (key, bytes): &(AreaKey, Vec<u8>)) {
        let chunk = *blake3::hash(bytes).as_bytes();
        let len = u32::try_from(bytes.len()).unwrap();
        area.adopt_version_bytes(
            key,
            bytes,
            Retention::LocalOnly,
            &[(chunk, 0, len)],
            Some(b"a manifest"),
        )
        .unwrap();
    }

    /// Every version reads back whole, and its chunk is found in it and hashes to its name.
    fn reads_back(area: &FileArea, versions: &[(AreaKey, Vec<u8>)]) {
        for (key, bytes) in versions {
            assert_eq!(&area.read_at(key, 0, bytes.len() as u64).unwrap(), bytes);
            let len = bytes.len() as u64;
            assert_eq!(
                area.read_version(key, len, 1..len).as_deref(),
                bytes.get(1..),
                "a range of the version reads from where its bytes are"
            );
            assert_eq!(
                area.read_version(key, len.saturating_add(1), 0..len),
                None,
                "an entry of another size is not the version"
            );
            let chunk = blake3::hash(bytes);
            let at = area.find_chunk(chunk.as_bytes()).unwrap();
            assert_eq!(at.key, *key);
            let (file, base) = area.backing(&at.key).unwrap();
            let mut read = vec![0; at.len as usize];
            file.read_exact_at(&mut read, base.saturating_add(at.offset))
                .unwrap();
            assert_eq!(
                blake3::hash(&read),
                chunk,
                "the chunk is served from where it is"
            );
        }
    }

    fn files_in(dir: &Path) -> Vec<(String, u64)> {
        let mut files: Vec<(String, u64)> = std::fs::read_dir(dir)
            .unwrap()
            .map(|file| {
                let file = file.unwrap();
                let len = file.metadata().unwrap().len();
                (file.file_name().into_string().unwrap(), len)
            })
            .collect();
        files.sort();
        files
    }

    /// A copy's versions are appended to a pack, not a file each, and a process killed before
    /// any checkpoint or barrier keeps every one of them, beside an entry in a file of its own
    /// as every version was stored before packs.
    #[test]
    fn packed_versions_outlive_a_kill_beside_entries_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        area.adopt_bytes(
            &key(1),
            &[3; 5000],
            Retention::LocalOnly,
            &[(*blake3::hash(&[3; 5000]).as_bytes(), 0, 5000)],
        )
        .unwrap();
        let versions = versions(1000);
        for version in &versions {
            adopt_version(&area, version);
        }
        assert!(
            area.has_unsynced_data(),
            "the window leaves its pack to the barrier"
        );
        assert_eq!(
            files_in(&data_dir(&live)).len(),
            1,
            "only the entry of its own has a file"
        );
        let packs = files_in(&live.join("packs"));
        let bytes: u64 = versions.iter().map(|(_, b)| b.len() as u64).sum();
        assert_eq!(
            packs.iter().map(|(_, len)| len).sum::<u64>(),
            bytes,
            "{} packs hold the versions, nothing beside them",
            packs.len()
        );
        assert!(
            std::fs::metadata(live.join("area.log")).unwrap().len() > 0,
            "no checkpoint ran: the log holds the versions' records"
        );

        let killed = dir.path().join("killed");
        left_by_a_kill(&live, &killed);
        let reopened = FileArea::open(&killed, u64::MAX).unwrap();
        reads_back(&reopened, &versions);
        assert_eq!(reopened.read_at(&key(1), 0, 5000).unwrap(), vec![3; 5000]);
        assert_eq!(
            reopened
                .find_chunk(blake3::hash(&[3; 5000]).as_bytes())
                .unwrap()
                .key,
            key(1)
        );

        assert!(area.sync_written().unwrap());
        assert!(!area.has_unsynced_data(), "the barrier synced the pack");
        reads_back(&area, &versions);
    }

    /// Half a pack's versions removed, the pack is compacted: the rest are copied into a new
    /// pack and read the same, and the old pack goes at the next barrier.
    #[test]
    fn a_pack_half_removed_is_compacted_and_its_versions_still_read() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        let versions = versions(1000);
        for version in &versions {
            adopt_version(&area, version);
        }
        area.sync_written().unwrap();
        let (kept, gone): (Vec<_>, Vec<_>) = versions
            .iter()
            .cloned()
            .enumerate()
            .partition(|(n, _)| n % 2 == 0);
        let kept: Vec<_> = kept.into_iter().map(|(_, version)| version).collect();
        for (_, (key, _)) in &gone {
            area.remove(key).unwrap();
        }
        reads_back(&area, &kept);
        let before = files_in(&live.join("packs"));
        assert_eq!(area.compact_packs().unwrap(), kept.len());
        reads_back(&area, &kept);
        area.sync_db().unwrap();
        let after = files_in(&live.join("packs"));
        assert!(
            before.iter().all(|pack| !after.contains(pack)),
            "the compacted pack went at the barrier: {before:?} then {after:?}"
        );
        assert_eq!(
            after.iter().map(|(_, len)| len).sum::<u64>(),
            kept.iter().map(|(_, b)| b.len() as u64).sum::<u64>(),
            "the packs hold what is live"
        );
        for (_, (key, _)) in &gone {
            assert!(area.entry(key).is_none());
        }

        drop(area);
        let reopened = FileArea::open(&live, u64::MAX).unwrap();
        reads_back(&reopened, &kept);
        for (_, (key, _)) in &gone {
            assert!(reopened.entry(key).is_none());
        }
    }

    /// The budget takes cached versions out of a pack one by one: the versions beside them stay
    /// readable, a pinned one stays, and a fetchable one keeps its entry without its bytes.
    #[test]
    fn evicting_versions_from_a_pack_keeps_the_others_in_it_readable() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        let versions = versions(100);
        for version in &versions {
            adopt_version(&area, version);
        }
        let cached: Vec<_> = versions.iter().step_by(2).cloned().collect();
        let kept: Vec<_> = versions.iter().skip(1).step_by(2).cloned().collect();
        for (key, _) in &cached {
            area.set_retention(key, Retention::Cached).unwrap();
        }
        let (pinned, fetchable) = (&cached[0], &cached[1]);
        area.keep_offline(&pinned.0, true).unwrap();
        area.set_retention(&fetchable.0, Retention::Fetchable)
            .unwrap();
        area.set_budget(0);
        let evicted: u64 = cached[1..].iter().map(|(_, b)| b.len() as u64).sum();
        assert_eq!(area.evict_to_budget(&[]), evicted);
        for (key, _) in &cached[2..] {
            assert!(area.entry(key).is_none());
        }
        let entry = area.entry(&fetchable.0).unwrap();
        assert_eq!((entry.resident, entry.size), (0, fetchable.1.len() as u64));
        reads_back(&area, &kept);
        reads_back(&area, std::slice::from_ref(pinned));
        area.sync_written().unwrap();
        area.sync_db().unwrap();
        assert_eq!(
            files_in(&live.join("packs")).len(),
            1,
            "the pack stays while versions are live in it"
        );

        drop(area);
        let reopened = FileArea::open(&live, u64::MAX).unwrap();
        reads_back(&reopened, &kept);
        reads_back(&reopened, std::slice::from_ref(pinned));
        assert_eq!(
            reopened.entry(&pinned.0).unwrap().retention,
            Retention::Pinned
        );
        assert_eq!(reopened.entry(&fetchable.0).unwrap().resident, 0);
        for (key, _) in &cached[2..] {
            assert!(reopened.entry(key).is_none());
        }
    }

    /// A read of the index asked what is held that fails says so: the count says it could not be
    /// taken rather than answer 0.
    #[test]
    fn a_failed_index_read_says_the_count_could_not_be_taken() {
        let dir = tempfile::tempdir().unwrap();
        let area = FileArea::open(dir.path(), u64::MAX).unwrap();
        assert!(!area.hold_read_failed());
        area.close();
        assert!(
            !area.has_inline(&key(1)),
            "a closed area holds nothing it can say"
        );
        assert!(
            area.hold_read_failed(),
            "the failed read is what the count says it could not take"
        );
    }

    #[test]
    fn a_commit_that_does_not_wait_for_the_disk_outlives_a_kill() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        area.put_inline([(key(1), Bytes::from_static(b"a closed file"))])
            .unwrap();
        area.set_reference("media/one", &key(1)).unwrap();
        area.adopt_bytes(
            &key(2),
            &[9; 4096],
            Retention::LocalOnly,
            &[(*blake3::hash(&[9; 4096]).as_bytes(), 0, 4096)],
        )
        .unwrap();
        assert!(area.has_unsynced());

        let killed = dir.path().join("killed");
        left_by_a_kill(&live, &killed);
        let reopened = FileArea::open(&killed, u64::MAX).unwrap();
        assert_eq!(reopened.get_inline(&key(1)).unwrap(), b"a closed file");
        assert_eq!(reopened.reference("media/one"), Some(key(1)));
        assert!(reopened.entry(&key(2)).unwrap().complete());
        assert_eq!(
            reopened
                .find_chunk(blake3::hash(&[9; 4096]).as_bytes())
                .unwrap()
                .key,
            key(2)
        );
        assert!(
            !reopened.has_unsynced(),
            "opening applies the log and empties it"
        );

        // The database alone does not hold those commits: the log is what keeps them.
        let without_log = dir.path().join("without-log");
        left_by_a_kill(&live, &without_log);
        std::fs::remove_file(without_log.join("area.log")).unwrap();
        let reopened = FileArea::open(&without_log, u64::MAX).unwrap();
        assert!(reopened.get_inline(&key(1)).is_none());

        area.sync_db().unwrap();
        assert!(!area.has_unsynced(), "a sync flushes the log");
        // A checkpoint writes what the log held into the database, and the log goes.
        area.flush().unwrap();
        assert_eq!(std::fs::metadata(live.join("area.log")).unwrap().len(), 0);
        let checkpointed = dir.path().join("checkpointed");
        left_by_a_kill(&live, &checkpointed);
        std::fs::remove_file(checkpointed.join("area.log")).unwrap();
        let reopened = FileArea::open(&checkpointed, u64::MAX).unwrap();
        assert_eq!(reopened.get_inline(&key(1)).unwrap(), b"a closed file");
        assert_eq!(
            reopened
                .find_chunk(blake3::hash(&[9; 4096]).as_bytes())
                .unwrap()
                .key,
            key(2)
        );
    }

    /// A store's commits go on while a checkpoint writes the log into the database, and every
    /// read answers the same before, during and after it, removals included.
    #[test]
    fn a_checkpoint_keeps_what_every_read_answers() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.set_sync_writes(false);
        area.put_inline([(key(1), Bytes::from_static(b"kept"))])
            .unwrap();
        area.put_inline([(key(2), Bytes::from_static(b"let go"))])
            .unwrap();
        area.adopt_bytes(
            &key(3),
            &[1; 4096],
            Retention::LocalOnly,
            &[([4; 32], 0, 4096)],
        )
        .unwrap();
        area.flush().unwrap();
        // After the checkpoint: a removal, an entry replaced with other chunks, and enough
        // written that the window's barrier checkpoints again.
        assert!(area.remove_inline(&key(2)).unwrap());
        assert!(!area.remove_inline(&key(2)).unwrap(), "it was gone already");
        area.remove(&key(3)).unwrap();
        area.adopt_bytes(
            &key(3),
            &[2; 4096],
            Retention::LocalOnly,
            &[([5; 32], 0, 4096)],
        )
        .unwrap();
        let large: Vec<(AreaKey, Bytes)> = (10..50)
            .map(|n| (key(n), Bytes::from(vec![n; 1024 * 1024])))
            .collect();
        area.put_inline(large).unwrap();
        let reads = |area: &FileArea| {
            assert_eq!(area.get_inline(&key(1)).unwrap(), b"kept");
            assert!(area.get_inline(&key(2)).is_none());
            assert!(!area.inline_keys().contains(&key(2)));
            assert!(area.inline_keys().contains(&key(49)));
            assert!(
                area.find_chunk(&[4; 32]).is_none(),
                "the old chunk went with its entry"
            );
            assert_eq!(area.find_chunk(&[5; 32]).unwrap().key, key(3));
            assert!(area.chunk_hashes().contains(&[5; 32]));
            assert!(!area.chunk_hashes().contains(&[4; 32]));
        };
        reads(&area);
        area.sync_db().unwrap();
        assert!(
            std::fs::metadata(live.join("area.log")).unwrap().len() < CHECKPOINT_AT,
            "the barrier wrote the log into the database"
        );
        reads(&area);
        let killed = dir.path().join("killed");
        left_by_a_kill(&live, &killed);
        reads(&FileArea::open(&killed, u64::MAX).unwrap());
    }

    /// A store syncing on a window leaves a written entry file to the barrier, and the record
    /// names its bytes at once: a process killed before the barrier keeps them, a barrier makes
    /// them durable before the index.
    #[test]
    fn a_window_leaves_entry_bytes_to_the_barrier() {
        let dir = tempfile::tempdir().unwrap();
        let area = FileArea::open(dir.path(), u64::MAX).unwrap();
        area.set_sync_writes(false);
        area.adopt_bytes(
            &key(7),
            &[5; 8192],
            Retention::LocalOnly,
            &[([9; 32], 0, 8192)],
        )
        .unwrap();
        assert!(
            area.has_unsynced_data(),
            "the window leaves the file to the barrier"
        );
        assert!(
            area.entry(&key(7)).is_some_and(|entry| entry.complete()),
            "the record names the bytes the moment they are written"
        );
        assert_eq!(area.read_at(&key(7), 0, 4).unwrap(), [5; 4]);
        assert!(
            area.sync_written().unwrap(),
            "the barrier syncs them and makes the index durable"
        );
        assert!(
            !area.has_unsynced_data(),
            "nothing waits for the next barrier"
        );
    }

    /// A commit that waits for the disk is in the log, synced: the database is not written for
    /// it until a checkpoint.
    #[test]
    fn a_commit_that_waits_for_the_disk_is_synced_in_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let area = FileArea::open(&live, u64::MAX).unwrap();
        area.put_inline([(key(1), Bytes::from_static(b"synced"))])
            .unwrap();
        assert!(!area.has_unsynced());
        assert!(std::fs::metadata(live.join("area.log")).unwrap().len() > 0);
        let killed = dir.path().join("killed");
        left_by_a_kill(&live, &killed);
        let reopened = FileArea::open(&killed, u64::MAX).unwrap();
        assert_eq!(reopened.get_inline(&key(1)).unwrap(), b"synced");
    }

    #[test]
    fn inline_blobs_round_trip_and_survive_reopening() {
        let dir = tempfile::tempdir().unwrap();
        {
            let area = FileArea::open(dir.path(), u64::MAX).unwrap();
            area.put_inline([
                (key(1), Bytes::from_static(b"a manifest")),
                (key(2), Bytes::from(vec![7u8; 300_000])),
            ])
            .unwrap();
            assert_eq!(
                area.get_inline(&key(1)).unwrap(),
                b"a manifest".to_vec(),
                "inline bytes read back what was written"
            );
            assert!(area.has_inline(&key(2)));
            assert!(!area.has_inline(&key(3)));
            let keys = {
                let mut keys = area.inline_keys();
                keys.sort_unstable();
                keys
            };
            assert_eq!(keys, vec![key(1), key(2)]);
            assert!(
                area.entry(&key(1)).is_none(),
                "inline blobs are not file entries"
            );
            assert!(area.remove_inline(&key(1)).unwrap());
            assert!(!area.remove_inline(&key(1)).unwrap());
            area.flush().unwrap();
        }
        let area = FileArea::open(dir.path(), u64::MAX).unwrap();
        assert!(area.get_inline(&key(1)).is_none());
        assert_eq!(area.get_inline(&key(2)).unwrap().len(), 300_000);
    }

    #[test]
    fn whole_blobs_keep_their_outboard_and_are_listed_as_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let area = FileArea::open(dir.path(), u64::MAX).unwrap();
        let bytes: Vec<u8> = (0..70_000_u32).map(|n| (n % 251) as u8).collect();
        area.adopt_blob_bytes(&key(1), &bytes, b"outboard").unwrap();
        assert_eq!(area.get_inline(&key(1)), None);
        assert!(area.is_blob(&key(1)));
        assert_eq!(area.blob_keys(), vec![key(1)]);
        assert_eq!(area.read_at(&key(1), 4096, 16).unwrap(), bytes[4096..4112]);
        assert_eq!(area.outboard(&key(1)).unwrap(), b"outboard");
        assert_eq!(
            area.entry(&key(1)).unwrap(),
            EntryInfo {
                size: 70_000,
                resident: 70_000,
                retention: Retention::LocalOnly,
                kind: Kind::Blob,
            }
        );
        area.flush().unwrap();
        drop(area);

        let area = FileArea::open(dir.path(), u64::MAX).unwrap();
        assert!(area.is_blob(&key(1)));
        assert_eq!(area.outboard(&key(1)).unwrap(), b"outboard");
        area.remove(&key(1)).unwrap();
        assert!(
            area.outboard(&key(1)).is_none(),
            "removal drops the outboard"
        );
        assert!(area.blob_keys().is_empty());
    }

    #[test]
    fn ranges_fill_persist_and_resume_after_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let bytes: Vec<u8> = (0..100_u8).collect();
        {
            let area = FileArea::open(dir.path(), u64::MAX).unwrap();
            area.ensure(&key(1), 100, Retention::Cached, &[]).unwrap();
            assert_eq!(area.missing(&key(1), &(0..100)), vec![0..100]);
            area.write_at(&key(1), 10, &bytes[10..20]).unwrap();
            assert_eq!(
                area.missing(&key(1), &(0..30)),
                vec![0..30],
                "written but not recorded"
            );
            area.mark_resident(&key(1), &[10..20], true).unwrap();
            assert_eq!(area.missing(&key(1), &(0..30)), vec![0..10, 20..30]);
            assert!(area.read_at(&key(1), 5, 10).is_err());
            assert_eq!(area.read_at(&key(1), 12, 5).unwrap(), &bytes[12..17]);
        }
        let area = FileArea::open(dir.path(), u64::MAX).unwrap();
        assert_eq!(area.missing(&key(1), &(0..100)), vec![0..10, 20..100]);
        area.fill_from(&key(1), 100, 0, &mut &bytes[..], 100)
            .unwrap();
        assert!(area.entry(&key(1)).unwrap().complete());
        assert_eq!(
            area.residency(&key(1), 100, &(0..100)),
            Residency::Complete(area.path_of(&key(1)))
        );
    }

    #[test]
    fn the_budget_evicts_cached_entries_least_recently_used_first() {
        let dir = tempfile::tempdir().unwrap();
        let area = FileArea::open(dir.path(), 250).unwrap();
        let data = [7_u8; 100];
        area.adopt_bytes(&key(1), &data, Retention::Cached, &[])
            .unwrap();
        area.adopt_bytes(&key(2), &data, Retention::LocalOnly, &[])
            .unwrap();
        area.adopt_bytes(&key(3), &data, Retention::Pinned, &[])
            .unwrap();
        area.adopt_bytes(&key(4), &data, Retention::Cached, &[])
            .unwrap();
        area.touch(&key(1));
        area.fill_from(&key(5), 100, 0, &mut &data[..], 100)
            .unwrap();
        assert!(area.entry(&key(4)).is_none());
        for kept in [1, 2, 3, 5] {
            assert!(area.entry(&key(kept)).is_some(), "{kept}");
        }
        assert!(!area.path_of(&key(4)).exists());
        area.set_budget(0);
        area.evict_to_budget(&[key(5)]);
        assert!(area.entry(&key(1)).is_none());
        assert!(area.entry(&key(5)).is_some(), "kept while in use");
        assert!(area.entry(&key(2)).is_some() && area.entry(&key(3)).is_some());

        let dir = tempfile::tempdir().unwrap();
        let area = FileArea::open(dir.path(), 0).unwrap();
        area.put_inline([(key(1), Bytes::from(vec![1u8; 4096]))])
            .unwrap();
        area.adopt_bytes(&key(2), &[2u8; 4096], Retention::Cached, &[])
            .unwrap();
        assert_eq!(
            area.evict_to_budget(&[]),
            4096,
            "the cached entry goes, the inline blob stays"
        );
        assert!(area.entry(&key(2)).is_none());
        assert_eq!(area.get_inline(&key(1)).unwrap().len(), 4096);
    }

    tilo_test_env::scenario! {
        fn the_file_area_gives_up_bytes_in_order_and_finds_resident_chunks;

        phase the_budget_drops_a_fetchable_entrys_bytes_and_keeps_where_they_came_from;
        {
            let dir = tempfile::tempdir().unwrap();
            let origin = "https://example.org/catalogue.csv";
            let data = [9_u8; 100];
            {
                let area = FileArea::open(dir.path(), 250).unwrap();
                area.adopt_fetched(&key(1), &data, origin).unwrap();
                area.adopt_bytes(&key(2), &data, Retention::Cached, &[])
                    .unwrap();
                area.adopt_bytes(&key(3), &data, Retention::LocalOnly, &[])
                    .unwrap();
                area.touch(&key(2));
                area.adopt_bytes(&key(4), &data, Retention::Cached, &[])
                    .unwrap();
                assert_eq!(area.evict_to_budget(&[]), 100);
                let entry = area.entry(&key(1)).expect("the entry stays");
                assert_eq!(
                    (entry.retention, entry.size, entry.resident),
                    (Retention::Fetchable, 100, 0),
                    "only its bytes went"
                );
                assert_eq!(area.origin(&key(1)).as_deref(), Some(origin));
                assert!(area.entry(&key(2)).is_some() && area.entry(&key(4)).is_some());
                assert_eq!(area.missing(&key(1), &(0..100)), vec![0..100]);
            }
            let area = FileArea::open(dir.path(), u64::MAX).unwrap();
            assert_eq!(area.entry(&key(1)).map(|e| e.resident), Some(0));
            assert_eq!(area.origin(&key(1)).as_deref(), Some(origin));
            area.adopt_fetched(&key(1), &data, origin).unwrap();
            assert!(area.entry(&key(1)).unwrap().complete());
            assert_eq!(area.read_at(&key(1), 0, 100).unwrap(), data);
            area.remove(&key(1)).unwrap();
            assert_eq!(area.origin(&key(1)), None, "removed with its entry");
        }

        phase the_budget_gives_up_what_an_always_on_device_holds_first;
        {
            let dir = tempfile::tempdir().unwrap();
            let area = FileArea::open(dir.path(), u64::MAX).unwrap();
            let data = [7_u8; 100];
            let working_set: Vec<u8> = (10..10 + u8::try_from(WORKING_SET_ENTRIES).unwrap()).collect();
            for n in (1..=4).chain(working_set.iter().copied()) {
                area.adopt_bytes(&key(n), &data, Retention::Cached, &[])
                    .unwrap();
                area.touch(&key(n));
            }
            area.adopt_bytes(&key(5), &data, Retention::Pinned, &[])
                .unwrap();
            area.adopt_bytes(&key(6), &data, Retention::LocalOnly, &[])
                .unwrap();
            let last = *working_set.last().unwrap();
            area.set_held_elsewhere(Arc::new(move || {
                [key(3), key(4), key(last), key(5), key(6)].into()
            }));

            let cached = 100 * (4 + WORKING_SET_ENTRIES as u64);
            area.set_budget(cached - 200);
            assert_eq!(area.evict_to_budget(&[]), 200);
            assert!(area.entry(&key(3)).is_none() && area.entry(&key(4)).is_none());
            assert!(
                area.entry(&key(1)).is_some() && area.entry(&key(2)).is_some(),
                "content only this device's cache may still hold outlives what the host keeps"
            );
            assert!(
                area.entry(&key(last)).is_some(),
                "the working set is not given up for being held elsewhere"
            );

            area.set_budget(0);
            area.evict_to_budget(&[]);
            assert!(
                area.entry(&key(1)).is_none() && area.entry(&key(last)).is_none(),
                "the budget is still met once nothing held elsewhere is left"
            );
            assert!(
                area.entry(&key(5)).is_some() && area.entry(&key(6)).is_some(),
                "being held elsewhere never makes pinned or local-only content evictable"
            );
        }

        phase chunks_are_found_where_they_are_resident;
        {
            let dir = tempfile::tempdir().unwrap();
            let area = FileArea::open(dir.path(), u64::MAX).unwrap();
            let chunks = [([9_u8; 32], 0_u64, 40_u32), ([8_u8; 32], 40, 60)];
            area.ensure(&key(1), 100, Retention::Cached, &chunks)
                .unwrap();
            assert!(area.find_chunk(&[9; 32]).is_none(), "not resident yet");
            area.write_at(&key(1), 0, &[1; 40]).unwrap();
            area.mark_resident(&key(1), &[0..40], false).unwrap();
            let found = area.find_chunk(&[9; 32]).unwrap();
            assert_eq!((found.key, found.offset, found.len), (key(1), 0, 40));
            assert!(area.find_chunk(&[8; 32]).is_none());
            area.remove(&key(1)).unwrap();
            assert!(area.find_chunk(&[9; 32]).is_none());
            let reopened = {
                drop(area);
                FileArea::open(dir.path(), u64::MAX).unwrap()
            };
            assert!(reopened.find_chunk(&[9; 32]).is_none());
        }
    }

    #[test]
    fn adopted_files_are_complete_and_copies_land_at_the_same_offsets() {
        let dir = tempfile::tempdir().unwrap();
        let area = FileArea::open(&dir.path().join("area"), u64::MAX).unwrap();
        let source_path = dir.path().join("source");
        let bytes: Vec<u8> = (0..200_000_u32).map(|n| (n % 251) as u8).collect();
        std::fs::write(&source_path, &bytes).unwrap();
        let source = File::open(&source_path).unwrap();
        area.adopt_clone(
            &key(1),
            &source,
            bytes.len() as u64,
            Retention::LocalOnly,
            &[],
        )
        .unwrap();
        assert!(area.entry(&key(1)).unwrap().complete());
        let dest_path = dir.path().join("dest");
        let dest = OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&dest_path)
            .unwrap();
        dest.set_len(bytes.len() as u64).unwrap();
        area.copy_to(&key(1), &(4096..150_001), &dest).unwrap();
        let got = std::fs::read(&dest_path).unwrap();
        assert_eq!(&got[4096..150_001], &bytes[4096..150_001]);
        assert!(got[..4096].iter().all(|b| *b == 0));

        let upload = dir.path().join("upload");
        std::fs::write(&upload, &bytes).unwrap();
        let digest = area
            .adopt_file(&key(2), &upload, Retention::Cached)
            .unwrap();
        assert_eq!(digest, *blake3::hash(&bytes).as_bytes());
        assert!(!upload.exists(), "moved, not copied");
        assert_eq!(area.read_at(&key(2), 0, 10).unwrap(), &bytes[..10]);
    }
}
