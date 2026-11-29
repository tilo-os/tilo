//! A hosted workspace's change log: the one file a write appends to before it is answered.
//!
//! Every change the host keeps of a workspace is appended here first, whatever it changed: the
//! host's copy of the members' history ([`super::peer_parts`]) and the store's documents
//! ([`super::resources`]). A record is framed with its length, the first eight bytes of its
//! BLAKE3 hash and its kind; it is on disk once [`ChangeLog::sync`] answers for it, and one flush
//! keeps every record appended while the one before it was flushed, so writers that wait at the
//! same time share it. What the records changed is written into the workspace file, the store's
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

/// The bit of a record's length that marks it as the store's: the host's copy's records leave
/// it clear, as every log written before the store's records were kept here does.
const DOCUMENTS: u32 = 1 << 31;

/// Why a write of a workspace this device let go is refused.
pub(super) const LET_GO: &str = "the workspace was let go on this device";

/// What a record keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A change of the host's copy of the members' history.
    Peer,
    /// What a store document took.
    Documents,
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

/// The frame of `body` as the log keeps it: its length (four bytes, little-endian, the top bit
/// set for the store's), the first eight bytes of its BLAKE3 hash, then the body.
pub(super) fn frame(kind: Kind, body: &[u8]) -> Result<Vec<u8>, String> {
    let len = u32::try_from(body.len())
        .ok()
        .filter(|len| len & DOCUMENTS == 0)
        .ok_or("a change is too large for the workspace's change log")?;
    let len = match kind {
        Kind::Peer => len,
        Kind::Documents => len | DOCUMENTS,
    };
    let mut framed = Vec::with_capacity(body.len().saturating_add(12));
    framed.extend_from_slice(&len.to_le_bytes());
    framed.extend_from_slice(&check(body));
    framed.extend_from_slice(body);
    Ok(framed)
}

/// The first eight bytes of the BLAKE3 hash of `body`: what tells a record appended whole from
/// one cut short.
fn check(body: &[u8]) -> [u8; 8] {
    let hash = *blake3::hash(body).as_bytes();
    hash.first_chunk::<8>().copied().unwrap_or_default()
}

/// What a segment holds: its whole records, and where the first that is not whole starts, if
/// one is.
struct Read {
    records: Vec<Record>,
    /// Where the first record that does not read starts, and whether it runs to the segment's
    /// end: a record a crash cut short does, one damaged with others after it does not.
    cut: Option<(u64, bool)>,
}

/// The records of `bytes`, segment `segment`.
fn read(segment: u64, bytes: &[u8]) -> Read {
    let mut records = Vec::new();
    let mut at = 0usize;
    loop {
        let rest = bytes.get(at..).unwrap_or_default();
        if rest.is_empty() {
            return Read { records, cut: None };
        }
        let cut = |to_end: bool| Some((at as u64, to_end));
        let Some((len, rest)) = rest.split_first_chunk::<4>() else {
            return Read {
                records,
                cut: cut(true),
            };
        };
        let len = u32::from_le_bytes(*len);
        let kind = if len & DOCUMENTS == 0 {
            Kind::Peer
        } else {
            Kind::Documents
        };
        let Ok(body_len) = usize::try_from(len & !DOCUMENTS) else {
            return Read {
                records,
                cut: cut(true),
            };
        };
        let Some((hash, rest)) = rest.split_first_chunk::<8>() else {
            return Read {
                records,
                cut: cut(true),
            };
        };
        let Some((body, after)) = rest.split_at_checked(body_len) else {
            return Read {
                records,
                cut: cut(true),
            };
        };
        if check(body) != *hash {
            return Read {
                records,
                cut: cut(after.is_empty()),
            };
        }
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
        let read = read(segment, &bytes);
        if let Some((cut, at)) = torn
            && !read.records.is_empty()
        {
            return Err(format!(
                "{}: segment {cut} of the workspace's change log does not read from byte {at} \
                 on, and segment {segment} after it holds changes that may have been answered",
                dir.display()
            ));
        }
        records.extend(read.records);
        match read.cut {
            None if torn.is_some() => cuts.push((segment, 0)),
            None => {}
            Some((at, true)) => {
                torn.get_or_insert((segment, at));
                cuts.push((segment, if torn == Some((segment, at)) { at } else { 0 }));
            }
            Some((at, false)) => {
                return Err(format!(
                    "{}: segment {segment} of the workspace's change log does not read at byte \
                     {at}, and holds changes after it that may have been answered",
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
    /// Its file, once a record was appended to it, and how long it is.
    file: Option<(std::fs::File, u64)>,
    /// Segments records were appended to that are not flushed yet.
    unflushed: Vec<std::fs::File>,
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
    /// Bytes of the host's copy appended since the workspace file was last written whole, and
    /// its size then.
    pub(super) logged: u64,
    pub(super) whole: u64,
    /// A whole write of the workspace file is on its way.
    pub(super) writing_whole: bool,
    /// The workspace was let go here ([`ChangeLog::close`]): nothing is appended after.
    pub(super) closed: bool,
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
        Ok(Self::over(dir, found))
    }

    /// The log in `dir` for a reader, which appends nothing and cuts nothing off.
    pub(super) fn reading(dir: PathBuf) -> Self {
        Self::over(dir, BTreeSet::new())
    }

    fn over(dir: PathBuf, found: BTreeSet<u64>) -> Self {
        Self {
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
                logged: 0,
                whole: 0,
                writing_whole: false,
                closed: false,
            })),
            syncing: Arc::new(Mutex::new(())),
        }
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
    /// it. A segment an append failed in takes no more: the next record starts the next.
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
            log.file = Some((file, len));
            log.segments.insert(log.segment);
            log.unflushed_dir = true;
        }
        let Some((file, len)) = log.file.as_mut() else {
            return Err("the workspace's change log has no segment open".into());
        };
        if let Err(error) = file.write_all(framed) {
            // What was appended of this record is cut, so a start reads every record before it;
            // the segment takes nothing more either way, as a record after one cut short would
            // never be read.
            let _ = file.set_len(*len);
            if let Some((file, _)) = log.file.take() {
                log.unflushed.push(file);
            }
            log.segment = log.segment.saturating_add(1);
            return Err(format!("the workspace's change was not logged: {error}"));
        }
        *len = len.saturating_add(framed.len() as u64);
        log.appended = log.appended.saturating_add(1);
        Ok((
            Appended(log.appended),
            Position {
                segment: log.segment,
                end: *len,
            },
        ))
    }

    /// Everything appended so far, for [`Self::sync`].
    pub(super) fn appended(&self) -> Appended {
        Appended(self.lock().appended)
    }

    /// Make `record` durable: every record appended before it is flushed with it, so writers
    /// that append while another flushes are kept by the next flush, one for them all.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the count of what is flushed moves under the log's hold"
    )]
    pub(super) fn sync(&self, record: Appended) -> Result<(), String> {
        let _one = self.syncing.lock_recover();
        let (files, upto, dir) = {
            let mut log = self.lock();
            if log.flushed >= record.0 {
                return Ok(());
            }
            let mut files = std::mem::take(&mut log.unflushed);
            if let Some((file, _)) = &log.file {
                files.push(file.try_clone().map_err(|error| error.to_string())?);
            }
            let dir = std::mem::take(&mut log.unflushed_dir).then(|| log.dir.clone());
            (files, log.appended, dir)
        };
        let flushed = files
            .iter()
            .try_for_each(std::fs::File::sync_data)
            .and_then(|()| match &dir {
                Some(dir) => std::fs::File::open(dir).and_then(|dir| dir.sync_all()),
                None => Ok(()),
            });
        let mut log = self.lock();
        if let Err(error) = flushed {
            log.unflushed_dir |= dir.is_some();
            return Err(format!("the workspace's change was not flushed: {error}"));
        }
        log.flushed = log.flushed.max(upto);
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
        if let Some((file, _)) = log.file.take() {
            log.unflushed.push(file);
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
        reopened
            .append(&frame(Kind::Peer, b"four").unwrap())
            .unwrap();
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
            log.append(&frame(Kind::Documents, body).unwrap()).unwrap();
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
