//! A hosted workspace's change log: the one file a write appends to before it is answered.
//!
//! Every change the host keeps of a workspace is appended here first, whatever it changed: the
//! host's copy of the members' history ([`super::peer_parts`]) and the store's documents
//! ([`super::resources`]), and the frames the device's store keeps of the workspace
//! ([`super::store_frames`]). A record is framed with its length, the first eight bytes of its
//! BLAKE3 hash and its kind; it is on disk once [`ChangeLog::sync`] answers for it, and one flush
//! keeps every record appended while the one before it was flushed, so writers that wait at the
//! same time share it. An append only takes the record in, under the workspace's lock: the flush
//! writes it out with the others and waits for the disk without that lock, as a write to the
//! file can wait on the filesystem's own log for a long time, and every writer of the workspace
//! would wait with it. What the records changed is written into the workspace file, the store's
//! documents and their snapshots later, away from the writes, and a segment is removed only once
//! everything that reads it at a start holds what it kept elsewhere.
//!
//! The log is in numbered segments, `<n>` each in `<workspace>.changes/`. A start reads them in
//! order. A record a crash cut short ends the log: it was never answered, as nothing is answered
//! before the flush that covers it, so the segment is cut back to the record before it. A record
//! that does not read with records after it is not one a crash leaves: what follows it may have
//! been answered, and the workspace is refused with where the damage is, never opened without it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tilo_lock::MutexRecover as _;

/// The bits of a record's length that say what it keeps: the store's documents, frames the
/// device's store keeps, or a change of the host's record. A record with none of them is a change
/// of the host's copy alone, as builds before the record's own changes were logged wrote it
/// ([`Kind::Copy`]): this build reads it as a change of the record that changed nothing above
/// the copy. A record with more than one is of a layout this build does not know, and refused.
const DOCUMENTS: u32 = 1 << 31;
const FRAMES: u32 = 1 << 30;
const RECORD: u32 = 1 << 29;
const KINDS: u32 = DOCUMENTS | FRAMES | RECORD;

/// The layout of the records this build appends: 2, a change of the host's record marked
/// [`RECORD`], its body the copy's steps and the record's own change. Layout 1 marked no change
/// of the host's ([`Kind::Copy`]). A device holds the log an earlier build appended to, so a
/// layout change reads every layout from [`OLDEST_LAYOUT`] on, each by its kind bits.
pub(super) const LAYOUT: u32 = 2;

/// The oldest layout this build reads the records of.
pub(super) const OLDEST_LAYOUT: u32 = 1;

/// Why a write of a workspace this device let go is refused.
pub(super) const LET_GO: &str = "the workspace was let go on this device";

/// The fewest bytes of the store's records the log holds before its documents are written into
/// their files: below this, writing them costs more than reading the records back at a start.
const COMPACT_AFTER: u64 = 1024 * 1024;

/// How long the store's records wait in the log for their documents to be written, however few
/// they are.
const COMPACT_WITHIN: std::time::Duration = std::time::Duration::from_secs(300);

/// Before a step of keeping a change on disk: an error once a test stopped the process there,
/// for that step and every one after it, as a process killed before it makes none of them.
#[cfg_attr(
    not(test),
    expect(
        clippy::unnecessary_wraps,
        reason = "a test stops the process at a step, which then fails"
    )
)]
pub(super) fn step(what: &str) -> Result<(), String> {
    #[cfg(test)]
    {
        let left = stops::LEFT.get();
        match left {
            Some(0) => return Err(format!("stopped before {what}")),
            Some(left) => stops::LEFT.set(Some(left.saturating_sub(1))),
            None => {}
        }
    }
    #[cfg(not(test))]
    let _ = what;
    Ok(())
}

/// Where a test stops the process it runs on ([`step`]).
#[cfg(test)]
pub(super) mod stops {
    thread_local! {
        pub(super) static LEFT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    }

    /// Stop before the step after the next `steps`.
    pub(in crate::workspaces) fn after(steps: usize) {
        LEFT.set(Some(steps));
    }

    /// Whether the process was stopped, and run on freely from now on.
    pub(in crate::workspaces) fn release() -> bool {
        LEFT.replace(None) == Some(0)
    }
}

/// Who reads the log at a start, and so keeps its segments until what it took from them is kept
/// in its own files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Holder {
    /// The host's copy, written whole into the workspace file.
    Peer,
    /// The store, whose documents and snapshots are written into their files.
    Store,
}

/// What a record keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A change of the host's record of the workspace: its copy of the members' history, its
    /// join log, or both.
    Peer,
    /// A change of the host's copy of the members' history alone, as builds before the record's
    /// own changes were logged wrote every change of the host's: its length carries no kind.
    /// Read back from the logs those builds left; this build writes [`Kind::Peer`].
    Copy,
    /// What a store document took.
    Documents,
    /// Bytes the device's store appended to one of the workspace's segments: the segment's
    /// file holds them durably only once a segment of the log holding them goes
    /// ([`ChangeLog::keep_apart`]).
    Frames,
}

/// A file records of the log are kept in apart from it, written durably before a segment of the
/// log holding them is removed ([`ChangeLog::keep_apart`]).
pub(super) trait KeptApart: Send + Sync {
    /// Make everything appended to the file so far durable.
    ///
    /// # Errors
    /// The file could not be written or synced.
    fn keep(&self) -> std::io::Result<()>;
}

/// Where a record ends in the log: past every record appended before it.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub(super) struct Position {
    pub(super) segment: u64,
    pub(super) end: u64,
}

/// A record read back from the log.
pub(super) struct Record {
    pub(super) kind: Kind,
    pub(super) body: Vec<u8>,
    pub(super) at: Position,
}

/// A record appended to the log, to be flushed before its write is answered.
#[derive(Clone, Copy, Debug)]
pub(super) struct Appended(pub(super) u64);

/// The frame of `body` as the log keeps it: its length (four bytes, little-endian, its top bits
/// its kind), the first eight bytes of its BLAKE3 hash, then the body.
pub(super) fn frame(kind: Kind, body: &[u8]) -> Result<Vec<u8>, String> {
    let len = u32::try_from(body.len())
        .ok()
        .filter(|len| len & KINDS == 0)
        .ok_or("a change is too large for the workspace's change log")?;
    let len = match kind {
        Kind::Peer => len | RECORD,
        Kind::Copy => len,
        Kind::Documents => len | DOCUMENTS,
        Kind::Frames => len | FRAMES,
    };
    let mut framed = Vec::with_capacity(body.len().saturating_add(HEADER));
    framed.extend_from_slice(&len.to_le_bytes());
    framed.extend_from_slice(&check(body));
    framed.extend_from_slice(body);
    Ok(framed)
}

/// The bytes of a frame before its body: its length and its check.
pub(super) const HEADER: usize = 12;

/// The first eight bytes of the BLAKE3 hash of `body`: what tells a record appended whole from
/// one cut short.
fn check(body: &[u8]) -> [u8; 8] {
    let hash = *blake3::hash(body).as_bytes();
    hash.first_chunk::<8>().copied().unwrap_or_default()
}

/// How a segment's whole records end.
#[derive(Clone, Copy)]
enum End {
    /// At the segment's end.
    Whole,
    /// At a record that does not read, from this byte on: one a crash cut short runs to the
    /// segment's end (`true`), one damaged with others after it does not.
    Cut(u64, bool),
    /// At a whole record, from this byte on, of a kind this build does not read.
    Foreign(u64),
}

/// The whole records of `bytes`, segment `segment`, and how they end.
fn read(segment: u64, bytes: &[u8]) -> (Vec<Record>, End) {
    let mut records = Vec::new();
    let mut at = 0usize;
    loop {
        let rest = bytes.get(at..).unwrap_or_default();
        if rest.is_empty() {
            return (records, End::Whole);
        }
        let header = rest.split_first_chunk::<4>().and_then(|(len, rest)| {
            let len = u32::from_le_bytes(*len);
            let (hash, rest) = rest.split_first_chunk::<8>()?;
            Some((
                len,
                hash,
                rest.split_at_checked(usize::try_from(len & !KINDS).ok()?)?,
            ))
        });
        let Some((len, hash, (body, after))) = header else {
            return (records, End::Cut(at as u64, true));
        };
        if check(body) != *hash {
            return (records, End::Cut(at as u64, after.is_empty()));
        }
        let kind = match len & KINDS {
            DOCUMENTS => Kind::Documents,
            FRAMES => Kind::Frames,
            RECORD => Kind::Peer,
            0 => Kind::Copy,
            _ => return (records, End::Foreign(at as u64)),
        };
        at = bytes.len().saturating_sub(after.len());
        records.push(Record {
            kind,
            body: body.to_vec(),
            at: Position {
                segment,
                end: at as u64,
            },
        });
    }
}

/// The frames the device's store appended to its segments that the log in `dir` holds, in the
/// order appended: each with the segment's path in the store, where in it they start, and
/// their bytes.
///
/// # Errors
/// As [`ChangeLog::open`], or a record of frames does not read.
pub(super) fn frames(dir: &Path) -> Result<Vec<(String, u64, Vec<u8>)>, String> {
    let (records, _) = read_all(dir)?;
    records
        .into_iter()
        .filter(|record| record.kind == Kind::Frames)
        .map(|record| {
            postcard::from_bytes(&record.body).map_err(|error| {
                format!(
                    "{}: a record of the store's frames in segment {} does not read: {error}",
                    dir.display(),
                    record.at.segment
                )
            })
        })
        .collect()
}

/// The segments of a log, and the hash each marked one names.
pub(super) type Segments = (BTreeSet<u64>, BTreeMap<u64, Vec<u8>>);

/// Each segment of a log to cut back, and the offset to cut it at.
type Cuts = Vec<(u64, u64)>;

/// The segments in the log directory `dir`, and the hash each marked one names: `<n>.done`
/// beside the last segment a workspace file written whole holds.
pub(super) fn segments(dir: &Path) -> Result<Segments, String> {
    let (mut found, mut marked) = (BTreeSet::new(), BTreeMap::new());
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((found, marked)),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let (number, mark) = match name.strip_suffix(".done") {
            Some(number) => (number, true),
            None => (name, false),
        };
        let Some(segment) = tilo_failure::ignored!(
            "a name that is no segment's is an interrupted write's temporary file",
            number.parse::<u64>().ok()
        ) else {
            continue;
        };
        if mark {
            let hash = std::fs::read(entry.path()).map_err(|error| error.to_string())?;
            marked.insert(segment, hash);
        } else {
            found.insert(segment);
        }
    }
    Ok((found, marked))
}

/// Every record the segments of `dir` hold, in order, and where each segment is to be cut back
/// to when the log ends in a record a crash cut short: that segment at the record, and each
/// after it, holding nothing whole, at its start.
///
/// # Errors
/// A segment does not read, or a record does not read with records after it: what follows may
/// have been answered, so the log is never read without it.
fn read_all(dir: &Path) -> Result<(Vec<Record>, Cuts), String> {
    let (found, _) = segments(dir)?;
    let mut records = Vec::new();
    let mut torn: Option<(u64, u64)> = None;
    let mut cuts = Vec::new();
    for segment in found {
        let path = dir.join(segment.to_string());
        let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let (read, end) = read(segment, &bytes);
        if let Some((cut, at)) = torn
            && !read.is_empty()
        {
            return Err(format!(
                "{}: segment {cut} of the workspace's change log does not read from byte {at} \
                 on, and segment {segment} after it holds changes that may have been answered",
                dir.display()
            ));
        }
        records.extend(read);
        match end {
            End::Whole if torn.is_some() => cuts.push((segment, 0)),
            End::Whole => {}
            End::Cut(at, true) => {
                torn.get_or_insert((segment, at));
                cuts.push((segment, if torn == Some((segment, at)) { at } else { 0 }));
            }
            End::Cut(at, false) => {
                return Err(format!(
                    "{}: segment {segment} of the workspace's change log does not read at byte \
                     {at}, and holds changes after it that may have been answered",
                    path.display()
                ));
            }
            End::Foreign(at) => {
                return Err(format!(
                    "{}: segment {segment} of the workspace's change log holds a change at byte \
                     {at} of a layout this build does not read, which reads layouts \
                     {OLDEST_LAYOUT} to {LAYOUT}",
                    path.display()
                ));
            }
        }
    }
    Ok((records, cuts))
}

/// A workspace's change log, as this process appends to it: shared by whoever keeps the
/// workspace, under its lock or after it.
#[derive(Clone)]
pub(super) struct ChangeLog {
    /// Whether a part that keeps the workspace opened it: a reader's appends and removes
    /// nothing.
    writes: bool,
    log: Arc<Mutex<Log>>,
    /// Held while the log is flushed: a writer that waited here finds its record flushed by the
    /// one before it, and one flush keeps them all.
    syncing: Arc<Mutex<()>>,
}

/// The change log's state.
pub(super) struct Log {
    /// The directory of its segments.
    pub(super) dir: PathBuf,
    /// The segment records are appended to now.
    pub(super) segment: u64,
    /// Its file, once a record was appended to it.
    file: Option<Segment>,
    /// Segments records were appended to that are not flushed yet.
    unflushed: Vec<Segment>,
    /// A segment file was made since the directory was flushed.
    unflushed_dir: bool,
    /// The segments on disk.
    pub(super) segments: BTreeSet<u64>,
    /// The large parts of the host's copy the records of each segment name: kept while their
    /// segment is.
    pub(super) pinned: BTreeMap<u64, BTreeSet<[u8; 32]>>,
    /// Records appended, and of them flushed, in this process.
    appended: u64,
    flushed: u64,
    /// Records up to this one were not written: a flush of them failed.
    lost: u64,
    /// Bytes of the host's copy appended since the workspace file was last written whole, and
    /// its size then.
    pub(super) logged: u64,
    pub(super) whole: u64,
    /// A whole write of the workspace file is on its way.
    pub(super) writing_whole: bool,
    /// The workspace was let go here ([`ChangeLog::close`]): nothing is appended after.
    pub(super) closed: bool,
    /// Whoever reads the log at a start, with the last segment its own files hold: a segment
    /// is removed once every one of them holds it.
    holders: BTreeMap<Holder, Option<u64>>,
    /// How far the store's documents lag behind the records it appended.
    store: StoreFiles,
    /// The file counting the parts that opened the workspace (`<workspace>.opened`), and the
    /// count this part's opening made: none for a log no part counted itself in.
    opened: Option<(PathBuf, u64)>,
    /// The files records were kept in apart from the log since a segment was last removed
    /// ([`ChangeLog::keep_apart`]).
    apart: Vec<Arc<dyn KeptApart>>,
}

/// A segment's file as records are appended to it.
struct Segment {
    file: std::fs::File,
    /// How long it is with every record appended to it, and how much of that is written.
    len: u64,
    written: u64,
    /// The records appended and not written yet.
    unwritten: Vec<u8>,
}

/// What a flush writes into a segment's file: `bytes`, at `at`.
struct Unwritten {
    file: std::fs::File,
    at: u64,
    bytes: Vec<u8>,
}

/// How far the store's documents lag behind the records it appended to the log.
struct StoreFiles {
    /// Bytes of its records appended since its documents were last written, and when that was.
    uncompacted: u64,
    at: std::time::Instant,
    /// Its documents are being written.
    running: bool,
}

/// The count of the parts that opened the workspace, in the file at `path`, and the file,
/// locked against every other part's opening and removal until it is dropped.
fn opened_count(path: &Path) -> Result<(advisory_lock::FileLock, u64), String> {
    use std::io::Read as _;
    let failed = |error: std::io::Error| format!("{}: {error}", path.display());
    let mut file =
        advisory_lock::FileLock::open(path, advisory_lock::LockMode::Exclusive).map_err(failed)?;
    let mut count = [0u8; 8];
    // A file not written yet counts none.
    let read = file.read(&mut count).map_err(failed)?;
    let count = if read == count.len() {
        u64::from_le_bytes(count)
    } else {
        0
    };
    Ok((file, count))
}

impl ChangeLog {
    /// The log in `dir` for a part that keeps the workspace: a record a crash cut short at its
    /// end is cut off, so what is appended next follows the last whole one.
    ///
    /// # Errors
    /// A segment does not read, or is damaged before changes that may have been answered.
    pub(super) fn open(dir: PathBuf) -> Result<Self, String> {
        let (_, cuts) = read_all(&dir)?;
        for (segment, at) in cuts {
            let path = dir.join(segment.to_string());
            tracing::warn!(path = %path.display(), at, "the workspace's change log ended in a change a stop cut short, which was never answered; it is cut off");
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .and_then(|file| {
                    file.set_len(at)?;
                    file.sync_all()
                })
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
        let (found, _) = segments(&dir)?;
        let log = Self::over(dir, found, true);
        // The store reads the log at every start.
        log.hold(Holder::Store);
        Ok(log)
    }

    /// The log in `dir` for a reader, which appends nothing and cuts nothing off.
    pub(super) fn reading(dir: PathBuf) -> Self {
        Self::over(dir, BTreeSet::new(), false)
    }

    fn over(dir: PathBuf, found: BTreeSet<u64>, writes: bool) -> Self {
        Self {
            writes,
            log: Arc::new(Mutex::new(Log {
                dir,
                segment: found.last().map_or(0, |last| last.saturating_add(1)),
                file: None,
                unflushed: Vec::new(),
                unflushed_dir: false,
                segments: found,
                pinned: BTreeMap::new(),
                appended: 0,
                flushed: 0,
                lost: 0,
                logged: 0,
                whole: 0,
                writing_whole: false,
                closed: false,
                holders: BTreeMap::new(),
                store: StoreFiles {
                    uncompacted: 0,
                    at: tilo_clock::now(),
                    running: false,
                },
                opened: None,
                apart: Vec::new(),
            })),
            syncing: Arc::new(Mutex::new(())),
        }
    }

    /// Whether `other` is this log, rather than another opening of it.
    pub(super) fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.log, &other.log)
    }

    /// Whether the workspace was let go here ([`Self::close`]).
    pub(super) fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// Whether a part that keeps the workspace opened the log.
    pub(super) fn writes(&self) -> bool {
        self.writes
    }

    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, Log> {
        self.log.lock_recover()
    }

    /// Where the log's segments are.
    pub(super) fn dir(&self) -> PathBuf {
        self.lock().dir.clone()
    }

    /// Every record the log holds on disk, in the order appended.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub(super) fn records(&self) -> Result<Vec<Record>, String> {
        read_all(&self.dir()).map(|(records, _)| records)
    }

    /// Append `framed`, a record, to the log's segment: on disk once [`Self::sync`] answers for
    /// it, which writes it out with every record appended before it.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the log is held from the segment's opening to its count: an append is one step"
    )]
    pub(super) fn append(&self, framed: &[u8]) -> Result<(Appended, Position), String> {
        let mut log = self.lock();
        let log = &mut *log;
        if log.closed {
            return Err(LET_GO.into());
        }
        if log.file.is_none() {
            let path = log.dir.join(log.segment.to_string());
            let file = std::fs::create_dir_all(&log.dir)
                .and_then(|()| {
                    std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&path)
                })
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let len = file.metadata().map_err(|error| error.to_string())?.len();
            log.file = Some(Segment {
                file,
                len,
                written: len,
                unwritten: Vec::new(),
            });
            if log.segments.insert(log.segment) {
                log.unflushed_dir = true;
            }
        }
        step("appending to the change log")
            .map_err(|error| format!("the workspace's change was not logged: {error}"))?;
        let Some(segment) = log.file.as_mut() else {
            return Err("the workspace's change log has no segment open".into());
        };
        segment.unwritten.extend_from_slice(framed);
        segment.len = segment.len.saturating_add(framed.len() as u64);
        log.appended = log.appended.saturating_add(1);
        Ok((
            Appended(log.appended),
            Position {
                segment: log.segment,
                end: segment.len,
            },
        ))
    }

    /// The last record a failed flush lost, counted as [`Self::appended`] counts them: zero
    /// while none was lost.
    pub(super) fn lost(&self) -> u64 {
        self.lock().lost
    }

    /// Everything appended so far, for [`Self::sync`].
    pub(super) fn appended(&self) -> Appended {
        Appended(self.lock().appended)
    }

    /// Make `record` durable: every record appended before it is written out and flushed with
    /// it, so writers that append while another flushes are kept by the next flush, one for them
    /// all. A flush that fails loses every record appended up to then, which is cut back off its
    /// segment: none of them is answered, and the next record starts the next segment.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the count of what is flushed moves under the log's hold"
    )]
    pub(super) fn sync(&self, record: Appended) -> Result<(), String> {
        let _one = self.syncing.lock_recover();
        let (writes, upto, dir) = {
            let mut log = self.lock();
            if log.flushed >= record.0 {
                return Ok(());
            }
            if record.0 <= log.lost {
                return Err("the workspace's change was not logged: a flush of it failed".into());
            }
            let mut segments = std::mem::take(&mut log.unflushed);
            let mut writes = Vec::with_capacity(segments.len().saturating_add(1));
            for segment in &mut segments {
                writes.push(Unwritten {
                    file: segment
                        .file
                        .try_clone()
                        .map_err(|error| error.to_string())?,
                    at: segment.written,
                    bytes: std::mem::take(&mut segment.unwritten),
                });
            }
            if let Some(segment) = log.file.as_mut() {
                writes.push(Unwritten {
                    file: segment
                        .file
                        .try_clone()
                        .map_err(|error| error.to_string())?,
                    at: segment.written,
                    bytes: std::mem::take(&mut segment.unwritten),
                });
                segment.written = segment.len;
            }
            let dir = std::mem::take(&mut log.unflushed_dir).then(|| log.dir.clone());
            (writes, log.appended, dir)
        };
        let flushed = step("writing the change log")
            .map_err(std::io::Error::other)
            .and_then(|()| {
                writes
                    .iter()
                    .filter(|write| !write.bytes.is_empty())
                    .try_for_each(|write| (&write.file).write_all(&write.bytes))
            })
            .and_then(|()| step("flushing the change log").map_err(std::io::Error::other))
            .and_then(|()| writes.iter().try_for_each(|write| write.file.sync_data()))
            .and_then(|()| match &dir {
                Some(dir) => std::fs::File::open(dir).and_then(|dir| dir.sync_all()),
                None => Ok(()),
            });
        let mut log = self.lock();
        if let Err(error) = flushed {
            // What was written of them is cut, so a start reads every record before them; the
            // records appended since follow them, and are lost with them.
            for write in &writes {
                let _ = write.file.set_len(write.at);
            }
            log.lost = log.appended;
            log.unflushed.clear();
            if log.file.take().is_some() {
                log.segment = log.segment.saturating_add(1);
            }
            log.unflushed_dir |= dir.is_some();
            return Err(format!("the workspace's change was not flushed: {error}"));
        }
        log.flushed = log.flushed.max(upto);
        if log
            .file
            .as_ref()
            .is_some_and(|segment| segment.unwritten.is_empty())
        {
            log.file = None;
        }
        Ok(())
    }

    /// [`Self::sync`] on a thread that may wait for the disk, for a caller that may not.
    pub(super) async fn sync_apart(&self, record: Appended) -> Result<(), String> {
        let log = self.clone();
        tokio::task::spawn_blocking(move || log.sync(record))
            .await
            .unwrap_or_else(|error| Err(error.to_string()))
    }

    /// The last segment of the log that what was appended so far is in: records appended from
    /// now on go to the next.
    pub(super) fn next_segment(&self) -> u64 {
        let mut log = self.lock();
        let holds = log.segment;
        if let Some(segment) = log.file.take() {
            log.unflushed.push(segment);
        }
        log.segment = log.segment.saturating_add(1);
        holds
    }

    /// Flush every record appended and take none after.
    pub(super) fn close(&self) -> Result<(), String> {
        self.sync(self.appended())?;
        self.lock().closed = true;
        Ok(())
    }

    /// Count this part's opening of the workspace, whose count is in the file at `path`: from
    /// now on, an earlier part's whole writes and removals are refused
    /// ([`Self::still_opened`]).
    pub(super) fn count_opening(&self, path: &Path) -> Result<(), String> {
        use std::io::{Seek as _, Write as _};
        let (mut file, count) = opened_count(path)?;
        let count = count.wrapping_add(1);
        file.seek(std::io::SeekFrom::Start(0))
            .and_then(|_| file.write_all(&count.to_le_bytes()))
            .map_err(|error| format!("{}: {error}", path.display()))?;
        self.lock().opened = Some((path.to_owned(), count));
        Ok(())
    }

    /// The opened count's file, locked, while no part opened the workspace since this one did:
    /// a part that opened it later read the files and log this one left, which an older part
    /// must not replace or remove. `None` for a log no part counted itself in.
    pub(super) fn still_opened(&self) -> Result<Option<advisory_lock::FileLock>, String> {
        let Some((path, count)) = self.lock().opened.clone() else {
            return Ok(None);
        };
        let (file, now) = opened_count(&path)?;
        if now != count {
            return Err(format!(
                "{}: another part opened the workspace since this one did",
                path.display()
            ));
        }
        Ok(Some(file))
    }

    /// A part that counted its opening ([`Self::count_opening`]) and found it cannot keep the
    /// workspace takes the count back: the files are as they were before it opened. Only while
    /// no part opened the workspace since this one did; a later part's opening stays counted.
    pub(super) fn give_back_opening(&self) {
        use std::io::{Seek as _, Write as _};
        let Some((path, count)) = self.lock().opened.take() else {
            return;
        };
        let Some(previous) = count.checked_sub(1) else {
            return;
        };
        let (mut file, now) = match opened_count(&path) {
            Ok(opened) => opened,
            Err(error) => {
                tracing::warn!(
                    %error,
                    "a workspace's opening count was not given back"
                );
                return;
            }
        };
        if now != count {
            return;
        }
        if let Err(error) = file
            .seek(std::io::SeekFrom::Start(0))
            .and_then(|_| file.write_all(&previous.to_le_bytes()))
            .map_err(|error| format!("{}: {error}", path.display()))
        {
            tracing::warn!(%error, "a workspace's opening count was not given back");
        }
    }

    /// Records appended to the log from now on are kept in `file` too: before a segment is
    /// removed, everything appended to it is made durable, as a start reads it from there once
    /// the log no longer holds it.
    pub(super) fn keep_apart(&self, file: Arc<dyn KeptApart>) {
        self.lock().apart.push(file);
    }

    /// Make every file records are kept in apart from the log durable ([`Self::keep_apart`]):
    /// whether they all are, and a segment of the log may go. A file nothing appends to any
    /// more is let go once it is.
    fn kept_apart(&self) -> bool {
        let apart = self.lock().apart.clone();
        let mut kept = true;
        for file in &apart {
            if let Err(error) = file.keep() {
                tracing::warn!(%error, "a file the workspace's change log keeps records in was not written; the log keeps them");
                kept = false;
            }
        }
        if kept {
            // One kept here and held by the log and the copy taken here alone: nothing appends
            // to it any more. One that came since was not kept yet.
            self.lock().apart.retain(|file| {
                Arc::strong_count(file) > 2 || !apart.iter().any(|kept| Arc::ptr_eq(kept, file))
            });
        }
        kept
    }

    /// `holder` reads the log at a start: no segment is removed until its files hold it.
    pub(super) fn hold(&self, holder: Holder) {
        self.lock().holders.entry(holder).or_insert(None);
    }

    /// `holder`'s files hold every segment up to `upto`: each segment every holder's files
    /// hold is removed, with the marks of whole writes nothing is left before.
    ///
    /// # Errors
    /// Another part opened the workspace since this one did.
    pub(super) fn release(&self, holder: Holder, upto: u64) -> Result<(), String> {
        let opened = self.still_opened()?;
        self.release_opened(holder, upto);
        drop(opened);
        Ok(())
    }

    /// [`Self::release`] by a part that holds the opened count's file already.
    pub(super) fn release_opened(&self, holder: Holder, upto: u64) {
        // A reader removes nothing.
        if !self.writes {
            return;
        }
        let (dir, gone, held) = {
            let mut log = self.lock();
            let held = log.holders.entry(holder).or_insert(None);
            *held = Some(held.map_or(upto, |held| held.max(upto)));
            // A holder whose files hold nothing yet holds every segment.
            let Some(Some(held)) = log.holders.values().copied().min() else {
                return;
            };
            let gone: Vec<u64> = log.segments.range(..=held).copied().collect();
            (log.dir.clone(), gone, held)
        };
        // What the segments kept of the store's frames is in their files durably before they go.
        if !gone.is_empty() && !self.kept_apart() {
            return;
        }
        for segment in gone {
            let removed = step("removing a change log segment")
                .map_err(std::io::Error::other)
                .and_then(|()| std::fs::remove_file(dir.join(segment.to_string())));
            match removed {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::debug!(%error, segment, "a change log segment every holder keeps elsewhere was not removed");
                    continue;
                }
            }
            self.lock().segments.remove(&segment);
        }
        // A mark stays while a segment it covers does: a start would read that one again.
        let left = self.lock().segments.first().copied();
        if let Ok((_, marked)) = segments(&dir) {
            for mark in marked
                .keys()
                .filter(|mark| **mark <= held && left.is_none_or(|left| left > **mark))
            {
                let _ = tilo_failure::ignored!(
                    "a mark left behind names segments that are gone, and is read past",
                    std::fs::remove_file(dir.join(format!("{mark}.done")))
                );
            }
        }
    }

    /// The store appended `bytes` of its records.
    pub(super) fn uncompacted(&self, bytes: usize) {
        let mut log = self.lock();
        log.store.uncompacted = log.store.uncompacted.saturating_add(bytes as u64);
    }

    /// Whether the store's documents are due to be written into their files: the log holds
    /// enough of its records, or has held some for long enough. Answered once until
    /// [`Self::compacted`].
    pub(super) fn compaction_due(&self) -> bool {
        let mut log = self.lock();
        let due = !log.store.running
            && !log.closed
            && log.store.uncompacted > 0
            && (log.store.uncompacted >= COMPACT_AFTER
                || tilo_clock::now().saturating_duration_since(log.store.at) >= COMPACT_WITHIN);
        if due {
            log.store.running = true;
        }
        due
    }

    /// The store's documents are written as they stood when its segments up to the one
    /// [`Self::next_segment`] answered were sealed; `kept` says whether every one was.
    pub(super) fn compacted(&self, kept: bool) {
        let mut log = self.lock();
        log.store.running = false;
        if kept {
            log.store.at = tilo_clock::now();
        } else {
            // Due again at once: what it did not write is still only in the log.
            log.store.uncompacted = log.store.uncompacted.max(1);
            log.store.at = log
                .store
                .at
                .checked_sub(COMPACT_WITHIN)
                .unwrap_or(log.store.at);
        }
    }

    /// The store starts writing its documents: what it appended from now on is for the next.
    pub(super) fn compacting(&self) -> u64 {
        let upto = self.next_segment();
        let mut log = self.lock();
        log.store.running = true;
        log.store.uncompacted = 0;
        upto
    }
}

#[cfg(test)]
mod tests {
    use super::{ChangeLog, Kind, frame};

    fn log() -> (tempfile::TempDir, ChangeLog) {
        let dir = tempfile::tempdir().unwrap();
        let log = ChangeLog::open(dir.path().join("w.changes")).unwrap();
        (dir, log)
    }

    /// A record a stop cut short at the log's end was never answered: the next start cuts it
    /// off and reads every record before it, and what it appends next reads after them.
    #[test]
    fn a_record_cut_short_at_the_end_is_cut_off() {
        let (_dir, log) = log();
        for body in [b"one".as_slice(), b"two"] {
            let (appended, _) = log.append(&frame(Kind::Documents, body).unwrap()).unwrap();
            log.sync(appended).unwrap();
        }
        let path = log.dir().join("0");
        let whole = std::fs::read(&path).unwrap().len();
        let mut cut = frame(Kind::Peer, b"three").unwrap();
        cut.truncate(cut.len() - 2);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, &cut))
            .unwrap();
        let dir = log.dir();
        drop(log);

        let reopened = ChangeLog::open(dir).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap().len(),
            whole,
            "the cut record is cut off"
        );
        let (four, _) = reopened
            .append(&frame(Kind::Peer, b"four").unwrap())
            .unwrap();
        reopened.sync(four).unwrap();
        let bodies: Vec<(Kind, Vec<u8>)> = reopened
            .records()
            .unwrap()
            .into_iter()
            .map(|record| (record.kind, record.body))
            .collect();
        assert_eq!(
            bodies,
            [
                (Kind::Documents, b"one".to_vec()),
                (Kind::Documents, b"two".to_vec()),
                (Kind::Peer, b"four".to_vec())
            ]
        );
    }

    /// A record that does not read with records after it is damage, not a stop: the log is
    /// refused, saying where, and nothing is cut.
    #[test]
    fn a_damaged_record_before_others_is_refused() {
        let (_dir, log) = log();
        for body in [b"one".as_slice(), b"two", b"three"] {
            let (appended, _) = log.append(&frame(Kind::Documents, body).unwrap()).unwrap();
            log.sync(appended).unwrap();
        }
        let path = log.dir().join("0");
        let mut bytes = std::fs::read(&path).unwrap();
        let second = frame(Kind::Documents, b"one").unwrap().len() + 12;
        bytes[second] ^= 0xff;
        std::fs::write(&path, &bytes).unwrap();
        let dir = log.dir();
        drop(log);

        let refused = ChangeLog::open(dir).err().unwrap();
        assert!(refused.contains("may have been answered"), "{refused}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "nothing was cut");
    }
}
