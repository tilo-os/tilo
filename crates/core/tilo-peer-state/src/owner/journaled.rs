#![cfg_attr(
    target_arch = "wasm32",
    allow(dead_code, reason = "the journal is the host's own file record")
)]
//! The record kept as an index and, per workspace, a snapshot with the journal
//! of what each publication since changed ([`super::journal`]). A host's files
//! ([`super::file_store`]) and a page's store keep the record this way alike.
//!
//! A store that keeps the record this way writes what a publication changed and
//! not the record: a note added to a notebook holding thousands appends that
//! note's change, and the record is whole again when it is read back. The
//! snapshot and the index are small compact JSON; each journal entry is the
//! compact binary delta of one publication.
//!
//! A snapshot keeps the workspace's replica apart, as content-defined chunks
//! each kept once under its digest, and the list of them: a snapshot written
//! again writes the chunks that changed since the last one, its list and its
//! fields, never the history it already kept.
//!
//! The index names each workspace's snapshot at the revision that snapshot was
//! written at, and a snapshot, list or journal the index does not name is not
//! the record's. A publication's own commit is its journal entry: one an
//! interrupted write cut short fails its digest and ends the journal there, so
//! a record never reads a publication that was not acknowledged.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use tilo_desktop_model::WorkspaceId;

use super::journal;
use super::stored::{DurablePeer, StoredPendingEnrollment, StoredWorkspace, WORKSPACE_VERSION};
use super::{Change, NativeAuthorityStorage};

/// The index's place among the parts.
pub(crate) const INDEX_NAME: &str = "index";
/// The most a journal holds past the larger of its snapshot and this floor
/// before the next publication writes a snapshot again.
const JOURNAL_FLOOR: usize = 256 * 1024;
/// The layout an index is: from this version on, a snapshot may keep its
/// replica as chunks beside it, which an earlier build would not read.
const INDEX_VERSION: u32 = 3;
/// The oldest index this build reads: versions 1 and 2 name snapshots that
/// hold their replica within them.
const OLDEST_INDEX: u32 = 1;
/// The length of a chunk's digest in a snapshot's list.
const DIGEST: usize = 32;

/// Where a journaled record keeps its parts: the index, and each workspace's snapshot, its chunks
/// and its journal, as files of a [`Backend`](crate::store::Backend) under `root`.
pub struct Parts<'a> {
    backend: &'a dyn crate::store::Backend,
    /// The directory of the backend the record's parts are kept in.
    root: &'a std::path::Path,
    /// What to tell the store when a write may have reached the backend only partly.
    fence: Option<&'a dyn Fn()>,
}

impl<'a> Parts<'a> {
    /// The parts `backend` keeps under `root`.
    #[must_use]
    pub fn new(backend: &'a dyn crate::store::Backend, root: &'a std::path::Path) -> Self {
        Self {
            backend,
            root,
            fence: None,
        }
    }

    /// [`Self::new`], fencing `fence` when a write may have landed in part.
    #[must_use]
    pub fn fenced(
        backend: &'a dyn crate::store::Backend,
        root: &'a std::path::Path,
        fence: &'a dyn Fn(),
    ) -> Self {
        Self {
            backend,
            root,
            fence: Some(fence),
        }
    }

    /// The file the part `name` is kept in.
    #[must_use]
    pub(crate) fn path(&self, name: &str) -> std::path::PathBuf {
        file_of(self.root, name)
    }

    /// The part `name` holds, if any.
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        match self.backend.read(&self.path(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Keep `bytes` as the part `name`, replacing what it held.
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        match self.backend.replace(&self.path(name), bytes) {
            Ok(()) => Ok(()),
            Err(error) => {
                // A replacement that never began left the file as it was; one that began may
                // have made its bytes durable, and the store is fenced until it is read back.
                if !untouched(&error) {
                    self.fence();
                }
                Err(error.to_string())
            }
        }
    }

    /// Append `bytes` to the part `name`, which ends after `through` bytes once it is durable.
    fn append(&self, name: &str, bytes: &[u8], through: u64) -> Result<(), String> {
        let opened = self
            .backend
            .open_append(&self.path(name))
            .map_err(|error| error.to_string())?;
        if let Err(error) = opened.append(bytes) {
            // An append that never began left the file as it was; one that began may have
            // written its bytes, and the store is fenced until it is read back.
            if !untouched(&error) {
                self.fence();
            }
            return Err(error.to_string());
        }
        // A backend that commits later answers at once and its bytes are durable with the next
        // commit; one that waits makes them durable here, and a failure says so.
        match opened.sync(through) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
            Err(error) => {
                self.fence();
                Err(error.to_string())
            }
        }
    }

    /// Let the part `name` go.
    fn remove(&self, name: &str) -> Result<(), String> {
        match self.backend.remove(&self.path(name)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }

    /// `bytes`, a snapshot of the workspace entry's version `stored`, brought up to this build's in
    /// the part `name`: the brought-up bytes are written there and `bytes` kept beside it as
    /// `<name>.v<stored>`. The record names `name` only through the index, so a crash leaves the
    /// snapshot and journal the earlier build wrote.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(
            clippy::unnecessary_wraps,
            reason = "a page's store kept no layout older than its build reads"
        )
    )]
    fn bring_up(&self, name: &str, bytes: Vec<u8>, stored: u32) -> Result<Vec<u8>, String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if stored == super::stored::WORKSPACE_VERSION {
                return Ok(bytes);
            }
            let format = super::stored::format::FORMAT;
            let migrated = format
                .migrate(bytes.clone(), stored)
                .map_err(|error| error.to_string())?;
            let path = self.path(name);
            let mut snapshot = path.into_os_string();
            snapshot.push(format!(".v{stored}"));
            self.backend
                .replace(std::path::Path::new(&snapshot), &bytes)
                .map_err(|error| {
                    self.fence();
                    error.to_string()
                })?;
            self.write(name, &migrated)?;
            Ok(migrated)
        }
        #[cfg(target_arch = "wasm32")]
        {
            // The name and version are the file the earlier build would have written; a page
            // kept none.
            let _ = (self.path(name), stored);
            Ok(bytes)
        }
    }

    /// Let go every file of `root` the record does not name ([`Self::path`] of each of `named`):
    /// one a publication stopped before its index wrote. The copy of a snapshot an earlier build
    /// wrote, kept beside it as `<snapshot>.v<version>`, is not the record's either, and is kept:
    /// the newest copy of each workspace stays, so an update never loses what the build before it
    /// read.
    pub(crate) fn prune(&self, named: &BTreeSet<String>) {
        let kept: BTreeSet<std::path::PathBuf> = named.iter().map(|name| self.path(name)).collect();
        let Ok(entries) = self.backend.list(self.root) else {
            return;
        };
        let held: BTreeSet<String> = kept
            .iter()
            .filter_map(|path| snapshot_name_of(path))
            .collect();
        let mut newest: BTreeMap<String, (u64, u32)> = BTreeMap::new();
        for (path, _) in &entries {
            if let Some((workspace, revision, version)) = kept_copy_of(path)
                && held.contains(workspace)
            {
                let at = newest
                    .entry(workspace.to_owned())
                    .or_insert((revision, version));
                *at = (*at).max((revision, version));
            }
        }
        for (path, folder) in entries {
            if folder || kept.contains(&path) {
                continue;
            }
            if let Some((workspace, revision, version)) = kept_copy_of(&path)
                && newest.get(workspace) == Some(&(revision, version))
            {
                continue;
            }
            if let Err(error) = self.backend.remove(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(%error, "a workspace file the record does not name was kept");
            }
        }
    }

    fn fence(&self) {
        if let Some(fence) = self.fence {
            fence();
        }
    }
}

/// Whether a failed publication never began: the file it would have written is as it was, so the
/// store need not be read back before it is published to again.
fn untouched(error: &std::io::Error) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        tilo_files::native::atomic::publication_state(error)
            == Some(tilo_files::native::atomic::PublicationState::NotPublished)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = error;
        false
    }
}

/// The file the part `name` is kept in: the index, and each workspace's snapshot
/// (`<workspace>.<revision>.json`), its journal (`.log`), the list of its chunks (`.chunks`) and
/// each chunk (`<workspace>.<digest>.chunk`).
pub(crate) fn file_of(root: &std::path::Path, name: &str) -> std::path::PathBuf {
    if name == INDEX_NAME {
        return root.join("index.json");
    }
    let mut kind = name.chars();
    let extension = match kind.next() {
        Some('w') => "json",
        Some('l') => "log",
        Some('k') => "chunks",
        _ => "chunk",
    };
    root.join(format!("{}.{extension}", kind.as_str()))
}

/// The workspace a snapshot's file names, from `<workspace>.<revision>.json`.
fn snapshot_name_of(path: &std::path::Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let (workspace, rest) = name.strip_suffix(".json")?.split_once('.')?;
    rest.starts_with(|first: char| first.is_ascii_digit())
        .then_some(workspace.to_owned())
}

/// The copy of a snapshot kept beside it, from `<snapshot>.v<version>`: the workspace it belongs
/// to, the revision its snapshot was written at, and the version whose build wrote it.
fn kept_copy_of(path: &std::path::Path) -> Option<(&str, u64, u32)> {
    let name = path.file_name()?.to_str()?;
    let (base, version) = name.rsplit_once(".v")?;
    let version = version.parse().ok()?;
    let (workspace, revision) = base.strip_suffix(".json")?.split_once('.')?;
    let revision = revision.parse().ok()?;
    Some((workspace, revision, version))
}

/// The index of the record kept apart from its workspaces.
#[derive(Serialize, Deserialize)]
struct Index {
    version: u32,
    /// Raised by every publication the index was written with.
    revision: u64,
    /// The revision each held workspace's snapshot was written at.
    held: BTreeMap<WorkspaceId, u64>,
    #[serde(default)]
    pending: BTreeMap<WorkspaceId, StoredPendingEnrollment>,
}

/// A workspace's snapshot journal, as this store last appended to it.
struct Kept {
    /// The revision of the snapshot it continues.
    revision: u64,
    /// What its next entry is a delta of.
    written: journal::Written,
    /// What the snapshot holds, its replica's chunks included.
    snapshot: usize,
    appended: usize,
}

/// A workspace's snapshot of an earlier version, read but not yet brought up: the store writes the
/// pair it brings the workspace up with at a snapshot of this build's, so the earlier build's
/// snapshot and journal stay the record's until the index names the new pair.
struct Earlier {
    workspace: WorkspaceId,
    snapshot: Vec<u8>,
    version: u32,
    held: Option<serde_json::Value>,
    entries: Option<Vec<u8>>,
    list: Option<Vec<u8>>,
}

/// What one workspace's parts hold: the record as this build reads it, or the pair an earlier
/// build wrote, still to be brought up.
enum Read {
    Current(Box<StoredWorkspace>),
    Earlier(Earlier),
}

/// The record `parts` keeps.
pub struct Journaled {
    index: Index,
    /// The snapshot and journal of each workspace this store wrote or read:
    /// a workspace read back writes a snapshot first.
    kept: BTreeMap<WorkspaceId, Kept>,
    /// The chunks each snapshot lists, by its workspace and revision: those
    /// the index names, and one written since that it does not name yet.
    chunks: BTreeMap<(WorkspaceId, u64), Vec<[u8; DIGEST]>>,
    /// Every part this store wrote or read, so one the index no longer names
    /// is let go, and a chunk kept already is not written again.
    written: BTreeSet<String>,
}

impl Journaled {
    /// The record `parts` keeps, and whether there was one: `None` when no
    /// index is kept, which is a store that holds nothing of it yet.
    ///
    /// # Errors
    /// The index is kept and cannot be read, or names a part that is not
    /// there or does not read as the record. Nothing is guessed at: the caller
    /// starts from no record rather than from part of one. A record brought up
    /// from an earlier version that cannot be written fails here, the pair the
    /// earlier build wrote untouched.
    pub fn open(parts: &Parts<'_>) -> Result<Option<(Self, NativeAuthorityStorage)>, String> {
        let Some(index) = read_index(parts)? else {
            return Ok(None);
        };
        let mut journaled = Self {
            index,
            kept: BTreeMap::new(),
            chunks: BTreeMap::new(),
            written: BTreeSet::from([INDEX_NAME.to_owned()]),
        };
        let held = journaled.index.held.clone();
        let mut revision = journaled.index.revision;
        let mut workspaces = BTreeMap::new();
        let mut earlier = Vec::new();
        for (&workspace, &snapshot_revision) in &held {
            let (read, newest) = journaled.read_workspace(parts, workspace, snapshot_revision)?;
            revision = revision.max(newest.unwrap_or(0));
            match read {
                Read::Current(stored) => {
                    workspaces.insert(workspace, *stored);
                }
                Read::Earlier(read) => earlier.push(read),
            }
        }
        let mut record = NativeAuthorityStorage {
            revision,
            workspaces,
            pending: journaled.index.pending.clone(),
        };
        journaled.write_brought_up(parts, &mut record, earlier)?;
        Ok(Some((journaled, record)))
    }

    /// Read one workspace's parts the index names: the record as its snapshot and journal leave it,
    /// or the snapshot and journal of an earlier version, still to be brought up, with the revision
    /// of the journal's last entry.
    fn read_workspace(
        &mut self,
        parts: &Parts<'_>,
        workspace: WorkspaceId,
        snapshot_revision: u64,
    ) -> Result<(Read, Option<u64>), String> {
        let name = snapshot_name(workspace, snapshot_revision);
        let snapshot = parts
            .read(&name)?
            .ok_or_else(|| format!("the record names {workspace}'s snapshot and it is missing"))?;
        self.written.insert(name.clone());
        // The layout the snapshot names: one this build writes reads as it is; an earlier one is
        // read as that build wrote it, and brought up into a snapshot of this build's at the end,
        // the journal beside it folded in, so the pair on disk is one build's or the other.
        let version = stored_version(&name, &snapshot)?;
        if version < WORKSPACE_VERSION {
            let read = self.read_earlier(parts, workspace, snapshot_revision, snapshot, version)?;
            return Ok((Read::Earlier(read), None));
        }
        // A snapshot this build reads as it is; one a later build wrote is refused here.
        let snapshot = parts.bring_up(&name, snapshot, version)?;
        let (stored, newest) = self.read_current(parts, workspace, snapshot_revision, &snapshot)?;
        Ok((Read::Current(Box::new(stored)), newest))
    }

    /// The snapshot and journal the earlier build wrote, kept as they are until the pair this build
    /// writes is named. A journal is a delta of the snapshot beside it as the build that appended it
    /// split it, which keeps what this build's steps drop (an earlier build's ownership, every field
    /// of a version 7 one), so that is read too.
    fn read_earlier(
        &mut self,
        parts: &Parts<'_>,
        workspace: WorkspaceId,
        snapshot_revision: u64,
        snapshot: Vec<u8>,
        version: u32,
    ) -> Result<Earlier, String> {
        let held = journal::held_before(&snapshot)
            .map_err(|error| format!("{workspace}'s snapshot does not read: {error}"))?;
        let log = journal_name(workspace, snapshot_revision);
        let entries = match parts.read(&log)? {
            Some(entries) => {
                self.written.insert(log);
                Some(entries)
            }
            None => None,
        };
        let name = list_name(workspace, snapshot_revision);
        let list = match parts.read(&name)? {
            Some(list) => {
                self.written.insert(name);
                Some(list)
            }
            None => None,
        };
        Ok(Earlier {
            workspace,
            snapshot,
            version,
            held,
            entries,
            list,
        })
    }

    /// The record a snapshot of this build's version and the journal beside it leave, with the
    /// revision of the journal's last entry. What a publication after this open appends to is kept.
    fn read_current(
        &mut self,
        parts: &Parts<'_>,
        workspace: WorkspaceId,
        snapshot_revision: u64,
        snapshot: &[u8],
    ) -> Result<(StoredWorkspace, Option<u64>), String> {
        let mut size = snapshot.len();
        let mut stored: StoredWorkspace = serde_json::from_slice(snapshot)
            .map_err(|error| format!("{workspace}'s snapshot does not read: {error}"))?;
        stored.version = WORKSPACE_VERSION;
        // A snapshot an earlier build wrote holds its replica; one this
        // build wrote lists its chunks beside it.
        let list = list_name(workspace, snapshot_revision);
        if let Some(list_bytes) = parts.read(&list)? {
            let digests = read_list(&list_bytes)?;
            self.written.insert(list);
            let mut peer = Vec::new();
            for digest in &digests {
                let chunk_name = chunk_name(workspace, digest);
                let chunk = parts.read(&chunk_name)?.ok_or_else(|| {
                    format!("{workspace}'s snapshot lists a chunk that is missing")
                })?;
                if blake3::hash(&chunk).as_bytes() != digest {
                    return Err(format!("a chunk of {workspace}'s snapshot does not read"));
                }
                peer.extend_from_slice(&chunk);
                self.written.insert(chunk_name);
            }
            size = size.saturating_add(peer.len());
            stored.peer = DurablePeer::read(&peer);
            self.chunks.insert((workspace, snapshot_revision), digests);
        } else if stored.peer.layout().len() == 0 {
            return Err(format!(
                "the record names {workspace}'s chunks and their list is missing"
            ));
        }
        let mut whole = true;
        let mut appended = 0;
        let mut journal_revision = None;
        let log = journal_name(workspace, snapshot_revision);
        if let Some(entries) = parts.read(&log)? {
            self.written.insert(log);
            whole = journal::read_whole(&entries);
            appended = entries.len();
            let (replayed, newest) = journal::replay(stored, &entries, WORKSPACE_VERSION, None)
                .map_err(|error| format!("{workspace}'s journal does not read: {error}"))?;
            stored = replayed;
            journal_revision = newest;
        }
        if stored.workspace != workspace {
            return Err(format!("{workspace}'s record holds another workspace"));
        }
        // The next publication goes on with the journal as it was read, so a write after a start
        // costs what it changed; a journal a write cut short is let go with a snapshot first, as
        // nothing after its torn entry would read.
        if whole {
            self.kept.insert(
                workspace,
                Kept {
                    revision: snapshot_revision,
                    written: journal::first_of(&stored)?,
                    snapshot: size,
                    appended,
                },
            );
        }
        Ok((stored, journal_revision))
    }

    /// Write each workspace whose snapshot was brought up as one snapshot of this build's version
    /// with an empty journal beside it, then the index naming them: the index is the commit point
    /// of a change, so a crash at any point leaves either the pair the earlier build wrote, its
    /// journal with the writes no link took yet, or the pair this build wrote. Each file is
    /// replaced whole or not at all ([`Parts::write`]).
    fn write_brought_up(
        &mut self,
        parts: &Parts<'_>,
        record: &mut NativeAuthorityStorage,
        earlier: Vec<Earlier>,
    ) -> Result<(), String> {
        if earlier.is_empty() {
            return Ok(());
        }
        let revision = record
            .revision
            .checked_add(1)
            .ok_or("the record's revision is exhausted")?;
        let mut held = self.index.held.clone();
        for read in earlier {
            let stored = self.fold(parts, read, revision)?;
            self.write_snapshot(parts, stored.workspace, revision, &stored)?;
            held.insert(stored.workspace, revision);
            record.workspaces.insert(stored.workspace, stored);
        }
        self.name_pairs(parts, record, held, revision)
    }

    /// The record the journal the earlier build appended leaves: its snapshot brought up at
    /// `revision`, with what that build wrote kept beside it, and the journal's entries applied.
    fn fold(
        &mut self,
        parts: &Parts<'_>,
        read: Earlier,
        revision: u64,
    ) -> Result<StoredWorkspace, String> {
        let workspace = read.workspace;
        let name = snapshot_name(workspace, revision);
        // The brought-up bytes go to the snapshot this build names, the bytes the earlier build
        // wrote kept beside it: neither is the record's until the index below is.
        let snapshot = parts.bring_up(&name, read.snapshot, read.version)?;
        self.written.insert(name);
        let mut stored: StoredWorkspace = serde_json::from_slice(&snapshot)
            .map_err(|error| format!("{workspace}'s snapshot does not read: {error}"))?;
        stored.version = WORKSPACE_VERSION;
        if let Some(list) = read.list {
            let digests = read_list(&list)?;
            let mut peer = Vec::new();
            for digest in &digests {
                let chunk_name = chunk_name(workspace, digest);
                let chunk = parts.read(&chunk_name)?.ok_or_else(|| {
                    format!("{workspace}'s snapshot lists a chunk that is missing")
                })?;
                if blake3::hash(&chunk).as_bytes() != digest {
                    return Err(format!("a chunk of {workspace}'s snapshot does not read"));
                }
                peer.extend_from_slice(&chunk);
                self.written.insert(chunk_name);
            }
            stored.peer = DurablePeer::read(&peer);
        } else if stored.peer.layout().len() == 0 {
            return Err(format!(
                "the record names {workspace}'s chunks and their list is missing"
            ));
        }
        let unsent = journal::unsent(
            &stored,
            read.version,
            read.held.as_ref(),
            read.entries.as_deref(),
        )
        .map_err(|error| format!("{workspace}'s writes not sent yet do not read: {error}"))?;
        if let Some(entries) = read.entries {
            let (replayed, _) = journal::replay(stored, &entries, read.version, read.held.as_ref())
                .map_err(|error| format!("{workspace}'s journal does not read: {error}"))?;
            stored = replayed;
        }
        self.keep_unsent(parts, &mut stored, read.version, unsent)?;
        if stored.workspace != workspace {
            return Err(format!("{workspace}'s record holds another workspace"));
        }
        Ok(stored)
    }

    /// Keep the writes of this device's own that the earlier build had not sent yet ([`Unsent`])
    /// as frames of `stored`, after those it keeps already: they go out as any write of this
    /// device's does, and the workspace's host takes or refuses each under its rules now, a
    /// refusal reaching the person as any refused write of theirs does. Each comes up as this
    /// build's message with the signature its author made. A write that does not come up stops
    /// the open, saying so, and the pair the earlier build wrote stays as it was, that write in it.
    ///
    /// [`Unsent`]: journal::Unsent
    fn keep_unsent(
        &mut self,
        parts: &Parts<'_>,
        stored: &mut StoredWorkspace,
        version: u32,
        unsent: journal::Unsent,
    ) -> Result<(), String> {
        let workspace = stored.workspace;
        let mut writes = unsent.writes;
        for (hash, taken) in unsent.runs {
            let hex = blake3::Hash::from_bytes(hash).to_hex();
            // Stores kept a run under the second name for a while, and read it from there.
            let names = [
                format!("{workspace}.custody.{hex}"),
                format!("{workspace}.ownership.{hex}"),
            ];
            let mut found = None;
            for name in names {
                if let Some(bytes) = parts.read(&name)? {
                    self.written.insert(name);
                    found = Some(bytes);
                    break;
                }
            }
            let bytes = found.ok_or_else(|| {
                format!(
                    "{workspace} names writes this device made and had not sent yet, kept \
                     beside its record, and they are missing"
                )
            })?;
            let run = journal::run_writes(&bytes, hash)
                .map_err(|error| format!("{workspace}'s writes not sent yet: {error}"))?;
            writes.extend(
                run.into_iter()
                    .skip(usize::try_from(taken).unwrap_or(usize::MAX)),
            );
        }
        writes.extend(unsent.tail);
        for write in writes {
            let message = earlier_message(&write, version).map_err(|error| {
                format!(
                    "{workspace} holds a write this device made and had not sent yet that this \
                     build cannot read ({error}); the workspace stays as the earlier build kept it"
                )
            })?;
            let bytes: std::sync::Arc<[u8]> = postcard::to_stdvec(&message)
                .map_err(|error| error.to_string())?
                .into();
            if !stored.frames.iter().any(|kept| kept.bytes == bytes) {
                stored
                    .frames
                    .push(crate::owner::stored::FrameToSend { bytes });
            }
        }
        Ok(())
    }

    /// Name the pairs just written in the index, the commit point of the record, and let go the
    /// parts it no longer names.
    fn name_pairs(
        &mut self,
        parts: &Parts<'_>,
        record: &mut NativeAuthorityStorage,
        held: BTreeMap<WorkspaceId, u64>,
        revision: u64,
    ) -> Result<(), String> {
        let index = Index {
            version: INDEX_VERSION,
            revision,
            held,
            pending: record.pending.clone(),
        };
        let bytes = serde_json::to_vec(&index).map_err(|error| error.to_string())?;
        parts.write(INDEX_NAME, &bytes)?;
        self.written.insert(INDEX_NAME.to_owned());
        self.index = index;
        record.revision = revision;
        let held = &self.index.held;
        self.chunks
            .retain(|(workspace, revision), _| held.get(workspace) == Some(revision));
        self.prune(parts);
        Ok(())
    }

    /// The record `parts` keeps from `record`, which this store takes as
    /// already published and writes whole: the record a store held before it
    /// kept its parts apart.
    #[must_use]
    pub fn start(record: &NativeAuthorityStorage) -> Self {
        Self {
            index: Index {
                version: INDEX_VERSION,
                revision: record.revision,
                held: BTreeMap::new(),
                pending: record.pending.clone(),
            },
            kept: BTreeMap::new(),
            chunks: BTreeMap::new(),
            written: BTreeSet::new(),
        }
    }

    /// Go on from the replicas `owner` restored from the record [`Self::open`]
    /// read, as they encode themselves: the next write of each appends what
    /// it changed. One whose replica encodes other bytes writes a snapshot
    /// first.
    pub fn resume(&mut self, owner: &super::DeviceWorkspaces) {
        self.kept
            .retain(|workspace, kept| owner.resume_journal(*workspace, &mut kept.written));
    }

    /// The revision of the record as the index last named it.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.index.revision
    }

    /// Every part the record names: a part a store keeps beside these that is
    /// not among them was left by a publication that stopped before its index.
    pub(crate) fn named(&self) -> BTreeSet<String> {
        let mut named = BTreeSet::from([INDEX_NAME.to_owned()]);
        for (workspace, revision) in &self.index.held {
            named.insert(snapshot_name(*workspace, *revision));
            named.insert(journal_name(*workspace, *revision));
            if let Some(digests) = self.chunks.get(&(*workspace, *revision)) {
                named.insert(list_name(*workspace, *revision));
                for digest in digests {
                    named.insert(chunk_name(*workspace, digest));
                }
            }
        }
        named
    }

    /// Make `next` durable as `change` says it changed: the changed
    /// workspace's journal entry appended, or a snapshot where its journal is
    /// due a new one, and the index last.
    ///
    /// # Errors
    /// A part could not be written. Nothing the index names was published then.
    pub fn publish(
        &mut self,
        parts: &Parts<'_>,
        next: &NativeAuthorityStorage,
        change: &Change,
    ) -> Result<(), String> {
        self.publish_indexed(parts, next, change).map(drop)
    }

    /// [`Self::publish`], and whether it wrote the index: `false` when it
    /// appended to a journal alone.
    pub(crate) fn publish_indexed(
        &mut self,
        parts: &Parts<'_>,
        next: &NativeAuthorityStorage,
        change: &Change,
    ) -> Result<bool, String> {
        let changed = match change {
            Change::Workspace { workspace, .. } => Some(*workspace),
            Change::Pending | Change::Released { .. } => None,
        };
        if let Some(workspace) = changed
            && next.holds(workspace)
            && self.append(parts, next, workspace)?
        {
            // The journal's last entry carries the revision: the index names
            // the snapshot only, and is written when a snapshot is.
            self.index.revision = next.revision;
            return Ok(false);
        }
        // A snapshot is written for the workspace that changed, and for every
        // workspace the index has none for yet.
        let mut held = self.index.held.clone();
        held.retain(|workspace, _| next.holds(*workspace));
        self.kept.retain(|workspace, _| next.holds(*workspace));
        let mut writing: Vec<WorkspaceId> = changed
            .filter(|workspace| next.holds(*workspace))
            .into_iter()
            .collect();
        // A workspace this store has no snapshot for yet is written at this
        // revision; one it has is left as it was (its journal carries what it
        // changed).
        for workspace in next.workspaces.keys() {
            if !held.contains_key(workspace) && !writing.contains(workspace) {
                writing.push(*workspace);
            }
        }
        for workspace in writing {
            let stored = next
                .stored(workspace)
                .ok_or("the published workspace is not in the record")?;
            self.write_snapshot(parts, workspace, next.revision, stored)?;
            held.insert(workspace, next.revision);
        }
        // The index names each workspace's snapshot at the revision it was
        // written at, and is the commit point: once it is written, the record
        // holds the change, and the snapshot it named before is not the
        // record's.
        let index = Index {
            version: INDEX_VERSION,
            revision: next.revision,
            held,
            pending: next.pending.clone(),
        };
        let bytes = serde_json::to_vec(&index).map_err(|error| error.to_string())?;
        parts.write(INDEX_NAME, &bytes)?;
        self.written.insert(INDEX_NAME.to_owned());
        self.index = index;
        let held = &self.index.held;
        self.chunks
            .retain(|(workspace, revision), _| held.get(workspace) == Some(revision));
        self.prune(parts);
        Ok(true)
    }

    /// Append what `next` changed of `workspace` to its journal: `false`,
    /// with nothing written, when the publication changes what the index
    /// says, or the journal is due a new snapshot.
    fn append(
        &mut self,
        parts: &Parts<'_>,
        next: &NativeAuthorityStorage,
        workspace: WorkspaceId,
    ) -> Result<bool, String> {
        let Some(stored) = next.stored(workspace) else {
            return Ok(false);
        };
        // The workspaces held and the enrollments in flight are what the index
        // names: a publication that changed either writes the index.
        if self.index.held.len() != next.workspaces.len()
            || next
                .workspaces
                .keys()
                .any(|held_here| !self.index.held.contains_key(held_here))
            || serde_json::to_vec(&next.pending).ok()
                != serde_json::to_vec(&self.index.pending).ok()
        {
            return Ok(false);
        }
        let held_at = self.index.held.get(&workspace).copied();
        let Some(kept) = self.kept.get_mut(&workspace) else {
            return Ok(false);
        };
        if held_at != Some(kept.revision) {
            return Ok(false);
        }
        let (entry, written) = journal::next(&kept.written, stored, next.revision)?;
        let appended = kept.appended.saturating_add(entry.len());
        // A journal past its snapshot is due a new one.
        if appended > kept.snapshot.max(JOURNAL_FLOOR) {
            return Ok(false);
        }
        let name = journal_name(workspace, kept.revision);
        parts.append(&name, &entry, u64::try_from(appended).unwrap_or(u64::MAX))?;
        self.written.insert(name);
        kept.written = written;
        kept.appended = appended;
        Ok(true)
    }

    /// Write `workspace`'s snapshot at `revision`: the chunks of its replica
    /// not kept yet, their list, an empty journal and its fields.
    fn write_snapshot(
        &mut self,
        parts: &Parts<'_>,
        workspace: WorkspaceId,
        revision: u64,
        stored: &StoredWorkspace,
    ) -> Result<(), String> {
        let peer = stored.peer.to_vec();
        let mut digests = Vec::new();
        for range in journal::snapshot_chunks(&peer) {
            let chunk = peer.get(range).unwrap_or_default();
            let digest = *blake3::hash(chunk).as_bytes();
            let name = chunk_name(workspace, &digest);
            if self.written.insert(name.clone())
                && let Err(error) = parts.write(&name, chunk)
            {
                self.written.remove(&name);
                return Err(error);
            }
            digests.push(digest);
        }
        let list = list_name(workspace, revision);
        parts.write(&list, digests.as_flattened())?;
        self.written.insert(list);
        let fields = StoredWorkspace {
            peer: DurablePeer::default(),
            ..stored.clone()
        };
        let snapshot = serde_json::to_vec(&fields).map_err(|error| error.to_string())?;
        let name = snapshot_name(workspace, revision);
        let log = journal_name(workspace, revision);
        // The journal, empty, first: the index names the snapshot only after
        // both are there, and a journal the index does not name is let go.
        parts.write(&log, &[])?;
        self.written.insert(log);
        parts.write(&name, &snapshot)?;
        self.written.insert(name);
        self.kept.insert(
            workspace,
            Kept {
                revision,
                written: journal::first(stored, &snapshot)?,
                snapshot: snapshot.len().saturating_add(peer.len()),
                appended: 0,
            },
        );
        self.chunks.insert((workspace, revision), digests);
        Ok(())
    }

    /// Let go every part the record no longer names: one a workspace was
    /// published over, one a publication stopped before its index wrote, a
    /// chunk no snapshot lists any more, and the parts of a workspace this
    /// device released.
    fn prune(&mut self, parts: &Parts<'_>) {
        let named = self.named();
        let gone: Vec<String> = self
            .written
            .iter()
            .filter(|name| !named.contains(*name))
            .cloned()
            .collect();
        for name in gone {
            if let Err(error) = parts.remove(&name) {
                tracing::warn!(%error, part = %name, "a record part no longer named was kept");
                continue;
            }
            self.written.remove(&name);
        }
    }
}

/// The version a snapshot's bytes name.
#[cfg(not(target_arch = "wasm32"))]
fn stored_version(name: &str, bytes: &[u8]) -> Result<u32, String> {
    super::stored::format::stored_version(bytes).map_err(|error| format!("{name}: {error}"))
}

/// The version a snapshot's bytes name, which a page reads as they are: its
/// store kept no layout older than its build reads.
#[cfg(target_arch = "wasm32")]
fn stored_version(name: &str, bytes: &[u8]) -> Result<u32, String> {
    #[derive(Deserialize)]
    struct Versioned {
        version: u32,
    }
    serde_json::from_slice::<Versioned>(bytes)
        .map(|entry| entry.version)
        .map_err(|error| format!("{name}: {error}"))
}

/// The index `parts` keeps, or `None` when no record is kept yet.
fn read_index(parts: &Parts<'_>) -> Result<Option<Index>, String> {
    let Some(bytes) = parts.read(INDEX_NAME)? else {
        return Ok(None);
    };
    let index: Index = serde_json::from_slice(&bytes)
        .map_err(|error| format!("the workspaces' index does not read: {error}"))?;
    if !(OLDEST_INDEX..=INDEX_VERSION).contains(&index.version) {
        return Err(format!(
            "the workspaces' index is version {}, and this build reads versions \
             {OLDEST_INDEX} to {INDEX_VERSION}",
            index.version
        ));
    }
    Ok(Some(index))
}

/// The digests a snapshot's list of chunks holds, in order.
fn read_list(bytes: &[u8]) -> Result<Vec<[u8; DIGEST]>, String> {
    let (digests, rest) = bytes.as_chunks::<DIGEST>();
    if !rest.is_empty() {
        return Err("a snapshot's list of chunks does not read".into());
    }
    Ok(digests.to_vec())
}

/// `bytes`, a message a build of owner workspace document `version` kept to send, as this build's
/// message, with the signature its author made. The released build, of version 7, kept it before
/// own records went; the builds of version 8 to 10 that followed kept it in that layout, before
/// claims named a call, or as this build writes it, each read whole and the oldest first.
fn earlier_message(bytes: &[u8], version: u32) -> Result<crate::NeighbourMsg, String> {
    let before_own = crate::state::frame_before_own_removal(bytes);
    if version == journal::OLDEST_LAYOUT {
        return before_own;
    }
    before_own
        .or_else(|_| crate::state::frame_before_call(bytes))
        .or_else(
            |_| match postcard::take_from_bytes::<crate::NeighbourMsg>(bytes) {
                Ok((message, [])) => Ok(message),
                Ok(_) => Err("trailing bytes after the message".into()),
                Err(error) => Err(error.to_string()),
            },
        )
}

pub(crate) fn snapshot_name(workspace: WorkspaceId, revision: u64) -> String {
    format!("w{workspace}.{revision}")
}

pub(crate) fn journal_name(workspace: WorkspaceId, revision: u64) -> String {
    format!("l{workspace}.{revision}")
}

pub(crate) fn list_name(workspace: WorkspaceId, revision: u64) -> String {
    format!("k{workspace}.{revision}")
}

pub(crate) fn chunk_name(workspace: WorkspaceId, digest: &[u8; DIGEST]) -> String {
    format!(
        "c{workspace}.{}",
        blake3::Hash::from_bytes(*digest).to_hex()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owner::stored::StoredWorkspace;
    use crate::owner::{Change, NativeAuthorityStorage};
    use ed25519_dalek::SigningKey;
    use serde::Serialize;
    use std::sync::Mutex;

    /// A backend keeping the record's files in memory, and what was written to them.
    #[derive(Debug, Default)]
    struct Memory {
        files: std::sync::Arc<Mutex<BTreeMap<std::path::PathBuf, Vec<u8>>>>,
        appended: std::sync::Arc<Mutex<usize>>,
        replaced: Mutex<Vec<std::path::PathBuf>>,
        /// The bytes every file written whole held.
        rewritten: Mutex<usize>,
        /// The file a write fails on, as a publication that stopped before it.
        fail: Mutex<Option<std::path::PathBuf>>,
    }

    impl crate::store::Backend for Memory {
        fn read(&self, path: &std::path::Path) -> std::io::Result<Vec<u8>> {
            self.files
                .lock()
                .map_err(|error| std::io::Error::other(error.to_string()))?
                .get(path)
                .cloned()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
        }

        fn open_read(
            &self,
            path: &std::path::Path,
        ) -> std::io::Result<Box<dyn crate::store::ReadAt>> {
            Ok(Box::new(std::io::Cursor::new(self.read(path)?)))
        }

        fn list(&self, dir: &std::path::Path) -> std::io::Result<Vec<(std::path::PathBuf, bool)>> {
            Ok(self
                .files
                .lock()
                .map_err(|error| std::io::Error::other(error.to_string()))?
                .keys()
                .filter(|path| path.starts_with(dir))
                .map(|path| (path.clone(), false))
                .collect())
        }

        fn is_dir(&self, _: &std::path::Path) -> bool {
            false
        }

        fn is_file(&self, path: &std::path::Path) -> bool {
            self.files
                .lock()
                .is_ok_and(|files| files.contains_key(path))
        }

        fn create_dir_all(&self, _: &std::path::Path) -> std::io::Result<()> {
            Ok(())
        }

        fn open_append(
            &self,
            path: &std::path::Path,
        ) -> std::io::Result<Box<dyn crate::store::Appender>> {
            self.files
                .lock()
                .map_err(|error| std::io::Error::other(error.to_string()))?
                .entry(path.to_path_buf())
                .or_default();
            Ok(Box::new(Appending {
                files: std::sync::Arc::clone(&self.files),
                appended: std::sync::Arc::clone(&self.appended),
                path: path.to_path_buf(),
            }))
        }

        fn create(&self, path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
            self.replace(path, bytes)
        }

        fn replace(&self, path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
            let failed = {
                let mut fail = self
                    .fail
                    .lock()
                    .map_err(|error| std::io::Error::other(error.to_string()))?;
                if fail.as_deref() == Some(path) {
                    *fail = None;
                    true
                } else {
                    false
                }
            };
            if failed {
                return Err(std::io::Error::other(format!(
                    "{} is not written",
                    path.display()
                )));
            }
            self.replaced
                .lock()
                .map_err(|error| std::io::Error::other(error.to_string()))?
                .push(path.to_path_buf());
            {
                let mut rewritten = self
                    .rewritten
                    .lock()
                    .map_err(|error| std::io::Error::other(error.to_string()))?;
                *rewritten = rewritten.saturating_add(bytes.len());
            }
            self.files
                .lock()
                .map_err(|error| std::io::Error::other(error.to_string()))?
                .insert(path.to_path_buf(), bytes.to_vec());
            Ok(())
        }

        fn truncate(&self, path: &std::path::Path, len: u64) -> std::io::Result<()> {
            self.files
                .lock()
                .map_err(|error| std::io::Error::other(error.to_string()))?
                .get_mut(path)
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?
                .truncate(usize::try_from(len).unwrap_or(usize::MAX));
            Ok(())
        }

        fn rename(&self, from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
            let bytes = self.read(from)?;
            self.files
                .lock()
                .map_err(|error| std::io::Error::other(error.to_string()))?
                .remove(from);
            self.replace(to, &bytes)
        }

        fn remove(&self, path: &std::path::Path) -> std::io::Result<()> {
            self.files
                .lock()
                .map_err(|error| std::io::Error::other(error.to_string()))?
                .remove(path)
                .map(drop)
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
        }

        fn remove_all(&self, _: &std::path::Path) -> std::io::Result<()> {
            Ok(())
        }

        fn sync_dir(&self, _: &std::path::Path) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Appending {
        files: std::sync::Arc<Mutex<BTreeMap<std::path::PathBuf, Vec<u8>>>>,
        appended: std::sync::Arc<Mutex<usize>>,
        path: std::path::PathBuf,
    }

    impl crate::store::Appender for Appending {
        fn append(&self, bytes: &[u8]) -> std::io::Result<()> {
            {
                let mut appended = self
                    .appended
                    .lock()
                    .map_err(|error| std::io::Error::other(error.to_string()))?;
                *appended = appended.saturating_add(bytes.len());
            }
            self.files
                .lock()
                .map_err(|error| std::io::Error::other(error.to_string()))?
                .entry(self.path.clone())
                .or_default()
                .extend_from_slice(bytes);
            Ok(())
        }

        fn truncate(&self, len: u64) -> std::io::Result<()> {
            if let Ok(mut files) = self.files.lock()
                && let Some(file) = files.get_mut(&self.path)
            {
                file.truncate(usize::try_from(len).unwrap_or(usize::MAX));
            }
            Ok(())
        }

        fn sync(&self, _: u64) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// The parts `memory` holds, by name.
    fn parts<'a>(memory: &'a Memory) -> Parts<'a> {
        Parts::new(memory, std::path::Path::new(""))
    }

    /// The names of the parts `memory` holds, with their bytes.
    fn names(memory: &Memory) -> BTreeMap<String, Vec<u8>> {
        memory
            .files
            .lock()
            .expect("the parts stand")
            .iter()
            .filter_map(|(path, bytes)| Some((name_of(path)?, bytes.clone())))
            .collect()
    }

    /// The part `path` is, the inverse of [`file_of`].
    fn name_of(path: &std::path::Path) -> Option<String> {
        let name = path.file_name()?.to_str()?;
        if name == "index.json" {
            return Some(INDEX_NAME.to_owned());
        }
        let (stem, extension) = name.rsplit_once('.')?;
        let prefix = match extension {
            "json" => 'w',
            "log" => 'l',
            "chunks" => 'k',
            "chunk" => 'c',
            _ => return None,
        };
        Some(format!("{prefix}{stem}"))
    }

    fn certificate() -> Result<tilo_user_identity::DeviceCert, String> {
        let root = SigningKey::from_bytes(&[1; 32]);
        let key = SigningKey::from_bytes(&[2; 32]);
        let mut cert = tilo_user_identity::DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key.verifying_key().to_bytes(),
            device_label: "A's desktop".into(),
            capabilities: tilo_user_identity::DeviceCapabilities::primary(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut cert, &root)
            .map_err(|error| error.to_string())?;
        Ok(cert)
    }

    fn workspace_resource(
        workspace: WorkspaceId,
        peer: &[u8],
        revision: u64,
    ) -> Result<NativeAuthorityStorage, String> {
        let cert = certificate()?;
        let stored = StoredWorkspace {
            version: crate::owner::stored::WORKSPACE_VERSION,
            workspace,
            workspace_host: cert.clone(),
            device: cert,
            enrollment: None,
            vouched: None,
            host_hint: None,
            peer: crate::owner::stored::DurablePeer::read(peer),
            generation: 0,
            continuity: 0,
            frames: crate::owner::stored::Frames::default(),
        };
        let mut record = NativeAuthorityStorage {
            revision,
            ..NativeAuthorityStorage::default()
        };
        record.workspaces.insert(workspace, stored);
        Ok(record)
    }

    /// The peer bytes of a record's one workspace.
    fn peer_of(record: &NativeAuthorityStorage, workspace: WorkspaceId) -> Result<Vec<u8>, String> {
        Ok(record
            .stored(workspace)
            .ok_or("the record holds no such workspace")?
            .peer
            .to_vec())
    }

    /// `condition`, or the message as the test's failure.
    fn check(
        condition: bool,
        message: impl Into<String>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if condition {
            Ok(())
        } else {
            Err(message.into().into())
        }
    }

    #[test]
    fn a_publication_appends_what_it_changed_and_a_reopen_reads_the_record()
    -> Result<(), Box<dyn std::error::Error>> {
        let workspace = WorkspaceId::from_u128(7);
        let memory = Memory::default();
        let parts = parts(&memory);
        let first = workspace_resource(workspace, b"page-one", 1)?;
        let mut journaled = Journaled::start(&first);
        journaled.publish(
            &parts,
            &first,
            &Change::Workspace {
                workspace,
                shown: false,
            },
        )?;
        check(
            memory
                .replaced
                .lock()
                .map_err(|error| error.to_string())?
                .iter()
                .any(|path| path == &parts.path(INDEX_NAME)),
            "the first publication writes the index",
        )?;
        check(
            *memory.appended.lock().map_err(|error| error.to_string())? == 0,
            "nothing to append yet",
        )?;

        let second = workspace_resource(workspace, b"page-onepage-two", 2)?;
        *memory.appended.lock().map_err(|error| error.to_string())? = 0;
        let replaced_before = memory
            .replaced
            .lock()
            .map_err(|error| error.to_string())?
            .len();
        journaled.publish(
            &parts,
            &second,
            &Change::Workspace {
                workspace,
                shown: false,
            },
        )?;
        let appended = *memory.appended.lock().map_err(|error| error.to_string())?;
        check(appended > 0, "the second publication appends its change")?;
        check(
            appended < 256,
            format!("only what changed crosses: {appended} bytes"),
        )?;
        check(
            memory
                .replaced
                .lock()
                .map_err(|error| error.to_string())?
                .len()
                == replaced_before,
            "nothing is rewritten, only appended",
        )?;

        // The page restarts and reads what it kept.
        let (mut reopened_journal, reopened) =
            Journaled::open(&parts)?.ok_or("the record is not kept")?;
        check(
            peer_of(&reopened, workspace)? == peer_of(&second, workspace)?,
            "the record is what was kept",
        )?;
        check(reopened.revision() == 2, "the revision was kept")?;

        let third = workspace_resource(workspace, b"page-onepage-twopage-three", 3)?;
        *memory.appended.lock().map_err(|error| error.to_string())? = 0;
        reopened_journal.publish(
            &parts,
            &third,
            &Change::Workspace {
                workspace,
                shown: false,
            },
        )?;
        check(
            *memory.appended.lock().map_err(|error| error.to_string())? < 256,
            "the journal continues from what was kept",
        )?;
        let read = Journaled::open(&parts)?.ok_or("the record is not kept")?.1;
        check(
            peer_of(&read, workspace)? == peer_of(&third, workspace)?,
            "the appended record reads back",
        )?;
        check(read.revision() == 3, "the appended revision reads back")?;
        Ok(())
    }

    #[test]
    fn a_released_workspace_leaves_no_part_behind() -> Result<(), Box<dyn std::error::Error>> {
        let workspace = WorkspaceId::from_u128(9);
        let memory = Memory::default();
        let parts = parts(&memory);
        let record = workspace_resource(workspace, b"page", 1)?;
        let mut journaled = Journaled::start(&record);
        journaled.publish(
            &parts,
            &record,
            &Change::Workspace {
                workspace,
                shown: false,
            },
        )?;
        let empty = NativeAuthorityStorage::default();
        journaled.publish(&parts, &empty, &Change::Released { workspace })?;
        check(
            Journaled::open(&parts)?
                .ok_or("the record is not kept")?
                .1
                .is_empty(),
            "the record holds no workspace after a release",
        )?;
        check(
            names(&memory)
                .iter()
                .all(|(name, bytes)| name == INDEX_NAME || bytes.is_empty()),
            "every part of the released workspace is let go",
        )?;
        Ok(())
    }

    /// One run of an entry's bytes, as builds of version 8 to 10 framed it.
    #[derive(Serialize)]
    enum Run {
        Copy { from: u64, len: u64 },
        Bytes(#[serde(with = "serde_bytes")] Vec<u8>),
    }

    /// A stretch of ownership's writes the snapshot held.
    #[derive(Serialize)]
    enum HeldStretch {
        Kept { from: u32, len: u32 },
    }

    /// The server's answer to a document's writes: what it took, what it refused and the last
    /// order it gave, as those builds kept it.
    type Answer = ((String, String), Option<(u64, u64, Option<u64>)>);

    /// An entry of version 10, whose frames went apart from the fields.
    #[derive(Serialize)]
    struct Appended {
        revision: u64,
        fields: Vec<Run>,
        answered: Vec<Answer>,
        unanswered: Vec<(Vec<u8>, bool)>,
        writes: [Vec<HeldStretch>; 3],
        frames: Vec<()>,
        head: Vec<Run>,
        documents: Vec<()>,
        tail: Vec<Run>,
    }

    /// An entry of version 8 or 9, whose frames were among the fields.
    #[derive(Serialize)]
    struct AppendedBeforeFrames {
        revision: u64,
        fields: Vec<Run>,
        answered: Vec<Answer>,
        unanswered: Vec<(Vec<u8>, bool)>,
        writes: [Vec<HeldStretch>; 3],
        head: Vec<Run>,
        documents: Vec<()>,
        tail: Vec<Run>,
    }

    /// `entry` framed with its length and digest, as a journal holds it.
    fn framed(entry: &impl Serialize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let payload = postcard::to_allocvec(entry)?;
        let mut framed = u32::try_from(payload.len())?.to_le_bytes().to_vec();
        framed.extend_from_slice(blake3::hash(&payload).as_bytes());
        framed.extend_from_slice(&payload);
        Ok(framed)
    }

    /// A frame a version 8 or 9 entry adds to what the device keeps, among the fields.
    const ADDED_FRAME: &[u8] = b",\"frames\":[{\"bytes\":\"AQEB\"}]}";

    /// The golden entries of the builds whose journal this one replays, by the version they name.
    const EARLIER: [(u32, &str); 4] = [
        (
            7,
            include_str!("../../golden/owner-workspace-document/v7.hex"),
        ),
        (
            8,
            include_str!("../../golden/owner-workspace-document/v8.hex"),
        ),
        (
            9,
            include_str!("../../golden/owner-workspace-document/v9.hex"),
        ),
        (
            10,
            include_str!("../../golden/owner-workspace-document/v10.hex"),
        ),
    ];

    /// The entry a version `version` build appended beside `golden`, whose replica `held` is:
    /// a delta of the fields that build split from the snapshot (the snapshot's own, without its
    /// replica, the ownership last) that moves the generation to 7 and, before version 10, adds
    /// [`ADDED_FRAME`], which its fields carried then. With `answered` it carries the server's
    /// answer to a document's writes and a write it had not answered.
    fn earlier_entry(
        version: u32,
        golden: &[u8],
        held: &StoredWorkspace,
        answered: bool,
    ) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut split: serde_json::Value = serde_json::from_slice(golden)?;
        split["peer"] = serde_json::to_value(crate::owner::stored::DurablePeer::default())?;
        let split = serde_json::to_vec(&split)?;
        let generation = b"\"generation\":1,";
        let at = split
            .windows(generation.len())
            .position(|window| window == generation)
            .ok_or("the split names its generation")?
            .saturating_add(b"\"generation\":".len());
        let wide = |len: usize| u64::try_from(len).unwrap_or(u64::MAX);
        let fields = vec![
            Run::Copy {
                from: 0,
                len: wide(at),
            },
            Run::Bytes(b"7".to_vec()),
            Run::Copy {
                from: wide(at.saturating_add(1)),
                len: wide(split.len().saturating_sub(at).saturating_sub(2)),
            },
            Run::Bytes(if version < 10 { ADDED_FRAME } else { b"}" }.to_vec()),
        ];
        let replica = |parts: &[std::sync::Arc<[u8]>]| {
            let len: usize = parts.iter().map(|part| part.len()).sum();
            if len == 0 {
                Vec::new()
            } else {
                vec![Run::Copy {
                    from: 0,
                    len: wide(len),
                }]
            }
        };
        let layout = held.peer.layout();
        let (answered, unanswered) = if answered {
            (
                vec![(
                    ("so.tilo.notes".into(), "plan".into()),
                    Some((3, 1, Some(2))),
                )],
                vec![(vec![7; 64], true)],
            )
        } else {
            (Vec::new(), Vec::new())
        };
        let writes = [
            vec![HeldStretch::Kept { from: 0, len: 0 }],
            Vec::new(),
            Vec::new(),
        ];
        if version < 10 {
            return framed(&AppendedBeforeFrames {
                revision: 2,
                fields,
                answered,
                unanswered,
                writes,
                head: replica(&layout.head),
                documents: Vec::new(),
                tail: replica(&layout.tail),
            });
        }
        framed(&Appended {
            revision: 2,
            fields,
            answered,
            unanswered,
            writes,
            frames: Vec::new(),
            head: replica(&layout.head),
            documents: Vec::new(),
            tail: replica(&layout.tail),
        })
    }

    /// A record an earlier build kept: its snapshot, holding the ownership a build before the one
    /// path kept, and an entry that build appended beside it.
    struct EarlierRecord {
        parts: Memory,
        workspace: WorkspaceId,
        /// The replica the snapshot held, which the entry leaves as it was.
        peer: Vec<u8>,
    }

    /// What the released build, of version 7, appended beside [`EARLIER`]'s version 7 snapshot,
    /// written by that build's own journal: an entry that moves the generation to 7 and carries the
    /// server's answer to a document's writes.
    const RELEASED_JOURNAL: &str = include_str!("../../golden/owner-workspace-journal/v7.hex");

    /// `hex`, bytes as a golden file holds them.
    fn golden_bytes(hex: &str) -> Result<Vec<u8>, std::num::ParseIntError> {
        hex.split_whitespace()
            .map(|byte| u8::from_str_radix(byte, 16))
            .collect()
    }

    /// [`EarlierRecord`] as a version `version` build kept it from `golden`, its entry carrying
    /// the server's answer to a document's writes when `answered` says so.
    fn earlier_record(
        version: u32,
        golden: &str,
        answered: bool,
    ) -> Result<EarlierRecord, Box<dyn std::error::Error>> {
        let golden = golden_bytes(golden)?;
        let workspace = WorkspaceId::parse("40267648-f762-4c8d-89ad-c5ab27aa13b8")
            .ok_or("the golden entry's workspace")?;
        let memory = Memory::default();
        let files = parts(&memory);
        let mut held = serde_json::Map::new();
        held.insert(workspace.to_string(), 1.into());
        let index = serde_json::to_vec(&serde_json::json!({
            "version": INDEX_VERSION,
            "revision": 1,
            "held": held
        }))?;
        files.write(INDEX_NAME, &index)?;
        files.write(&snapshot_name(workspace, 1), &golden)?;
        let held: StoredWorkspace = serde_json::from_slice(&golden)?;
        check(held.generation == 1, "the golden entry is of generation 1")?;
        check(held.frames.is_empty(), "the golden entry keeps no frame")?;
        files.write(
            &journal_name(workspace, 1),
            &if version == 7 {
                golden_bytes(RELEASED_JOURNAL)?
            } else {
                earlier_entry(version, &golden, &held, answered)?
            },
        )?;
        let peer = held.peer.to_vec();
        Ok(EarlierRecord {
            parts: memory,
            workspace,
            peer,
        })
    }

    /// The frames `stored` keeps, as their bytes.
    fn frames_of(stored: &StoredWorkspace) -> Vec<Vec<u8>> {
        stored
            .frames
            .iter()
            .map(|frame| frame.bytes.to_vec())
            .collect()
    }

    /// Records builds of version 7 to 10 kept open with the entry each appended beside its
    /// snapshot. A device that updates with writes still in its journal keeps them: this build
    /// reads the change, the frames a build of version 8 or 9 kept among the fields included, the
    /// ownership gone with any answer an entry carried, and its next publication writes a
    /// snapshot of its own layout. Version 7's entry is the one the released build wrote.
    #[test]
    fn a_record_an_earlier_build_kept_opens_with_its_journal()
    -> Result<(), Box<dyn std::error::Error>> {
        for (version, golden) in EARLIER {
            for answered in [false, true] {
                opens_with_its_journal(version, golden, answered)
                    .map_err(|error| format!("version {version}, answered {answered}: {error}"))?;
            }
        }
        Ok(())
    }

    /// The record [`earlier_record`] makes of `version` and `golden` opens with its entry's change.
    fn opens_with_its_journal(
        version: u32,
        golden: &str,
        answered: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let EarlierRecord {
            parts: memory,
            workspace,
            peer,
        } = earlier_record(version, golden, answered)?;
        let parts = parts(&memory);
        let (mut journaled, read) = Journaled::open(&parts)?.ok_or("the record is not kept")?;
        let stored = read.stored(workspace).ok_or("the journal's workspace")?;
        check(stored.generation == 7, "the entry's change is read")?;
        let expected = if (8..10).contains(&version) {
            vec![vec![1, 1, 1]]
        } else {
            Vec::new()
        };
        check(
            frames_of(stored) == expected,
            "the frames the entry kept are the device's",
        )?;
        check(
            stored.version == crate::owner::stored::WORKSPACE_VERSION,
            "the record reads as this build's",
        )?;
        check(
            peer_of(&read, workspace)? == peer,
            "the replica is the snapshot's",
        )?;

        journaled.publish(
            &parts,
            &read,
            &Change::Workspace {
                workspace,
                shown: false,
            },
        )?;
        let again = Journaled::open(&parts)?.ok_or("the record is not kept")?.1;
        let reopened = again.stored(workspace).ok_or("the workspace is kept")?;
        check(
            reopened.generation == 7 && frames_of(reopened) == expected,
            "the next publication keeps what the entry changed",
        )?;
        let (_, kept_now) = names(&memory)
            .into_iter()
            .filter(|(name, _)| name.starts_with('w'))
            .next_back()
            .ok_or("a snapshot is kept")?;
        check(
            crate::owner::stored::format::stored_version(&kept_now)?
                == crate::owner::stored::WORKSPACE_VERSION
                && !String::from_utf8_lossy(&kept_now).contains("\"publication\""),
            "the next publication writes a snapshot of this build's layout, without ownership",
        )?;
        Ok(())
    }

    /// A store that stopped after writing the pair it brings a workspace up with, before the index
    /// named it, opens again from the pair the earlier build wrote, the entry that build appended
    /// read: no acknowledged write is lost to an update.
    #[test]
    fn an_open_that_stops_before_naming_the_brought_up_pair_reads_the_journal()
    -> Result<(), Box<dyn std::error::Error>> {
        let (version, golden) = EARLIER[3];
        let EarlierRecord {
            parts: memory,
            workspace,
            ..
        } = earlier_record(version, golden, false)?;
        let parts = parts(&memory);
        memory
            .fail
            .lock()
            .map_err(|error| error.to_string())?
            .replace(parts.path(INDEX_NAME));
        check(
            Journaled::open(&parts).is_err(),
            "the open stops where the index is written",
        )?;
        let (pair_written, index_names_earlier) = {
            let kept = names(&memory);
            let pair_written = kept
                .get(&snapshot_name(workspace, 2))
                .is_some_and(|snapshot| !snapshot.is_empty())
                && kept
                    .get(&journal_name(workspace, 2))
                    .is_some_and(Vec::is_empty);
            let index: Index =
                serde_json::from_slice(kept.get(INDEX_NAME).ok_or("the index is kept")?)?;
            let index_names_earlier = index.held.get(&workspace) == Some(&1);
            drop(kept);
            (pair_written, index_names_earlier)
        };
        check(
            pair_written,
            "the brought-up pair is written before the index",
        )?;
        check(
            index_names_earlier,
            "the index still names the pair the earlier build wrote",
        )?;
        let (_, read) = Journaled::open(&parts)?.ok_or("the record is not kept")?;
        check(
            read.stored(workspace).map(|stored| stored.generation) == Some(7),
            "the entry's change reads on",
        )?;
        Ok(())
    }

    /// What the released build kept of a workspace this device wrote to twice and sent neither
    /// write of: its snapshot, holding the first among the writes it had not sent, and the entry
    /// that build appended, holding the second, which claimed a resource as the device's own.
    const RELEASED_UNSENT: &str =
        include_str!("../../golden/owner-workspace-journal/v7-unsent.parts");

    /// The parts [`RELEASED_UNSENT`] holds, each as `PART name`, its bytes and `END`.
    fn released_unsent() -> Result<Memory, Box<dyn std::error::Error>> {
        let memory = Memory::default();
        let files = parts(&memory);
        let mut lines = RELEASED_UNSENT.lines();
        while let Some(line) = lines.next() {
            let name = line
                .strip_prefix("PART ")
                .ok_or("a part starts with its name")?;
            let hex: Vec<&str> = lines.by_ref().take_while(|line| *line != "END").collect();
            files.write(name, &golden_bytes(&hex.join(" "))?)?;
        }
        let workspace = WorkspaceId::parse("40267648-f762-4c8d-89ad-c5ab27aa13b8")
            .ok_or("the golden entry's workspace")?;
        let mut held = serde_json::Map::new();
        held.insert(workspace.to_string(), 1.into());
        files.write(
            INDEX_NAME,
            &serde_json::to_vec(&serde_json::json!({
                "version": INDEX_VERSION,
                "revision": 1,
                "held": held
            }))?,
        )?;
        Ok(memory)
    }

    /// The payload of the document write `frame` sends, and whether it claims a resource.
    fn sent_write(frame: &[u8]) -> Result<(Vec<u8>, bool), Box<dyn std::error::Error>> {
        let message: crate::NeighbourMsg = postcard::from_bytes(frame)?;
        let crate::NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } = message
        else {
            return Err("the write is a document's".into());
        };
        check(
            app_id == "so.tilo.notes" && document_id == "plan",
            "the write keeps its document",
        )?;
        let collab_types::DocumentMutation::Incremental(payload) =
            collab_types::DocumentMutation::decode(&envelope.payload)?
        else {
            return Err("the write is a change".into());
        };
        Ok((
            payload,
            frame.windows(13).any(|run| run == b"settings.root"),
        ))
    }

    /// A device on the released build that updates before it sent what it wrote keeps those
    /// writes: they open as its own, waiting to be sent the way this build sends any, and the host
    /// judges them under today's rules. The claim the second made is not carried, because this
    /// build no longer claims resources by a write.
    #[test]
    fn writes_the_released_build_had_not_sent_open_waiting_to_be_sent()
    -> Result<(), Box<dyn std::error::Error>> {
        let memory = released_unsent()?;
        let parts = parts(&memory);
        let (mut journaled, read) = Journaled::open(&parts)?.ok_or("the record is not kept")?;
        let (&workspace, stored) = read
            .workspaces
            .iter()
            .next()
            .ok_or("the workspace is kept")?;
        let sent = stored
            .frames
            .iter()
            .map(|frame| sent_write(&frame.bytes))
            .collect::<Result<Vec<_>, _>>()?;
        check(
            sent == vec![(b"first".to_vec(), false), (b"second".to_vec(), false)],
            "both writes wait to be sent, in the order they were made",
        )?;

        journaled.publish(
            &parts,
            &read,
            &Change::Workspace {
                workspace,
                shown: false,
            },
        )?;
        let again = Journaled::open(&parts)?.ok_or("the record is not kept")?.1;
        check(
            again.stored(workspace).map(frames_of) == Some(frames_of(stored)),
            "the writes still wait once this build has written its own snapshot",
        )?;
        Ok(())
    }

    /// A write the released build had not sent that this build cannot read stops the open in
    /// plain words, and the record stays as that build kept it: the write is never dropped.
    #[test]
    fn a_write_not_sent_that_does_not_read_keeps_the_earlier_record()
    -> Result<(), Box<dyn std::error::Error>> {
        let memory = released_unsent()?;
        let parts = parts(&memory);
        let snapshot_name = {
            let kept = names(&memory);
            kept.keys()
                .find(|name| name.starts_with('w'))
                .cloned()
                .ok_or("a snapshot is kept")?
        };
        // The journal's entry splices the snapshot's bytes where they stand, so the write is
        // spoiled in place: its leading bytes become ones no message starts with.
        let mut snapshot = parts.read(&snapshot_name)?.ok_or("the snapshot")?;
        let held: serde_json::Value = serde_json::from_slice(&snapshot)?;
        let first = held
            .pointer("/publication/entries/0/bytes")
            .and_then(serde_json::Value::as_str)
            .ok_or("the snapshot holds the first write")?;
        let at = snapshot
            .windows(first.len())
            .position(|run| run == first.as_bytes())
            .ok_or("the write stands in the snapshot")?;
        snapshot[at..at + 8].copy_from_slice(b"////////");
        parts.write(&snapshot_name, &snapshot)?;
        let before = names(&memory);

        let Err(error) = Journaled::open(&parts) else {
            return Err("the record opens without the write".into());
        };
        check(
            error.contains("had not sent yet")
                && error.contains("stays as the earlier build kept it"),
            format!("the refusal says what is kept: {error}"),
        )?;
        // The open may write the pair it brings the workspace up with before it reads the entry
        // and stops: the index, which is part of what the earlier build wrote, still names the
        // earlier pair, so every part that build wrote stands as it did.
        let after = names(&memory);
        check(
            before
                .iter()
                .all(|(name, bytes)| after.get(name) == Some(bytes)),
            "every part the earlier build wrote stays",
        )?;
        Ok(())
    }
}
