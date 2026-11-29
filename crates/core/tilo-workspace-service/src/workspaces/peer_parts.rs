//! A hosted workspace's durable copy of its peer state, stored in parts.
//!
//! The host's copy of a workspace is mostly its records' history, and a
//! governance change (a person let in, a role changed) touches little of it.
//! Writing the whole copy into the workspace file with every change made each
//! change cost the workspace's whole history, and a crowd joining a long-running
//! chat queued behind those writes. The copy is kept as the parts
//! [`StatePeer::durable_parts`] makes instead: small parts inline in the
//! workspace file, large ones each in a file of its own named by its content's
//! hash. A part is written once, before the workspace file or change that names
//! it, and removed once nothing written names it any more.
//!
//! A member's write changes a few parts of thousands. It is kept by appending what changed to
//! the workspace's change log (`<workspace>.changes/`), beside the workspace file: the parts
//! the list holds now, as runs of the list before it and the parts it did not hold. The
//! appended change is on disk before the write is answered, and one flush keeps every change
//! appended while the one before it was flushed ([`PartFiles::sync`]). Once the log holds as
//! much as the workspace file, the file is written again whole, away from the writes, and the
//! log's segments it holds are removed ([`PartFiles::write`]).
//!
//! The log is in numbered segments: a whole write names the segments it holds, and the changes
//! appended from then on go to the next. Before the workspace file is replaced, the last segment
//! it holds is marked with the hash of the file that holds it. Opening a workspace reads its
//! file, takes the changes of every segment after the last one marked with that file's hash,
//! checks each stored part against its hash, and restores the peer from the parts'
//! concatenation: the same bytes [`StatePeer::durable`] makes, validated the same way.
//!
//! Every opening counts itself in `<workspace>.opened`, under that file's lock, and a whole
//! write replaces the file and takes the log's segments under the same lock, only while the
//! count is the one its own opening made: a copy opened earlier, whose whole write is still
//! on its way, never replaces what a later opening reads and writes.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tilo_lock::MutexRecover as _;

use serde::{Deserialize, Serialize};

use super::change_log::{self, Appended, ChangeLog, LET_GO};
use tilo_peer_state::StatePeer;

/// Parts at least this large get a file of their own.
const STORED_PART: usize = 16 * 1024;

/// The fewest bytes of changes the log holds before the workspace file is written whole again:
/// below this, a write of the file costs more than reading the changes back at a start.
const LOGGED_BEFORE_WHOLE: u64 = 1024 * 1024;

/// One part of a workspace's durable peer state, as the workspace file names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum PeerPart {
    Inline(Vec<u8>),
    /// In the workspace's parts directory, named by the hex of `digest`, the
    /// BLAKE3 hash of its `len` bytes.
    Stored {
        digest: [u8; 32],
        len: u64,
    },
}

/// A step of a change the log keeps: a run of the list of parts as it stood, or a part it did
/// not hold. The list after the change is its steps in order.
#[derive(Debug, Serialize, Deserialize)]
enum Step {
    Same { from: u64, len: u64 },
    Part(PeerPart),
}

/// A workspace's parts directory and what this process knows it holds.
pub(super) struct PeerParts {
    files: PartFiles,
    /// The large parts of the last state named, by their allocation: the
    /// peer hands out the same allocation for a part nothing changed, so
    /// such a part is neither hashed nor written again. Holding them keeps
    /// their addresses from being reused, and keeps every part the workspace
    /// file names at hand until it is written.
    staged: HashMap<usize, (Arc<[u8]>, [u8; 32])>,
    /// The parts of the last state named or logged, as they lie: what the next change is told
    /// apart from, by what the two no longer share.
    last: tilo_peer_state::DurableLayout,
    /// Whether the record's list of parts names [`Self::last`], position for position: a
    /// change is logged against that list, and only then.
    based: bool,
    /// The order of the last write of the workspace file handed out.
    ordered: u64,
}

fn address(part: &Arc<[u8]>) -> usize {
    part.as_ptr() as usize
}

/// A workspace's parts directory, its workspace file and its change log, written by whoever
/// holds them: under the workspace's lock, or after it, when a change of the members' writes is
/// flushed or the file is written whole in the background
/// ([`super::HostedWorkspace::keep_later`]). The disk can take seconds to write a large file,
/// and nothing that reads the workspace or takes a member's write in waits for that.
#[derive(Clone)]
pub(super) struct PartFiles {
    dir: PathBuf,
    on_disk: Arc<Mutex<OnDisk>>,
    log: ChangeLog,
    /// Held while the workspace file is written, with the order of the newest written: an older
    /// one, written late, would name parts its successor no longer holds.
    writing: Arc<Mutex<u64>>,
    /// The file counting the parts that opened the workspace (`<workspace>.opened`), and the
    /// count this part's opening made: none for a reader, which writes nothing.
    opened: Option<(PathBuf, u64)>,
}

struct OnDisk {
    /// Every part file in the directory.
    parts: BTreeSet<[u8; 32]>,
}

/// A large part by its digest, with its content where it is at hand.
type Stored = ([u8; 32], Option<Arc<[u8]>>);

/// A workspace file to write: its bytes, the large parts it names with their
/// content, its place in the order the workspace's state was named in, and the last segment
/// of the change log it holds.
pub(super) struct FileWrite {
    pub(super) path: PathBuf,
    pub(super) bytes: Vec<u8>,
    order: u64,
    /// Every large part it names, with its content where it is at hand.
    stored: Vec<Stored>,
    pub(super) holds: u64,
}

/// What logging a workspace's change under its lock leaves to do without it: flush the change,
/// and write the file whole when that is due.
pub(super) struct Kept {
    pub(super) files: PartFiles,
    pub(super) change: Appended,
    pub(super) whole: Option<FileWrite>,
}

impl Kept {
    /// Do what is left: the change is on disk once this answers. A whole write that is due is
    /// made apart from the answer, on a thread of its own.
    pub(super) fn finish(self) -> Result<(), String> {
        let Self {
            files,
            change,
            whole,
        } = self;
        files.log.sync(change)?;
        if let Some(whole) = whole {
            std::thread::spawn(move || {
                if let Err(error) = files.write(&whole) {
                    tracing::warn!(%error, "a workspace file was not written whole; its change log keeps its changes");
                }
                files.log.lock().writing_whole = false;
            });
        }
        Ok(())
    }
}

/// `list` as `change` leaves it. A change whose runs keep the list's order, as every change
/// logged does, is taken in place: the parts it replaces are spliced out where they lie, so it
/// costs the parts it names, not the list's length.
fn apply(list: &mut Vec<PeerPart>, change: Vec<Step>) -> Result<(), String> {
    let mut runs = Vec::with_capacity(change.len());
    let mut ordered = true;
    let mut next = 0usize;
    for step in change {
        runs.push(match step {
            Step::Part(part) => Run::Part(part),
            Step::Same { from, len } => {
                let from = usize::try_from(from).map_err(|error| error.to_string())?;
                let len = usize::try_from(len).map_err(|error| error.to_string())?;
                let end = from
                    .checked_add(len)
                    .filter(|end| *end <= list.len())
                    .ok_or("a logged change names parts its list does not hold")?;
                ordered &= from >= next;
                next = end;
                Run::Same { from, len }
            }
        });
    }
    if ordered {
        in_order(list, runs);
        return Ok(());
    }
    let mut held: Vec<Option<PeerPart>> = std::mem::take(list).into_iter().map(Some).collect();
    for run in runs {
        match run {
            Run::Part(part) => list.push(part),
            Run::Same { from, len } => {
                for part in held.iter_mut().skip(from).take(len) {
                    list.push(part.take().ok_or("a logged change names a part twice")?);
                }
            }
        }
    }
    Ok(())
}

/// A step of a change, its run's bounds checked against the list it changes.
enum Run {
    Same { from: usize, len: usize },
    Part(PeerPart),
}

/// `list` as `runs`, whose kept runs lie in the list's order, leave it: each stretch between two
/// kept runs is replaced by the parts the change names there.
fn in_order(list: &mut Vec<PeerPart>, runs: Vec<Run>) {
    // `list[at..]` is the old list from `old` on, and `added` the parts named since the last
    // kept run: they replace the old parts up to the next.
    let (mut at, mut old) = (0usize, 0usize);
    let mut added = Vec::new();
    for run in runs {
        match run {
            Run::Part(part) => added.push(part),
            Run::Same { from, len } => {
                let count = added.len();
                let gone = from.saturating_sub(old);
                list.splice(at..at.saturating_add(gone), std::mem::take(&mut added));
                at = at.saturating_add(count).saturating_add(len);
                old = from.saturating_add(len);
            }
        }
    }
    list.truncate(at);
    list.append(&mut added);
}

/// The count of the parts that opened the workspace, in the file at `path`, and the file,
/// locked against every other part's opening and whole write until it is dropped.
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

/// Count this part's opening of the workspace whose count is in the file at `path`, once a
/// whole write an earlier part started is done: from now on, that part's whole writes are
/// refused ([`PartFiles::still_opened`]).
fn opening(path: &Path) -> Result<(PathBuf, u64), String> {
    use std::io::{Seek as _, Write as _};
    let (mut file, count) = opened_count(path)?;
    let count = count.wrapping_add(1);
    file.seek(std::io::SeekFrom::Start(0))
        .and_then(|_| file.write_all(&count.to_le_bytes()))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok((path.to_owned(), count))
}

impl PeerParts {
    /// The parts directory and change log of the workspace file at `workspace_path`, as found.
    pub(super) fn open(workspace_path: &Path) -> Result<Self, String> {
        let dir = workspace_path.with_extension("parts");
        let mut on_disk = BTreeSet::new();
        match std::fs::read_dir(&dir) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(|error| error.to_string())?;
                    let digest = entry
                        .file_name()
                        .to_str()
                        .and_then(|name| {
                            tilo_failure::ignored!(
                                "a name that is not a digest is a temporary file, removed below",
                                hex::decode(name).ok()
                            )
                        })
                        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok());
                    match digest {
                        Some(digest) => {
                            on_disk.insert(digest);
                        }
                        // An interrupted write's temporary file, or not ours.
                        None => {
                            let _ = std::fs::remove_file(entry.path());
                        }
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        let log = ChangeLog::open(workspace_path.with_extension("changes"))?;
        let mut parts = Self::over(dir, on_disk, log);
        parts.files.opened = Some(opening(&workspace_path.with_extension("opened"))?);
        Ok(parts)
    }

    /// The parts directory and change log of the workspace file at `workspace_path`, for a
    /// reader that writes nothing: no part is listed, and a file that is no part is left where
    /// it is, as [`Self::open`] does not leave it. Only [`Self::load`] and [`Self::logged`] may
    /// be called on it.
    pub(super) fn reading(workspace_path: &Path) -> Self {
        Self::over(
            workspace_path.with_extension("parts"),
            BTreeSet::new(),
            ChangeLog::reading(workspace_path.with_extension("changes")),
        )
    }

    fn over(dir: PathBuf, parts: BTreeSet<[u8; 32]>, log: ChangeLog) -> Self {
        Self {
            files: PartFiles {
                dir,
                on_disk: Arc::new(Mutex::new(OnDisk { parts })),
                log,
                writing: Arc::new(Mutex::new(0)),
                opened: None,
            },
            staged: HashMap::new(),
            last: tilo_peer_state::DurableLayout::default(),
            based: false,
            ordered: 0,
        }
    }

    /// `parts`, the list the workspace file of hash `file` names, as the changes its log kept
    /// after that file leave it. Whether the log held any.
    pub(super) fn logged(
        &self,
        file: &blake3::Hash,
        parts: &mut Vec<PeerPart>,
    ) -> Result<bool, String> {
        let dir = self.files.log.dir();
        let (_, marked) = change_log::segments(&dir)?;
        let hash = file;
        let held = marked
            .iter()
            .rev()
            .find(|(_, marked)| marked.as_slice() == hash.as_bytes())
            .map(|(segment, _)| *segment);
        let mut any = false;
        for record in self.files.log.records()? {
            if record.kind != change_log::Kind::Peer
                || held.is_some_and(|held| record.at.segment <= held)
            {
                continue;
            }
            let segment = record.at.segment;
            let change: Vec<Step> = postcard::from_bytes(&record.body)
                .map_err(|error| format!("{}: segment {segment}: {error}", dir.display()))?;
            apply(parts, change)
                .map_err(|error| format!("{}: segment {segment}: {error}", dir.display()))?;
            any = true;
        }
        Ok(any)
    }

    /// `peer`'s durable state as parts for the workspace file, in memory: what
    /// [`Self::stage`] writes, or a [`FileWrite`] made of them later.
    pub(super) fn name(&mut self, peer: &StatePeer) -> Result<Vec<PeerPart>, String> {
        let layout = peer.durable_stretches()?;
        let mut staged = HashMap::new();
        let mut named = Vec::with_capacity(layout.count());
        for part in layout.parts() {
            named.push(self.name_part(part, &mut staged));
        }
        self.staged = staged;
        self.last = layout;
        self.based = false;
        Ok(named)
    }

    /// `part` as a list names it, a large one staged in `staged`.
    fn name_part(
        &self,
        part: &Arc<[u8]>,
        staged: &mut HashMap<usize, (Arc<[u8]>, [u8; 32])>,
    ) -> PeerPart {
        if part.len() < STORED_PART {
            return PeerPart::Inline(part.to_vec());
        }
        let digest = match self.staged.get(&address(part)) {
            Some((known, digest)) if Arc::ptr_eq(known, part) => *digest,
            _ => *blake3::hash(part).as_bytes(),
        };
        staged.insert(address(part), (Arc::clone(part), digest));
        PeerPart::Stored {
            digest,
            len: part.len() as u64,
        }
    }

    /// Note whether `parts`, the list just written, names the state last named position for
    /// position: changes are logged against it from then on only if it does.
    pub(super) fn written(&mut self, parts: &[PeerPart]) {
        self.based = parts.len() == self.last.count()
            && parts
                .iter()
                .zip(self.last.parts())
                .all(|(named, part)| match named {
                    PeerPart::Inline(bytes) => bytes.as_slice() == &part[..],
                    PeerPart::Stored { digest, len } => {
                        *len == part.len() as u64
                            && self
                                .staged
                                .get(&address(part))
                                .is_some_and(|(_, staged)| staged == digest)
                    }
                });
    }

    /// Append what `peer` changed since the state last named or logged to the change log, and
    /// take it into `list`, the record's list of parts: every large part it adds in its file
    /// first. `None` when nothing changed.
    ///
    /// # Errors
    /// The list does not name the last state ([`Self::written`]), a part could not be written
    /// or the change could not be appended: the state is written whole instead.
    pub(super) fn log(
        &mut self,
        peer: &StatePeer,
        list: &mut Vec<PeerPart>,
    ) -> Result<Option<Appended>, String> {
        if !self.based {
            return Err("the workspace file does not name the state its changes follow".into());
        }
        let layout = peer.durable_stretches()?;
        // What changed is told by what the two states no longer share: the documents neither
        // changed are skipped whole, so a change costs the documents it wrote.
        let tilo_peer_state::LayoutChange { runs, gone } = layout.since(&self.last);
        let unchanged = layout.count() == self.last.count()
            && matches!(
                runs.as_slice(),
                [tilo_peer_state::PartRun::Same { from: 0, .. }] | []
            );
        if unchanged {
            return Ok(None);
        }
        let mut staged = HashMap::new();
        let mut change: Vec<Step> = Vec::with_capacity(runs.len());
        let mut added = Vec::new();
        for run in runs {
            match run {
                tilo_peer_state::PartRun::Same { from, len } => change.push(Step::Same {
                    from: from as u64,
                    len: len as u64,
                }),
                tilo_peer_state::PartRun::Part(part) => {
                    let named = self.name_part(&part, &mut staged);
                    if let PeerPart::Stored { digest, .. } = &named {
                        added.push((*digest, Some(Arc::clone(&part))));
                    }
                    change.push(Step::Part(named));
                }
            }
        }
        self.based = false;
        let body = postcard::to_stdvec(&change).map_err(|error| error.to_string())?;
        let framed = change_log::frame(change_log::Kind::Peer, &body)?;
        // Its parts are written and kept from removal before the change that names them is
        // appended, and both before a whole write's removal reads what is named.
        let appended = {
            let mut held = self.files.held();
            self.files.write_parts(&mut held, &added)?;
            let (appended, _) = self.files.log.append(&framed)?;
            let mut log = self.files.log.lock();
            log.logged = log.logged.saturating_add(framed.len() as u64);
            appended
        };
        apply(list, change)?;
        // The large parts the state holds: those it held but the ones it let go, and its own.
        for part in &gone {
            if self
                .staged
                .get(&address(part))
                .is_some_and(|(held, _)| Arc::ptr_eq(held, part))
            {
                self.staged.remove(&address(part));
            }
        }
        self.staged.extend(staged);
        self.last = layout;
        self.based = true;
        Ok(Some(appended))
    }

    /// Whether the workspace file is due to be written whole: its log holds as much as it does.
    /// Answered once until that write is done, or [`Self::whole_dropped`].
    pub(super) fn whole_due(&self) -> bool {
        let mut log = self.files.log.lock();
        let due = !log.writing_whole && log.logged >= log.whole.max(LOGGED_BEFORE_WHOLE);
        if due {
            log.writing_whole = true;
        }
        due
    }

    /// Changes are not logged against the record's list until it is written whole again: a
    /// change logged last may not be on disk.
    pub(super) fn unbase(&mut self) {
        self.based = false;
    }

    /// A whole write [`Self::whole_due`] answered for is not made: the next is due at once.
    pub(super) fn whole_dropped(&self) {
        self.files.log.lock().writing_whole = false;
    }

    /// `peer`'s durable state as parts for the workspace file, every large part
    /// in its file before this returns.
    pub(super) fn stage(&mut self, peer: &StatePeer) -> Result<Vec<PeerPart>, String> {
        let named = self.name(peer)?;
        let stored = self.stored(&named);
        self.files.write_parts(&mut self.files.held(), &stored)?;
        Ok(named)
    }

    /// The workspace file `bytes`, naming `parts`, to write at `path` in the
    /// order this is called in: it holds every change logged so far, and those logged from now
    /// on follow it.
    pub(super) fn file_write(
        &mut self,
        path: &Path,
        bytes: Vec<u8>,
        parts: &[PeerPart],
    ) -> FileWrite {
        self.ordered = self.ordered.saturating_add(1);
        FileWrite {
            path: path.to_owned(),
            bytes,
            order: self.ordered,
            stored: self.stored(parts),
            holds: self.files.next_segment(),
        }
    }

    /// The files the workspace's writes go to, for a write made without the
    /// workspace.
    pub(super) fn files(&self) -> PartFiles {
        self.files.clone()
    }

    /// Every large part of `parts`, with its content where the state last
    /// named holds it: a part of an earlier state is on disk already.
    fn stored(&self, parts: &[PeerPart]) -> Vec<Stored> {
        let at_hand: HashMap<&[u8; 32], &Arc<[u8]>> = self
            .staged
            .values()
            .map(|(part, digest)| (digest, part))
            .collect();
        parts
            .iter()
            .filter_map(|part| match part {
                PeerPart::Stored { digest, .. } => {
                    Some((*digest, at_hand.get(digest).map(|part| Arc::clone(part))))
                }
                PeerPart::Inline(_) => None,
            })
            .collect()
    }

    /// The durable peer state `parts` name, whole.
    pub(super) fn load(&self, parts: &[PeerPart]) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        for part in parts {
            match part {
                PeerPart::Inline(inline) => bytes.extend_from_slice(inline),
                PeerPart::Stored { digest, len } => {
                    let stored = std::fs::read(self.files.path(digest))
                        .map_err(|error| format!("workspace state part missing: {error}"))?;
                    if stored.len() as u64 != *len || blake3::hash(&stored).as_bytes() != digest {
                        return Err("workspace state part does not match its hash".into());
                    }
                    bytes.extend_from_slice(&stored);
                }
            }
        }
        Ok(bytes)
    }

    /// Remove every part file `parts`, the workspace file as written, does not
    /// name.
    pub(super) fn collect(&self, parts: &[PeerPart]) {
        let named = parts
            .iter()
            .filter_map(|part| match part {
                PeerPart::Stored { digest, .. } => Some(*digest),
                PeerPart::Inline(_) => None,
            })
            .collect();
        self.files.collect(&mut self.files.held(), &named);
    }
    #[cfg(test)]
    pub(super) fn file_count(&self) -> usize {
        std::fs::read_dir(&self.files.dir).map_or(0, Iterator::count)
    }
}

impl PartFiles {
    fn held(&self) -> std::sync::MutexGuard<'_, OnDisk> {
        self.on_disk.lock_recover()
    }

    fn log(&self) -> std::sync::MutexGuard<'_, change_log::Log> {
        self.log.lock()
    }

    /// The workspace's change log, which the store's documents are kept in too.
    pub(super) fn change_log(&self) -> ChangeLog {
        self.log.clone()
    }

    fn path(&self, digest: &[u8; 32]) -> PathBuf {
        self.dir.join(hex::encode(digest))
    }

    /// Write every part of `stored` not on disk yet, each kept from removal until a workspace
    /// file written from now on names what it still needs.
    fn write_parts(&self, held: &mut OnDisk, stored: &[Stored]) -> Result<(), String> {
        if !stored.is_empty() {
            let mut log = self.log();
            let segment = log.segment;
            log.pinned
                .entry(segment)
                .or_default()
                .extend(stored.iter().map(|(digest, _)| *digest));
        }
        for (digest, part) in stored {
            if held.parts.contains(digest) {
                continue;
            }
            let part = part
                .as_ref()
                .ok_or("a workspace state part is neither on disk nor at hand")?;
            std::fs::create_dir_all(&self.dir)
                .and_then(|()| tilo_files::native::atomic::write(&self.path(digest), part))
                .map_err(|error| error.to_string())?;
            held.parts.insert(*digest);
        }
        Ok(())
    }

    /// Flush every change appended, wait for a whole write on its way, and take nothing after:
    /// a copy that holds the workspace here again opens every write answered, and no later
    /// write of this one lands in its files.
    pub(super) fn close(&self) -> Result<(), String> {
        let _written = self.writing.lock_recover();
        self.log.close()
    }

    /// The last segment of the log a workspace file named now holds: changes logged from now on
    /// go to the next.
    fn next_segment(&self) -> u64 {
        let holds = self.log.next_segment();
        self.log().logged = 0;
        holds
    }

    /// Write `write`: the parts it names that are not on disk, then the workspace file, then
    /// remove the segments of the log it holds and the parts nothing names any more. The last
    /// segment it holds is marked with its hash first, so a start that finds both reads the
    /// file without them. A write named before one already written is skipped: that one holds
    /// what this held, and more. Whether it was written.
    pub(super) fn write(&self, write: &FileWrite) -> Result<bool, String> {
        let mut written = self.writing.lock_recover();
        if write.order <= *written {
            return Ok(false);
        }
        if self.log().closed {
            return Err(LET_GO.into());
        }
        self.write_parts(&mut self.held(), &write.stored)?;
        // Held until the segments and parts this write replaces are gone: a part that opens the
        // workspace meanwhile waits for it, and one that opened it since has the file to itself.
        let opened = self.still_opened()?;
        let (dir, held): (PathBuf, Vec<u64>) = {
            let log = self.log();
            let held = log.segments.range(..=write.holds).copied().collect();
            (log.dir.clone(), held)
        };
        let marker = dir.join(format!("{}.done", write.holds));
        if !held.is_empty() {
            tilo_files::native::atomic::write(&marker, blake3::hash(&write.bytes).as_bytes())
                .map_err(|error| format!("{}: {error}", marker.display()))?;
        }
        tilo_files::native::atomic::write(&write.path, &write.bytes)
            .map_err(|error| error.to_string())?;
        *written = write.order;
        let mut named: BTreeSet<[u8; 32]> =
            write.stored.iter().map(|(digest, _)| *digest).collect();
        // What is named is read under the parts' hold, so a part written for a change appended
        // meanwhile is either pinned already or not on the list this removes from.
        let mut parts = self.held();
        {
            let mut log = self.log();
            log.whole = write.bytes.len() as u64;
            let mut kept = true;
            for segment in &held {
                match std::fs::remove_file(dir.join(segment.to_string())) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        kept = false;
                        tracing::debug!(%error, "a change log segment the workspace file holds was not removed");
                        continue;
                    }
                }
                log.segments.remove(segment);
            }
            // The mark stays while a segment it covers does: a start would read that one again.
            if kept && !held.is_empty() {
                let _ = std::fs::remove_file(&marker);
            }
            log.pinned = log.pinned.split_off(&write.holds.saturating_add(1));
            named.extend(log.pinned.values().flatten().copied());
        }
        self.collect(&mut parts, &named);
        drop(parts);
        drop(opened);
        drop(written);
        Ok(true)
    }

    /// The opened count's file, locked, while no part opened the workspace since this one did:
    /// a part that opened it later read the file and log this one left, and may have written the
    /// file whole and taken the log's segments, which an older copy must not replace.
    fn still_opened(&self) -> Result<advisory_lock::FileLock, String> {
        let (path, count) = self
            .opened
            .as_ref()
            .ok_or("a reader of the workspace writes nothing")?;
        let (file, now) = opened_count(path)?;
        if now != *count {
            return Err(format!(
                "{}: another part opened the workspace since this one did",
                path.display()
            ));
        }
        Ok(file)
    }

    /// Remove every part file `parts`, the workspace file as written, does not
    /// name.
    fn collect(&self, held: &mut OnDisk, named: &BTreeSet<[u8; 32]>) {
        let unnamed: Vec<[u8; 32]> = held.parts.difference(named).copied().collect();
        for digest in unnamed {
            match std::fs::remove_file(self.path(&digest)) {
                Ok(()) => {
                    held.parts.remove(&digest);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    held.parts.remove(&digest);
                }
                // Kept: the next collection tries again.
                Err(error) => tracing::debug!(%error, "workspace state part not removed"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PeerPart, Step, apply};

    fn parts(names: &str) -> Vec<PeerPart> {
        names
            .bytes()
            .map(|name| PeerPart::Inline(vec![name]))
            .collect()
    }

    /// A change is its runs of the list and its own parts in order, whether it keeps the list's
    /// order (taken in place) or not, and one naming parts the list does not hold is refused.
    #[test]
    fn a_change_leaves_its_runs_and_parts_in_order() {
        let same = |from, len| Step::Same { from, len };
        let part = |name: u8| Step::Part(PeerPart::Inline(vec![name]));
        let applied = |change: Vec<Step>| {
            let mut list = parts("abcde");
            apply(&mut list, change).map(|()| list)
        };
        assert_eq!(
            applied(vec![same(0, 1), part(b'x'), same(2, 2), part(b'y')]),
            Ok(parts("axcdy"))
        );
        assert_eq!(
            applied(vec![part(b'x'), part(b'y'), same(1, 1), same(4, 1)]),
            Ok(parts("xybe"))
        );
        assert_eq!(applied(vec![same(0, 5)]), Ok(parts("abcde")));
        assert_eq!(applied(vec![part(b'x')]), Ok(parts("x")));
        assert_eq!(applied(vec![same(3, 2), same(0, 1)]), Ok(parts("dea")));
        assert!(applied(vec![same(4, 2)]).is_err());
        assert!(applied(vec![same(1, 2), same(0, 2)]).is_err());
    }
}
