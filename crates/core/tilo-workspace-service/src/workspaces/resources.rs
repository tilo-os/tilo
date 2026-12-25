//! A workspace's resources, as the framework's one store keeps them ([`tilo_resource_store`]).
//!
//! Every resource of a workspace is in a document the store placed, one reader set to a
//! document, and a write of one is a member's signed write of that document, sealed for its
//! reader set like any write of an app's document. The host takes such a write into its store
//! ([`Store::receive`]), which decides it against the declared types and the writer's leave and
//! indexes what it changed in the same call: the store's index is the only one there is.
//!
//! A write is answered once what it changed is in the workspace's change log
//! ([`super::change_log`]), flushed together with every write waiting at the same time; it
//! touches no document file and no snapshot. The store keeps its documents in the workspace's
//! own directory (`<workspace>/store`), written there apart from the writes ([`Compaction`]):
//! each document in `docs`, and the index's snapshot of it in `index`, with the heads it was
//! taken at and where the log's newest record it holds ends, each file written whole beside
//! the old one and put in its place. A start reads the snapshot of each document
//! ([`Store::restore`]), takes in what the log kept past it, and reads a document itself only
//! when a write or a member's change needs it; a document whose snapshot is missing or does not
//! read is read whole ([`Store::load`]). A document nobody wrote for a while leaves memory once
//! its file holds it ([`Store::evict`]). A service stopped at any moment starts on what it
//! answered.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tilo_action_policy::ActingPolicy as _;
#[cfg(feature = "apps")]
use tilo_lock::MutexRecover as _;
use tracing::Instrument as _;

use automerge::{Automerge, Change as AmChange, ChangeHash, ROOT, ReadDoc as _};
use collab_types::is_store_document;
use tilo_resource_store::{Admit, Received, Refusal, Schema, Store};

use super::change_log::{self, ChangeLog, Position};
#[cfg(any(feature = "apps", feature = "agents"))]
use super::wanted_keys::write_with_keys;
use super::wanted_keys::{Unkept, WantedKeys};
use super::{HostedWorkspace, Workspaces};
use key_group::KeysNow;
use verb_grants::VerbGrants;

/// Why a command of this device's own roles on an app's record did not carry out
/// ([`Workspaces::record_command`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordFailure {
    /// The store or the workspace refused a write, saying why: what was written before it
    /// stands.
    Refused(String),
    /// The command could not be carried out at all.
    Failed(String),
}

/// Where a workspace's store keeps its documents, under the workspace's directory.
const STORE: &str = "store";
const DOCS: &str = "docs";
const INDEX: &str = "index";
/// How long a document nobody wrote stays in memory.
const IDLE: Duration = Duration::from_secs(300);
/// Clean documents kept in memory at most; older clean ones leave memory after compaction so
/// bulk ingest (handing a large workspace over) stays bounded in RAM instead of pinning every
/// document for [`IDLE`].
const MAX_RESIDENT_DOCS: usize = 4;

/// Process-wide cache of compiled store declarations (`Schema`, type owners, reader rules),
/// keyed by the surfaces instance, revision, and declared `(app, surface_hash)` sets.
/// Lets thousands of hosted workspaces share one `Arc<Schema>` with zero per-workspace duplication.
static COMPILED_SCHEMAS: std::sync::LazyLock<
    std::sync::Mutex<
        std::collections::HashMap<[u8; 32], tilo_resource_store::CompiledDeclarations>,
    >,
> = std::sync::LazyLock::new(Default::default);

fn compiled_schema_key(
    surfaces: &collab_types::app_surface::Surfaces,
    named: u64,
    declared: &BTreeMap<String, [u8; 32]>,
    declared_ran: &BTreeSet<(String, [u8; 32])>,
) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&(std::ptr::from_ref(surfaces) as usize).to_le_bytes());
    hasher.update(&named.to_le_bytes());
    hasher.update(&(declared.len() as u64).to_le_bytes());
    for (app, hash) in declared {
        hasher.update(&(app.len() as u64).to_le_bytes());
        hasher.update(app.as_bytes());
        hasher.update(hash);
    }
    hasher.update(&(declared_ran.len() as u64).to_le_bytes());
    for (app, hash) in declared_ran {
        hasher.update(&(app.len() as u64).to_le_bytes());
        hasher.update(app.as_bytes());
        hasher.update(hash);
    }
    *hasher.finalize().as_bytes()
}

fn lookup_compiled_schema(key: [u8; 32]) -> Option<tilo_resource_store::CompiledDeclarations> {
    COMPILED_SCHEMAS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
        .cloned()
}

fn cache_compiled_schema(key: [u8; 32], compiled: tilo_resource_store::CompiledDeclarations) {
    let mut cache = COMPILED_SCHEMAS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if cache.len() >= 64 {
        cache.clear();
    }
    cache.insert(key, compiled);
}

/// The longest name a file system gives one entry, less room for a partial write's suffix.
const NAME: usize = 240;

/// The file a document is kept in: its id, hex-encoded, since an id holds `/`. An id longer
/// than one name holds (a view its person alone reads names them, its kind and its window) is
/// kept below directories, each holding the next part of it and named with a `-`, which no
/// document's own name has.
fn file_name(doc: &str) -> PathBuf {
    let hex = hex::encode(doc.as_bytes());
    let mut parts: Vec<&str> = (0..hex.len())
        .step_by(NAME)
        .filter_map(|at| hex.get(at..hex.len().min(at.saturating_add(NAME))))
        .collect();
    let file = parts.pop().unwrap_or_default();
    let mut path: PathBuf = parts.iter().map(|part| format!("{part}-")).collect();
    path.push(file);
    path
}

/// The document the store under `root` placed as `doc`, saved as it holds it now: from memory,
/// or read from the file it kept when it left memory. `None` when the store placed none by that
/// id.
///
/// The store is read a command at a time under its own lock, never the workspace's
/// ([`super::readings::Reading`]): a read of a record answers while a write of the workspace
/// waits on the key service or a link.
pub(super) fn kept_document(
    store: &std::sync::Arc<super::shared_store::SharedStore>,
    root: &Path,
    doc: &str,
) -> Option<Vec<u8>> {
    document_in(&mut store.lock(), root, doc)
}

/// [`kept_document`], of the store `kept` holds.
pub(super) fn document_in(
    kept: &mut super::shared_store::StoreGuard<'_>,
    root: &Path,
    doc: &str,
) -> Option<Vec<u8>> {
    document_after_in(kept, root, doc, &[]).map(KeptDocument::into_bytes)
}

/// [`document_in`] for a reader that holds `since` of the document.
pub(super) fn document_after_in(
    kept: &mut super::shared_store::StoreGuard<'_>,
    root: &Path,
    doc: &str,
    since: &[automerge::ChangeHash],
) -> Option<KeptDocument> {
    if kept.document(doc).is_none() {
        let bytes = fs::read(root.join(DOCS).join(file_name(doc))).ok()?;
        kept.load(doc, &bytes).ok()?;
    }
    kept.document(doc)
        .map(|document| KeptDocument::of(document, since))
}

/// A document as a reader that holds some of it needs it.
#[derive(Debug)]
pub enum KeptDocument {
    /// The document whole, saved.
    Whole(Vec<u8>),
    /// The changes after the heads the reader holds, which bring it to `heads`.
    After {
        heads: Vec<automerge::ChangeHash>,
        changes: Vec<u8>,
    },
}

impl KeptDocument {
    /// `document` for a reader that holds `since` of it: only what came after, when it holds
    /// all of that, so a reader that keeps up is not handed the whole document again for each
    /// change.
    pub(super) fn of(document: &Automerge, since: &[automerge::ChangeHash]) -> Self {
        if !since.is_empty() && since.iter().all(|head| document.has_change(head)) {
            return Self::After {
                heads: document.get_heads(),
                changes: document.save_after(since),
            };
        }
        Self::Whole(document.save())
    }

    /// Bytes a document holding what its reader held loads: the whole document, or the
    /// changes after what it held.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        match self {
            Self::Whole(bytes) | Self::After { changes: bytes, .. } => bytes,
        }
    }
}

/// The document the store can hand to the app's search indexer. A memory-only record
/// stays out of search when the indexer refreshes it by id as well as on the first scan.
pub(super) fn kept_record(
    store: &std::sync::Arc<super::shared_store::SharedStore>,
    surfaces: &collab_types::app_surface::Surfaces,
    app: &str,
    record: &str,
) -> Option<Vec<u8>> {
    let kind = stored_kind(store, surfaces, app, record)?;
    let mut store = store.lock();
    let bytes = if DeviceReader::default().permits_record(store.index(), &kind, record) {
        record_in(&mut store, &kind, record)
    } else {
        None
    };
    drop(store);
    bytes
}

/// The content document of the store's record `record` of `kind`, of the store `kept` holds,
/// saved: [`kept_record`] once the record's kind is known.
pub(super) fn record_in(
    kept: &mut super::shared_store::StoreGuard<'_>,
    kind: &str,
    record: &str,
) -> Option<Vec<u8>> {
    record_after_in(kept, kind, record, &[]).map(KeptDocument::into_bytes)
}

/// [`record_in`] for a reader that holds `since` of the record's content.
pub(super) fn record_after_in(
    kept: &mut super::shared_store::StoreGuard<'_>,
    kind: &str,
    record: &str,
    since: &[automerge::ChangeHash],
) -> Option<KeptDocument> {
    kept.content_document(kind, record)
        .ok()
        .flatten()
        .map(|document| KeptDocument::of(document, since))
}

/// The kind of `app`'s record `record` the store holds, as the index its last write published
/// says: read without the store's lock. `None` for a record the store holds nothing of.
pub(super) fn stored_kind(
    store: &super::shared_store::SharedStore,
    surfaces: &collab_types::app_surface::Surfaces,
    app: &str,
    record: &str,
) -> Option<String> {
    record_changes::kind_in(surfaces, &store.index(), app, None, record)
}

/// The indexed fields of `app`'s record `record`, for a record the store holds: what it holds
/// while nothing was written to its content. `None` for a record the store holds nothing of.
pub(super) fn kept_fields(
    store: &std::sync::Arc<super::shared_store::SharedStore>,
    surfaces: &collab_types::app_surface::Surfaces,
    app: &str,
    record: &str,
    device: DeviceReader,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let index = store.index();
    let kind = record_changes::kind_in(surfaces, &index, app, None, record)?;
    if !device.permits_record(&index, &kind, record) {
        return None;
    }
    index.fields_of(&kind, record)
}

/// The store's document that holds `app`'s record `record` now: the one a write of its fields
/// changes, beside other records of its kind. `None` for a record the store holds nothing of.
pub(super) fn kept_holder(
    store: &std::sync::Arc<super::shared_store::SharedStore>,
    surfaces: &collab_types::app_surface::Surfaces,
    app: &str,
    record: &str,
) -> Option<String> {
    let index = store.index();
    let kind = record_changes::kind_in(surfaces, &index, app, None, record)?;
    index.get(&kind, record).map(|held| held.doc.clone())
}

/// Every document kept below `dir`, by its id, with its file: what [`file_name`] named.
fn kept_docs(dir: &Path, named: &str, docs: &mut Vec<(String, PathBuf)>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if let Some(part) = name.strip_suffix('-') {
            kept_docs(&entry.path(), &format!("{named}{part}"), docs);
        } else if let Some(doc) = doc_of(&format!("{named}{name}")) {
            docs.push((doc, entry.path()));
        }
    }
}

/// The ending of a file written beside the one it replaces ([`put_in_place`]).
const PARTIAL: &str = ".partial";

/// Remove every file below `dir` written beside the one it was to replace and never put in its
/// place ([`PARTIAL`]).
fn remove_partial(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            remove_partial(&path);
        } else if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.ends_with(PARTIAL))
            && let Err(error) = fs::remove_file(&path)
        {
            tracing::warn!(path = %path.display(), %error, "a file a stopped compaction left was not removed");
        }
    }
}

/// The document a file keeps.
fn doc_of(file: &str) -> Option<String> {
    tilo_failure::ignored!(
        "a file not named for a document, as one an interrupted write left, is no document",
        String::from_utf8(hex::decode(file).ok()?).ok()
    )
}

/// The versions of the apps the workspace runs, as the heads of the apps it keeps: an install, an
/// update or going back a version moves them, and what the store declares is read again. Nothing
/// moves them, and there is nothing new to declare.
fn apps_heads_hash(peer: &tilo_peer_state::StatePeer) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    for head in peer.apps().heads() {
        hasher.update(head);
    }
    *hasher.finalize().as_bytes()
}

/// Finish publication even when the retained task is dropped while carrying a partial batch.
struct Keeping<'a>(&'a mut HostedWorkspace);

impl<'a> Keeping<'a> {
    fn begin(hosted: &'a mut HostedWorkspace) -> Self {
        hosted.resources.batch();
        Self(hosted)
    }
}

impl Drop for Keeping<'_> {
    fn drop(&mut self) {
        self.0.resources.batch_kept();
    }
}

/// One workspace's store, and where it keeps its documents.
pub(super) struct Resources {
    /// Behind a lock of its own: the store reads documents through a source no two threads
    /// share. A reader holds it apart from the workspace's lock
    /// ([`super::readings::Reading`]), so what a record reads answers while a write of the
    /// workspace waits on the key service or a link.
    store: std::sync::Arc<super::shared_store::SharedStore>,
    root: PathBuf,
    /// The workspace's change log: what a document took is appended to it before the write
    /// that made it is answered.
    log: ChangeLog,
    /// Where the log's newest record of each document ends: its snapshot names it, and a start
    /// takes in only the records past it.
    logged_at: BTreeMap<String, Position>,
    /// The heads the log holds of each document in memory: what its next record follows.
    logged_heads: BTreeMap<String, Vec<ChangeHash>>,
    /// The log's [`ChangeLog::lost`] when these heads were last true to it: a flush that failed
    /// since lost records they follow, and each document is logged whole next.
    lost: u64,
    /// The heads each document's file holds, where this process knows them: what writing it
    /// again appends to it.
    filed: BTreeMap<String, Vec<ChangeHash>>,
    /// Each document in memory, by when it was last written.
    used: BTreeMap<String, Instant>,
    /// The documents whose kept snapshot is older than they are.
    unsnapshotted: BTreeSet<String>,
    /// The surface each app the workspace runs is declared at, by app.
    declared: BTreeMap<String, [u8; 32]>,
    /// The apps whose version's surface is not here, so their types are not declared yet, by the
    /// hash that surface names: the store looks again when one arrives, whichever way it comes.
    undeclared: BTreeMap<String, [u8; 32]>,
    /// The earlier versions the workspace ran whose types are declared, by app and surface.
    declared_ran: BTreeSet<(String, [u8; 32])>,
    /// The earlier versions the workspace ran whose surface is not here, by app and surface: the
    /// store looks again when one arrives, as it does for the versions it runs.
    undeclared_ran: BTreeSet<(String, [u8; 32])>,
    /// The surfaces named and arrived on this device, and the heads of the apps whose versions
    /// the store last read to declare their types: unchanged, there is nothing new to find.
    looked: (u64, [u8; 32]),
    /// Whom a resource's people field names reads it as, by the workspace's policy as this
    /// device last read it: the store places reader sets by it.
    readers: Option<std::sync::Arc<PolicyReaders>>,
    /// The queries apps hold open, by the store's watch of their kind.
    opened: BTreeMap<u64, Opened>,
    /// The shell keeps a page only as long as it holds its window open.
    #[cfg(all(feature = "apps", target_os = "linux"))]
    pages: retained_page::Pages,
    /// The workspace, by its id spelled out.
    workspace: String,
    /// Where its live resources are shown, as the person who reads them here (their key in hex)
    /// may read them, once the service shows them anywhere ([`Self::show_live`]).
    live: Option<(crate::live::LiveRows, String)>,
    /// The store's [`Store::live_revision`] the rows were last shown at.
    live_shown: Option<u64>,
    /// The changes larger than one frame whose segments have not all come yet, by author.
    transfers: collab_types::Transfers,
    /// The writes of actions across several documents that are not all here yet, by the action's
    /// commit id: the store takes an action's writes together, once every one of them is here.
    actions: BTreeMap<[u8; 32], Vec<ActionWrite>>,
    /// Whether a batch of writes is being kept ([`Self::batch`]), and whether one of them
    /// changed a document: its snapshot and the views of it are brought up to date once, as the
    /// batch ends.
    batch: Option<(super::shared_store::Batch, bool)>,
    /// A change to the apps the workspace runs was taken in since the replica last read them
    /// ([`Self::take_apps_moved`]).
    apps_moved: bool,
    /// Whether the store holds a record of the apps the workspace runs: a make answers before
    /// the founding apps are written, and what waits for them waits on this
    /// ([`Self::apps_written`]).
    apps_written: tokio::sync::watch::Sender<bool>,
}

/// One write of an action across several documents, held until the action's other writes are
/// here.
struct ActionWrite {
    author: [u8; 32],
    app: String,
    doc: String,
    envelope: collab_types::SignedOp,
    readers: String,
    changes: Vec<AmChange>,
}

/// The workspace's one read decision, for the store of the workspace: a person reads as
/// themselves, an agent as the person it acts for where its preset, narrowed to their reach,
/// reads the resource, and anyone else reads none of it.
struct PolicyReaders(std::sync::RwLock<std::sync::Arc<tilo_action_policy::WorkspacePolicy>>);

impl PolicyReaders {
    fn follow(&self, policy: std::sync::Arc<tilo_action_policy::WorkspacePolicy>) {
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = policy;
    }
}

impl tilo_resource_store::RecordReader for PolicyReaders {
    fn reader_of(
        &self,
        actor: &tilo_actions::Actor,
        kind: &str,
        id: &str,
    ) -> Option<tilo_member_types::PersonId> {
        use tilo_action_policy::{Answer, Authority as Policy, Context, TreePath};
        use tilo_action_types::ActionKind;
        use tilo_member_types::{Acting, MemberId};
        let policy = self
            .0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        match actor.member_id()? {
            MemberId::Person(person) => Some(person.clone()),
            MemberId::Agent { id: agent, person } => {
                let workspace = TreePath::workspace(&policy.workspace);
                // A tilolang record's kind names its app: `tl.<app>.<Type>`.
                let node = kind
                    .strip_prefix("tl.")
                    .and_then(|rest| rest.rsplit_once('.'))
                    .map_or_else(
                        || workspace.clone(),
                        |(app, _)| {
                            workspace
                                .clone()
                                .app(app)
                                .kind(kind)
                                .resource(id.to_owned())
                        },
                    );
                let acting = Acting::handed_agent(agent.as_str(), person.clone());
                let preset = acting.handed_preset(&policy.workspace);
                let reads = Policy::of_acting(&acting, &policy, &preset)
                    .decide(
                        &node,
                        ActionKind::Read,
                        &Context::at_time(tilo_clock::wall()),
                    )
                    .answer
                    == Answer::Allow;
                reads.then(|| person.clone())
            }
            MemberId::Bot(_) => None,
        }
    }

    fn holders(&self, role: &str) -> Vec<tilo_member_types::PersonId> {
        let policy = self
            .0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let held = tilo_action_policy::Role::parse(role).map(|role| policy.holders(role));
        held.into_iter()
            .flatten()
            .map(tilo_member_types::PersonId::from)
            .collect()
    }
}

/// A query an app holds open: whenever a change makes what its page shows different, the page
/// is sent again, as the person it is read for may read it.
struct Opened {
    query: collab_types::store::Query,
    reader: String,
    device: DeviceReader,
    pages: tokio::sync::mpsc::UnboundedSender<collab_types::store::Page>,
    shown: Vec<(String, collab_types::store::Indexed)>,
}

impl Resources {
    /// The store of the workspace whose record is `file`, started from what it kept beside it,
    /// with a change log of its own.
    #[cfg(all(test, feature = "apps", feature = "agents"))]
    #[expect(
        clippy::unwrap_used,
        reason = "a fixture that cannot open fails the test that asked to open it"
    )]
    pub(super) fn open(file: &Path, id: tilo_server_protocol::WorkspaceId) -> Self {
        let log = ChangeLog::open(file.with_extension("changes")).unwrap();
        Self::open_on(file, id, log).unwrap()
    }

    /// The store of the workspace whose record is `file`, for a reader that writes nothing.
    ///
    /// # Errors
    /// As [`Self::open_on`].
    pub(super) fn reading(
        file: &Path,
        id: tilo_server_protocol::WorkspaceId,
    ) -> Result<Self, String> {
        Self::open_on(file, id, ChangeLog::reading(file.with_extension("changes")))
    }

    /// The store of the workspace whose record is `file`, started from what it kept beside it:
    /// each document's snapshot, then what `log`, the workspace's change log, kept of it after.
    ///
    /// # Errors
    /// The log does not read, or a document does not read with the changes it kept of it.
    pub(super) fn open_on(
        file: &Path,
        id: tilo_server_protocol::WorkspaceId,
        log: ChangeLog,
    ) -> Result<Self, String> {
        let root = file
            .parent()
            .unwrap_or(file)
            .join(id.to_string())
            .join(STORE);
        let docs = root.join(DOCS);
        let reading = docs.clone();
        let mut store = Store::with_source(
            id.to_string(),
            Box::new(move |doc| fs::read(reading.join(file_name(doc))).ok()),
        );
        let mut used = BTreeMap::new();
        let mut unsnapshotted = BTreeSet::new();
        let mut logged_at = BTreeMap::new();
        let mut file_heads = BTreeMap::new();
        // What the store kept of each document is read side by side, and each document is
        // indexed from its snapshot: a workspace keeps a chain of parts, each with the
        // documents of its resources, and one read after another made a start wait for all
        // of them.
        // What a compaction a stop cut short wrote beside the files it was putting in place, and
        // never put there, is no file of the store's.
        if log.writes() {
            remove_partial(&docs);
            remove_partial(&root.join(INDEX));
        }
        let mut files = Vec::new();
        kept_docs(&docs, "", &mut files);
        // Each document to read whole: where the log's newest record of it ends, and its bytes.
        let mut unread: Unread = BTreeMap::new();
        let kept = read_snapshots(&root, &files);
        for ((doc, path), snapshot) in files.into_iter().zip(kept) {
            let restored = snapshot.is_some_and(|(heads, snapshot, at)| {
                let restored = store.restore(&doc, &snapshot, &heads);
                if restored {
                    logged_at.insert(doc.clone(), at);
                    // Its file was written before its snapshot: it holds at least as much.
                    file_heads.insert(doc.clone(), heads);
                }
                restored
            });
            if restored {
                continue;
            }
            // A document whose snapshot a stop never left: it is read whole, and kept with a
            // snapshot for the next start.
            match fs::read(&path) {
                Ok(bytes) => {
                    unread.insert(doc, (None, bytes));
                }
                Err(error) => {
                    tracing::warn!(%doc, %error, "a kept resource document does not read");
                }
            }
        }
        logged_tails(&log, &docs, &logged_at, &mut unread)?;
        for read in read_whole(&mut store, &root, &log, &id, unread)? {
            if let Some(at) = read.at {
                logged_at.insert(read.doc.clone(), at);
            }
            if let Some(heads) = read.filed {
                file_heads.insert(read.doc.clone(), heads);
            }
            if read.held {
                used.insert(read.doc.clone(), tilo_clock::now());
                unsnapshotted.insert(read.doc);
            }
        }
        let apps_written =
            tokio::sync::watch::Sender::new(tilo_resource_store::apps::ever_written(&store));
        let opened = Self {
            store: std::sync::Arc::new(super::shared_store::SharedStore::new(store)),
            root,
            log,
            logged_at,
            logged_heads: BTreeMap::new(),
            lost: 0,
            filed: file_heads,
            used,
            unsnapshotted,
            declared: BTreeMap::new(),
            undeclared: BTreeMap::new(),
            declared_ran: BTreeSet::new(),
            undeclared_ran: BTreeSet::new(),
            looked: (u64::MAX, [0; 32]),
            readers: None,
            opened: BTreeMap::new(),
            #[cfg(all(feature = "apps", target_os = "linux"))]
            pages: retained_page::Pages::default(),
            workspace: id.to_string(),
            live: None,
            live_shown: None,
            transfers: collab_types::Transfers::default(),
            actions: BTreeMap::new(),
            batch: None,
            apps_moved: false,
            apps_written,
        };
        Ok(opened)
    }

    /// The workspace's change log, which a write is flushed to before it is answered.
    pub(super) fn change_log(&self) -> ChangeLog {
        self.log.clone()
    }

    /// Keep the writes until [`Self::batch_kept`] as one batch: each is in the change log as it
    /// is taken, and the queries apps keep open and the live rows are brought up to date once,
    /// when the batch ends.
    pub(super) fn batch(&mut self) {
        self.batch
            .get_or_insert_with(|| (super::shared_store::Batch::new(&self.store), false));
    }

    /// End the batch [`Self::batch`] began.
    pub(super) fn batch_kept(&mut self) {
        let Some((publication, changed)) = self.batch.take() else {
            return;
        };
        drop(publication);
        if !changed {
            return;
        }
        self.tell_opened();
        self.publish_live();
    }

    /// Show this workspace's live resources in `rows`, as `reader` (a person's key in hex) may read
    /// them, from now on.
    pub(super) fn show_live(&mut self, rows: &crate::live::LiveRows, reader: String) {
        if self.live.is_none() {
            self.live = Some((rows.clone(), reader));
            self.publish_live();
        }
    }

    /// Show the live resources again when the store's moved since they were last shown.
    fn publish_live(&mut self) {
        let Some((rows, reader)) = self.live.clone() else {
            return;
        };
        let revision = self.store.lock().live_revision();
        if self.live_shown == Some(revision) {
            return;
        }
        self.live_shown = Some(revision);
        let may_read = tilo_resource_store::wire::reads_as(&reader);
        let workspace = self.workspace.clone();
        let shown: Vec<crate::live::LiveRow> = self
            .store
            .lock()
            .live(&may_read)
            .into_iter()
            .map(|live| crate::live::LiveRow {
                workspace: workspace.clone(),
                kind: live.kind,
                id: live.id,
                device: live.device,
                device_name: live.device_name,
                since: live.since,
            })
            .collect();
        rows.show(&workspace, shown);
    }

    /// The store, for the tests of a device's own writes to it.
    #[cfg(all(test, feature = "apps", feature = "agents"))]
    pub(super) fn store(&self) -> super::shared_store::StoreGuard<'_> {
        self.store_mut()
    }

    /// The store, while its workspace is held alone. Its lock's waits and holds are said as
    /// the caller's.
    #[track_caller]
    pub(super) fn store_mut(&self) -> super::shared_store::StoreGuard<'_> {
        self.store.lock()
    }

    /// The store as a reader outside the workspace's lock holds it: the same store, read a
    /// command at a time.
    pub(super) fn shared(&self) -> std::sync::Arc<super::shared_store::SharedStore> {
        std::sync::Arc::clone(&self.store)
    }

    /// Where the store keeps the files of the documents it leaves memory.
    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    /// Place the reader sets the store writes by `policy` from now on: an agent a resource's
    /// people field names reads it as its person, where the policy lets it read the resource.
    fn follow_policy(&mut self, policy: std::sync::Arc<tilo_action_policy::WorkspacePolicy>) {
        if let Some(readers) = &self.readers {
            readers.follow(policy);
            return;
        }
        let readers = std::sync::Arc::new(PolicyReaders(std::sync::RwLock::new(policy)));
        self.store_mut().set_record_reader(readers.clone());
        self.readers = Some(readers);
    }

    /// The reader set the store knows `doc` by: none for a document it holds but has not
    /// placed yet, which names no readers.
    pub(super) fn readers(&self, doc: &str) -> Option<String> {
        self.store_mut()
            .index()
            .readers(doc)
            .filter(|readers| !readers.is_empty())
            .map(str::to_owned)
    }

    /// [`Self::readers`] while the workspace is read, not held alone.
    pub(super) fn known_readers(&self, doc: &str) -> Option<String> {
        if self.batch.is_some() {
            return self.readers(doc);
        }
        // A document the store holds but has not placed names no readers yet: its set is not
        // known here, and its keys are asked of the set the device's key service keeps for it.
        self.store
            .index()
            .readers(doc)
            .filter(|readers| !readers.is_empty())
            .map(str::to_owned)
    }

    /// The kinds of the records `write`, staged against the store, writes: what the sealed op
    /// that carries it claims.
    pub(super) fn written_kinds(&self, write: &tilo_resource_store::Written) -> BTreeSet<String> {
        self.store.lock().written_kinds(write)
    }

    /// Takes a member's `changes` to `doc`, read by `readers`, into the store: each is applied
    /// when `admit` lets its author make it, and kept beside the document without effect when
    /// not. What was applied is kept before this returns, and answers the changes refused, with
    /// why. A change the document already holds is dropped before the store is asked: it is no
    /// change this receive brings.
    ///
    /// `whole` takes this device's own changes, drafted against the store, all or none of them
    /// ([`tilo_resource_store::Store::receive_whole`]): the first refused is the one answered.
    ///
    /// # Errors
    /// The document cannot be read, or what was applied cannot be kept.
    pub(super) fn receive(
        &mut self,
        doc: &str,
        readers: &str,
        (changes, whole): (Vec<Received>, bool),
        admit: &dyn Admit,
    ) -> Result<Vec<(ChangeHash, Refusal)>, String> {
        let before = self.heads(doc);
        // A change the document holds is one this receive does not bring: the frames a kept write
        // is also taken in as carry the changes it kept, and handing them to the store again would
        // judge, apply and index none of them. What is left is what the store does not hold.
        let changes = {
            let store = self.store_mut();
            match store.document(doc) {
                Some(held) => changes
                    .into_iter()
                    .filter(|change| !held.has_change(&change.change.hash()))
                    .collect(),
                None => changes,
            }
        };
        // A document that stays on its device is refused by the store whether or not it holds
        // what was offered, so the offer still reaches it.
        if changes.is_empty() && !collab_types::stays_on_device(doc) {
            return Ok(Vec::new());
        }
        let arrived = Arrived::of(self.store_mut().document(doc), &changes);
        // A document the store does not hold in memory is read whole from its file as this
        // write takes it: a test counts the changes that read walks.
        #[cfg(test)]
        let reading_whole = self.store_mut().document(doc).is_none();
        #[cfg(test)]
        write_work::applied(changes.len());
        // The index rows the document held before the store took the changes: what its commits
        // add for them is the document work a test counts.
        #[cfg(test)]
        let rows_before = self.store_mut().index().held(doc).count();
        let refused = if whole && let Some((publication, _)) = &mut self.batch {
            publication
                .receive_whole(doc, readers, changes, admit)
                .map(|refused| refused.into_iter().collect())
        } else {
            let mut store = self.store_mut();
            if whole {
                store
                    .receive_whole(doc, readers, changes, admit)
                    .map(|refused| refused.into_iter().collect())
            } else {
                store.receive(doc, readers, changes, admit)
            }
        }
        .map_err(|error| error.to_string())?;
        #[cfg(test)]
        if reading_whole {
            let walked = self
                .store_mut()
                .document(doc)
                .map_or(0, |document| document.change_hashes().len());
            write_work::reloaded(walked);
        }
        #[cfg(test)]
        write_work::indexed(
            self.store_mut()
                .index()
                .held(doc)
                .count()
                .saturating_sub(rows_before),
        );
        #[cfg(test)]
        write_work::holds_checked();
        if tilo_resource_store::apps::holds_records(doc) && self.heads(doc) != before {
            #[cfg(test)]
            write_work::apps_moved();
            self.apps_moved = true;
            self.apps_written.send_replace(true);
        }
        self.kept(doc, &before, Some(&arrived))?;
        Ok(refused)
    }

    /// Keeps this device's own `writes` of documents that stay on it, by `author`: in memory
    /// alone, never in the store's files, so a start finds nothing of them
    /// ([`tilo_resource_store::Store::keep_here`]). Open queries see them as any write.
    ///
    /// # Errors
    /// The store refuses one.
    pub(super) fn keep_here(
        &mut self,
        writes: &[tilo_resource_store::Written],
        author: [u8; 32],
    ) -> Result<(), String> {
        let mut store = self.store.lock();
        // A daemon killed during a change must never leave an earlier address
        // (or a page just closed) available to its replacement.
        #[cfg(all(feature = "apps", target_os = "linux"))]
        let changed = self.pages.invalidate(&store, writes)?;
        store
            .keep_here(writes, author)
            .map_err(|error| error.to_string())?;
        #[cfg(all(feature = "apps", target_os = "linux"))]
        for page in changed {
            page.refresh(&store, &self.declared);
        }
        drop(store);
        self.tell_opened();
        self.publish_live();
        Ok(())
    }

    /// Whether a change to the apps the workspace runs was taken in since this was last asked.
    pub(super) fn take_apps_moved(&mut self) -> bool {
        std::mem::take(&mut self.apps_moved)
    }

    /// Whether the store holds a record of the apps the workspace runs, as it changes.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn apps_written(&self) -> tokio::sync::watch::Receiver<bool> {
        self.apps_written.subscribe()
    }

    /// The heads `doc` stands at, as the index knows it.
    fn heads(&self, doc: &str) -> Vec<ChangeHash> {
        self.store_mut()
            .index()
            .heads(doc)
            .map(<[_]>::to_vec)
            .unwrap_or_default()
    }

    /// Keeps what `doc` took since `before` in the workspace's change log, which the caller
    /// flushes before it answers: a start after a stop at any moment, a killed process's
    /// included, reads it there. Its file and snapshot hold it once the store's documents are
    /// next written ([`Self::compaction`]).
    fn kept(
        &mut self,
        doc: &str,
        before: &[ChangeHash],
        arrived: Option<&Arrived>,
    ) -> Result<(), String> {
        // The document is saved while the store's lock is held: what is appended is what the
        // store has now, not what it had when the lock was taken.
        let lost = self.log.lost();
        if lost != self.lost {
            self.lost = lost;
            for heads in self.logged_heads.values_mut() {
                heads.clear();
            }
        }
        let (bytes, heads) = {
            let store = self.store_mut();
            let Some(document) = store.document(doc) else {
                return Ok(());
            };
            let heads = document.get_heads();
            // What the log holds of it: what the caller saw before its write, unless a record
            // of an earlier one was not appended and the log holds less.
            let since = self.logged_heads.get(doc).map_or(before, Vec::as_slice);
            if heads == since {
                return Ok(());
            }
            // What the workspace reads back of the document to keep it: the changes the write
            // brought that it checks the document holds before encoding them.
            #[cfg(test)]
            if let Some(arrived) = arrived {
                write_work::read_back(arrived.changes.len());
            }
            #[cfg(test)]
            let whole_document = since.is_empty();
            let bytes = if since.is_empty() {
                // A document new to this store: kept uncompressed, as compressing a record's
                // first few changes costs more than it saves. Its file holds it compressed
                // ([`Self::compaction`]).
                document.save_with_options(automerge::SaveOptions {
                    deflate: false,
                    ..automerge::SaveOptions::default()
                })
            } else if since == before
                && let Some(bytes) = arrived.and_then(|arrived| arrived.since(document))
            {
                bytes
            } else {
                document.save_after(since)
            };
            #[cfg(test)]
            {
                write_work::encoded(bytes.len());
                if whole_document {
                    write_work::whole(bytes.len());
                }
            }
            drop(store);
            (bytes, heads)
        };
        let body = postcard::to_stdvec(&(doc, &bytes)).map_err(|error| error.to_string())?;
        let framed = change_log::frame(change_log::Kind::Documents, &body)?;
        #[cfg(test)]
        write_work::logged(framed.len());
        let (_, at) = self.log.append(&framed)?;
        self.log.uncompacted(framed.len());
        self.logged_at.insert(doc.to_owned(), at);
        self.logged_heads.insert(doc.to_owned(), heads);
        self.used.insert(doc.to_owned(), tilo_clock::now());
        self.unsnapshotted.insert(doc.to_owned());
        if let Some((_, changed)) = &mut self.batch {
            *changed = true;
            return Ok(());
        }
        self.tell_opened();
        self.publish_live();
        Ok(())
    }

    /// Holds `query` open as `reader` may read it: its first page now, then each page a change
    /// makes different, until the receiver is dropped.
    #[cfg(feature = "apps")]
    fn open_query(
        &mut self,
        query: collab_types::store::Query,
        reader: String,
        device: DeviceReader,
    ) -> tokio::sync::mpsc::UnboundedReceiver<collab_types::store::Page> {
        let (pages, receiver) = tokio::sync::mpsc::unbounded_channel();
        let (watch, page) = {
            let mut store = self.store_mut();
            let watch = store.watch(&query.kind);
            let page = store.query(&query, &may_read(&reader, device));
            drop(store);
            (watch, page)
        };
        let shown = page.resources.clone();
        if pages.send(page).is_ok() {
            self.opened.insert(
                watch,
                Opened {
                    query,
                    reader,
                    device,
                    pages,
                    shown,
                },
            );
        } else {
            self.store_mut().unwatch(watch);
        }
        receiver
    }

    /// Sends each open query whose kind a change touched its page again, when what it shows
    /// changed, and lets go of every query whose app no longer holds it.
    fn tell_opened(&mut self) {
        if self.opened.is_empty() {
            return;
        }
        let changed = self.store_mut().changed();
        let closed: Vec<u64> = self
            .opened
            .iter()
            .filter(|(_, open)| open.pages.is_closed())
            .map(|(watch, _)| *watch)
            .collect();
        if !closed.is_empty() {
            let mut store = self.store_mut();
            for watch in closed {
                store.unwatch(watch);
            }
        }
        self.opened.retain(|_, open| !open.pages.is_closed());
        let due: Vec<u64> = self
            .opened
            .keys()
            .filter(|watch| changed.contains(watch))
            .copied()
            .collect();
        for watch in due {
            let Some(open) = self.opened.get(&watch) else {
                continue;
            };
            let page = {
                let store = self.store.lock();
                store.query(&open.query, &may_read(&open.reader, open.device))
            };
            let Some(open) = self.opened.get_mut(&watch) else {
                continue;
            };
            if page.resources == open.shown {
                continue;
            }
            open.shown.clone_from(&page.resources);
            if open.pages.send(page).is_err() {
                self.store_mut().unwatch(watch);
                self.opened.remove(&watch);
            }
        }
    }

    /// What writing the store's documents into their files takes, read under the workspace's
    /// lock: every document whose file or snapshot is older than it is, as it stands now, with
    /// the log sealed behind them. [`Compaction::write`] writes it without the lock, and
    /// [`Self::compacted`] takes back what it wrote.
    pub(super) fn compaction(&self) -> Compaction {
        let upto = self.log.compacting();
        let store = self.store.lock();
        let documents = self
            .unsnapshotted
            .iter()
            .filter_map(|doc| {
                // A document out of memory is in its file as it stands.
                let document = store.document(doc)?;
                let heads = document.get_heads();
                let (bytes, whole) = match self.filed.get(doc) {
                    Some(filed) if *filed == heads => (Vec::new(), false),
                    Some(filed) => (document.save_after(filed), false),
                    None => (document.save(), true),
                };
                let snapshot_heads: Vec<[u8; 32]> = store
                    .index()
                    .heads(doc)
                    .unwrap_or_default()
                    .iter()
                    .map(|head| head.0)
                    .collect();
                Some(Compacted {
                    doc: doc.clone(),
                    bytes,
                    whole,
                    heads,
                    snapshot: store
                        .snapshot(doc)
                        .map(|snapshot| (snapshot_heads, snapshot)),
                    at: self.logged_at.get(doc).copied().unwrap_or_default(),
                })
            })
            .collect();
        drop(store);
        Compaction {
            root: self.root.clone(),
            log: self.log.clone(),
            upto,
            documents,
        }
    }

    /// Take back what a [`Compaction`] wrote: each document whose file and snapshot hold it as
    /// it stands now is clean, and may leave memory once nobody wrote it for [`IDLE`].
    pub(super) fn compacted(&mut self, written: Written) {
        for (doc, at, heads) in written.kept {
            if self.logged_at.get(&doc) == Some(&at) {
                self.unsnapshotted.remove(&doc);
            }
            self.filed.insert(doc, heads);
        }
        for doc in written.failed {
            self.filed.remove(&doc);
        }
        let now = tilo_clock::now();
        let mut clean: Vec<(Instant, String)> = self
            .used
            .iter()
            .filter(|(doc, _)| !self.unsnapshotted.contains(*doc))
            .map(|(doc, used)| (*used, doc.clone()))
            .collect();
        clean.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let overflow = clean.len().saturating_sub(MAX_RESIDENT_DOCS);
        for (index, (used, doc)) in clean.into_iter().enumerate() {
            if index < overflow || now.saturating_duration_since(used) >= IDLE {
                self.used.remove(&doc);
                self.evict(&doc);
            }
        }
    }

    /// Lets `doc`, whose file holds it as it stands, go from memory, with the records whose
    /// model it held.
    fn evict(&mut self, doc: &str) {
        // A device keeps no more records than it holds documents, so each goes as the document
        // it was read from goes.
        let records: Vec<String> = self
            .store_mut()
            .index()
            .held(doc)
            .map(|(_, record)| record.to_owned())
            .collect();
        self.store_mut().drop_cached(doc);
        self.logged_heads.remove(doc);
        for record in records {
            tilo_resource::action::forget_record(&record);
        }
    }
}

/// The store's documents to write into their files, as they stood under the workspace's lock
/// ([`Resources::compaction`]), and the log segment they hold every record up to.
pub(super) struct Compaction {
    root: PathBuf,
    log: ChangeLog,
    upto: u64,
    documents: Vec<Compacted>,
}

/// A document as a [`Compaction`] writes it.
struct Compacted {
    doc: String,
    /// What its file takes: the document whole, or what it took since the heads its file holds.
    bytes: Vec<u8>,
    whole: bool,
    /// The heads its file holds once written.
    heads: Vec<ChangeHash>,
    /// The index's snapshot of it, with the heads the index has it at.
    snapshot: Option<(Vec<[u8; 32]>, Vec<u8>)>,
    /// Where the log's newest record of it ends.
    at: Position,
}

/// What a [`Compaction`] wrote, by document, and what it did not.
pub(super) struct Written {
    kept: Vec<(String, Position, Vec<ChangeHash>)>,
    failed: Vec<String>,
}

impl Compaction {
    /// Write each document into its file and its snapshot beside it, each written whole beside
    /// the old and put in its place, then let the log's segments it holds go: no step leaves a
    /// file half written, and a segment goes only once every file holding what it kept is on
    /// disk. A document not written stays in the log for the next.
    pub(super) fn write(&self) -> Written {
        let mut written = Written {
            kept: Vec::with_capacity(self.documents.len()),
            failed: Vec::new(),
        };
        let (mut files, mut snapshots) = (Vec::new(), Vec::new());
        let mut ready = Vec::with_capacity(self.documents.len());
        for document in &self.documents {
            match document.files(&self.root) {
                Ok((file, snapshot)) => {
                    files.extend(file);
                    snapshots.extend(snapshot);
                    ready.push(document);
                }
                Err(error) => {
                    tracing::warn!(doc = %document.doc, %error, "a resource document was not written into its file; the change log keeps it");
                    written.failed.push(document.doc.clone());
                }
            }
        }
        // The documents first, then the snapshots: a snapshot is never newer than its document.
        match put_in_place(&self.root, &files).and_then(|()| put_in_place(&self.root, &snapshots)) {
            Ok(()) => written.kept.extend(
                ready
                    .into_iter()
                    .map(|document| (document.doc.clone(), document.at, document.heads.clone())),
            ),
            Err(error) => {
                tracing::warn!(%error, "the store's documents were not written into their files; the change log keeps them");
                written
                    .failed
                    .extend(ready.into_iter().map(|document| document.doc.clone()));
            }
        }
        let kept = written.failed.is_empty();
        if kept
            && let Err(error) = change_log::step("removing what the store's files hold")
                .and_then(|()| self.log.release(change_log::Holder::Store, self.upto))
        {
            tracing::warn!(%error, "the change log's segments the store's files hold were not let go");
        }
        self.log.compacted(kept);
        written
    }
}

/// A file to write, and its bytes.
type File = (PathBuf, Vec<u8>);

/// A document a start read whole ([`read_whole`]).
struct Read {
    doc: String,
    /// Where the log's newest record of it ends, when the log holds one.
    at: Option<Position>,
    /// The heads its file holds, once written.
    filed: Option<Vec<ChangeHash>>,
    /// Whether it is held in memory, its file or snapshot behind it.
    held: bool,
}

/// Index each of the documents a start reads whole into `store`. A start that writes writes
/// each into its file with a snapshot, and indexes it from the snapshot: the next start reads
/// the snapshots too. A reader writes no file: it holds what the log kept in memory, as does a
/// start whose write of a document failed, and the log keeps it for the next compaction.
fn read_whole(
    store: &mut Store,
    root: &Path,
    log: &ChangeLog,
    id: &tilo_server_protocol::WorkspaceId,
    unread: Unread,
) -> Result<Vec<Read>, String> {
    let load = |store: &mut Store, doc: &str, bytes: &[u8]| {
        store.load(doc, bytes).map_err(|error| {
            format!(
                "{doc}: the document does not read with the changes the log kept of it: {error}"
            )
        })
    };
    if !log.writes() {
        let mut read = Vec::with_capacity(unread.len());
        for (doc, (at, bytes)) in unread {
            load(store, &doc, &bytes)?;
            read.push(Read {
                doc,
                at,
                filed: None,
                held: true,
            });
        }
        return Ok(read);
    }
    let (compaction, logged) = Compaction::of_start(root, log, id, unread)?;
    // The index takes each snapshot while the files are written, as neither waits on the
    // other: only a document whose file was not written is then read again, to be held.
    let (written, restored) = std::thread::scope(|scope| {
        let writing = scope.spawn(|| compaction.write());
        let restored: BTreeSet<&str> = compaction
            .documents
            .iter()
            .filter(|document| {
                document.snapshot.as_ref().is_some_and(|(heads, snapshot)| {
                    let heads: Vec<ChangeHash> = heads.iter().copied().map(ChangeHash).collect();
                    store.restore(&document.doc, snapshot, &heads)
                })
            })
            .map(|document| document.doc.as_str())
            .collect();
        let written = writing
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        (written, restored)
    });
    let mut taken: BTreeMap<&str, &Compacted> = compaction
        .documents
        .iter()
        .map(|document| (document.doc.as_str(), document))
        .collect();
    let mut read = Vec::with_capacity(taken.len());
    for (doc, at, heads) in written.kept {
        let Some(document) = taken.remove(doc.as_str()) else {
            continue;
        };
        let held = !restored.contains(doc.as_str());
        if held {
            load(store, &doc, &document.bytes)?;
        }
        read.push(Read {
            at: logged.get(&doc).map(|_| at),
            doc,
            filed: Some(heads),
            held,
        });
    }
    for doc in written.failed {
        let Some(document) = taken.remove(doc.as_str()) else {
            continue;
        };
        load(store, &doc, &document.bytes)?;
        read.push(Read {
            at: logged.get(&doc).copied(),
            doc,
            filed: None,
            held: true,
        });
    }
    Ok(read)
}

/// Documents a start reads whole, by id: where the log's newest record of each ends, when it
/// holds one, and the document's bytes with what the log kept of it.
type Unread = BTreeMap<String, (Option<Position>, Vec<u8>)>;

impl Compaction {
    /// What a start writes of the documents it reads whole: each read on its own, side by
    /// side, as indexing a document's resources is the most of a start, saved whole and
    /// snapshotted. With where the log's newest record of each ends.
    ///
    /// # Errors
    /// A document does not read with the changes the log kept of it.
    fn of_start(
        root: &Path,
        log: &ChangeLog,
        id: &tilo_server_protocol::WorkspaceId,
        unread: Unread,
    ) -> Result<(Self, BTreeMap<String, Position>), String> {
        let upto = log.compacting();
        let at: BTreeMap<String, Position> = unread
            .iter()
            .filter_map(|(doc, (at, _))| Some((doc.clone(), (*at)?)))
            .collect();
        let unread: Vec<_> = unread.into_iter().collect();
        let workers = std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .min(8)
            .min(unread.len())
            .max(1);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let workspace = id.to_string();
        let read: Vec<Result<Vec<Compacted>, String>> = std::thread::scope(|scope| {
            let running: Vec<_> = (0..workers)
                .map(|_| {
                    scope.spawn(|| {
                        let mut read = Vec::new();
                        loop {
                            let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((doc, (logged, bytes))) = unread.get(at) else {
                                return Ok(read);
                            };
                            let mut store = Store::new(workspace.clone());
                            if let Err(error) = store.load(doc, bytes) {
                                if logged.is_some() {
                                    return Err(format!(
                                        "{doc}: the document does not read with the changes \
                                         the log kept of it: {error}"
                                    ));
                                }
                                tracing::warn!(%doc, %error, "a kept resource document does not read");
                                continue;
                            }
                            let Some(document) = store.document(doc) else {
                                continue;
                            };
                            let heads = document.get_heads();
                            let bytes = document.save();
                            let snapshot_heads = store
                                .index()
                                .heads(doc)
                                .unwrap_or_default()
                                .iter()
                                .map(|head| head.0)
                                .collect();
                            read.push(Compacted {
                                doc: doc.clone(),
                                bytes,
                                whole: true,
                                heads,
                                snapshot: store
                                    .snapshot(doc)
                                    .map(|snapshot| (snapshot_heads, snapshot)),
                                at: logged.unwrap_or_default(),
                            });
                        }
                    })
                })
                .collect();
            running
                .into_iter()
                .map(|worker| {
                    worker
                        .join()
                        .unwrap_or_else(|_| Err("a document reader stopped".to_owned()))
                })
                .collect()
        });
        let mut documents = Vec::new();
        for read in read {
            documents.extend(read?);
        }
        Ok((
            Self {
                root: root.to_owned(),
                log: log.clone(),
                upto,
                documents,
            },
            at,
        ))
    }
}

impl Compacted {
    /// The document's file and its snapshot as they are to be written, where they change.
    fn files(&self, root: &Path) -> Result<(Option<File>, Option<File>), String> {
        let file = if self.whole || !self.bytes.is_empty() {
            let path = root.join(DOCS).join(file_name(&self.doc));
            let bytes = if self.whole {
                self.bytes.clone()
            } else {
                let mut held =
                    fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
                held.extend_from_slice(&self.bytes);
                held
            };
            Some((path, bytes))
        } else {
            None
        };
        let snapshot = match &self.snapshot {
            Some((heads, snapshot)) => Some((
                root.join(INDEX).join(file_name(&self.doc)),
                postcard::to_stdvec(&(heads, snapshot, self.at))
                    .map_err(|error| error.to_string())?,
            )),
            None => None,
        };
        Ok((file, snapshot))
    }
}

/// Write each of `files`, all below `root`, whole beside where it goes and flush it, then put
/// each in its place and flush the directories that hold them: a stop at any step leaves each
/// file as it was or as it is now, and none half written. The files are flushed several at a
/// time, as each flush waits on the disk, and each directory once.
fn put_in_place(root: &Path, files: &[File]) -> Result<(), String> {
    /// Files written and flushed at once.
    const AT_ONCE: usize = 8;
    let failed = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    // Not named for a document, so a start passes over one a stop left.
    let partial = |path: &Path| {
        let mut name = path.file_name().unwrap_or_default().to_owned();
        name.push(PARTIAL);
        path.with_file_name(name)
    };
    if files.is_empty() {
        return Ok(());
    }
    // Every directory a file is in, up to the one the store is in: one made for a file is
    // named in the one above it.
    let mut dirs = BTreeSet::new();
    for (path, _) in files {
        let parent = path.parent().unwrap_or(root);
        fs::create_dir_all(parent).map_err(|error| failed(parent, error))?;
        for dir in parent.ancestors() {
            dirs.insert(dir.to_owned());
            if dir == root {
                dirs.insert(root.parent().unwrap_or(root).to_owned());
                break;
            }
        }
    }
    change_log::step("writing the store's files")?;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrote: Vec<Result<(), String>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..AT_ONCE.min(files.len()))
            .map(|_| {
                scope.spawn(|| {
                    loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((path, bytes)) = files.get(at) else {
                            return Ok(());
                        };
                        let partial = partial(path);
                        fs::File::create(&partial)
                            .and_then(|mut file| {
                                std::io::Write::write_all(&mut file, bytes)?;
                                file.sync_data()
                            })
                            .map_err(|error| failed(&partial, error))?;
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|_| Err("a file writer stopped".to_owned()))
            })
            .collect()
    });
    wrote.into_iter().collect::<Result<(), String>>()?;
    for (path, _) in files {
        change_log::step("putting a file in its place")?;
        fs::rename(partial(path), path).map_err(|error| failed(path, error))?;
    }
    for dir in dirs {
        change_log::step("flushing a directory")?;
        fs::File::open(&dir)
            .and_then(|opened| opened.sync_all())
            .map_err(|error| failed(&dir, error))?;
    }
    Ok(())
}

/// A document's snapshot: the heads it was taken at, the index's bytes of it, and where the
/// change log's newest record it holds ends.
type Snapshot = (Vec<ChangeHash>, Vec<u8>, Position);

fn read_snapshot(root: &Path, doc: &str) -> Option<Snapshot> {
    let bytes = fs::read(root.join(INDEX).join(file_name(doc))).ok()?;
    let (heads, snapshot, at): (Vec<[u8; 32]>, Vec<u8>, Position) = tilo_failure::ignored!(
        "a snapshot that does not read is none: its document is read whole",
        postcard::from_bytes(&bytes).ok()
    )?;
    Some((heads.into_iter().map(ChangeHash).collect(), snapshot, at))
}

/// The snapshot kept of each of `docs`, in their order, read a few at a time: a start reads a
/// file per document of a workspace's chain of parts, and one after another made it wait for
/// each in turn.
fn read_snapshots(root: &Path, docs: &[(String, PathBuf)]) -> Vec<Option<Snapshot>> {
    let serial = || {
        docs.iter()
            .map(|(doc, _)| read_snapshot(root, doc))
            .collect::<Vec<_>>()
    };
    #[cfg(target_arch = "wasm32")]
    {
        serial()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        /// Snapshots read at once.
        const AT_ONCE: usize = 4;
        let workers = std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .clamp(1, AT_ONCE)
            .min(docs.len().max(1));
        if workers == 1 {
            return serial();
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let snapshots: std::sync::Mutex<Vec<Option<Snapshot>>> =
            std::sync::Mutex::new(vec![None; docs.len()]);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((doc, _)) = docs.get(at) else {
                            break;
                        };
                        let read = read_snapshot(root, doc);
                        let mut snapshots = snapshots
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if let Some(held) = snapshots.get_mut(at) {
                            *held = read;
                        }
                    }
                });
            }
        });
        snapshots
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The changes a receive was handed that its document did not hold yet, as they arrived: what
/// the change log keeps of the receive, without the document encoding them again, while the
/// document's changes are exactly these and those it held before.
struct Arrived {
    held: usize,
    changes: Vec<(ChangeHash, Vec<u8>)>,
}

impl Arrived {
    fn of(document: Option<&Automerge>, received: &[Received]) -> Self {
        let mut seen = std::collections::HashSet::with_capacity(received.len());
        let changes = received
            .iter()
            .map(|received| &received.change)
            .filter(|change| {
                !document.is_some_and(|document| document.has_change(&change.hash()))
                    && seen.insert(change.hash())
            })
            .map(|change| (change.hash(), change.raw_bytes().to_vec()))
            .collect();
        Self {
            held: document.map_or(0, |document| document.change_hashes().len()),
            changes,
        }
    }

    /// The bytes of what `document` took of these, when that is all it took since: none was
    /// refused or left waiting for what it builds on, and nothing else came in with them.
    fn since(&self, document: &Automerge) -> Option<Vec<u8>> {
        let applied = self
            .changes
            .iter()
            .filter(|(hash, _)| document.has_change(hash));
        if document.change_hashes().len().checked_sub(self.held) != Some(applied.clone().count()) {
            return None;
        }
        Some(
            applied
                .flat_map(|(_, bytes)| bytes.iter().copied())
                .collect(),
        )
    }
}

/// Take what `log` kept of each document past its snapshot (where `logged_at` says the log's
/// record it holds ends) into `store`, with the document it follows, read from `docs`: a write
/// is answered once it is in the log, before its document's file or snapshot holds it. Answers
/// the documents taken.
///
/// # Errors
/// A record does not read, or a document does not read with the changes the log kept of it.
fn logged_tails(
    log: &ChangeLog,
    docs: &Path,
    logged_at: &BTreeMap<String, Position>,
    unread: &mut Unread,
) -> Result<(), String> {
    // What the log kept of each document past its snapshot, read with the document it
    // follows: a write is answered once it is in the log, before its document's file or
    // snapshot holds it.
    let mut tails: BTreeMap<String, (Position, Vec<u8>)> = BTreeMap::new();
    for record in log.records()? {
        if record.kind != change_log::Kind::Documents {
            continue;
        }
        let (doc, bytes): (String, Vec<u8>) =
            postcard::from_bytes(&record.body).map_err(|error| {
                format!(
                    "{}: a store record of segment {} does not read: {error}",
                    log.dir().display(),
                    record.at.segment
                )
            })?;
        if logged_at.get(&doc).is_some_and(|at| *at >= record.at) {
            continue;
        }
        let tail = tails.entry(doc).or_default();
        tail.0 = record.at;
        tail.1.extend_from_slice(&bytes);
    }
    for (doc, (at, tail)) in tails {
        // The changes follow the document as its file holds it; one the file never held is
        // in the log whole.
        let mut bytes = if let Some((_, bytes)) = unread.remove(&doc) {
            bytes
        } else {
            let path = docs.join(file_name(&doc));
            match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(error) => return Err(format!("{}: {error}", path.display())),
            }
        };
        bytes.extend_from_slice(&tail);
        unread.insert(doc, (Some(at), bytes));
    }
    Ok(())
}

/// The types `app` declares at the version whose surface is `hash`: the one this device runs it
/// with when it is that one, else the bytes it keeps of it. The records the system keeps, and the
/// apps the workspace runs, are the system's types, not a version's.
fn running_types(
    surfaces: &collab_types::app_surface::Surfaces,
    app: &str,
    hash: &[u8; 32],
) -> Option<Vec<tilo_actions::surface::Surface>> {
    let resources = if surfaces.hash_of(app) == Some(*hash) {
        surfaces.resources_of(app)
    } else {
        let bytes = crate::surfaces::kept(app, &hex::encode(hash))?;
        collab_types::surface::SurfaceFile::compiled(&bytes)
            .ok()?
            .resources
    };
    Some(
        resources
            .into_iter()
            .filter(|surface| {
                surface.kind != tilo_resource_store::apps::KIND
                    && !surfaces.declares_system(app, &surface.kind)
            })
            .collect(),
    )
}

/// Whether `app` is the system's own, whose records every workspace keeps whatever apps it
/// runs: those the service declares as it starts (`ServiceSessions::declare_start_surfaces`).
fn system_app(app: &str) -> bool {
    if app == settings_store::workspace::SURFACE_APP {
        return true;
    }
    #[cfg(feature = "agents")]
    if app == tilo_workspace_agent::OWNER {
        return true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if app == super::refused::APP || app == tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER {
        return true;
    }
    super::system_records::keeps(app)
}

/// The types of the system's own records this device names that the store has not declared
/// yet, leaving out the apps whose declaration `declared` already holds: the records every
/// workspace keeps whatever apps it runs, and the host's own app, which ships no package and so
/// runs at no version. Any other app's kinds are declared by the version the workspace runs, so
/// a package this device holds writes nothing into a workspace that never installed it. An app
/// naming its types as it starts moves `registered()`, and declaring the whole catalogue again
/// on the next write was every app's every kind, at every open.
fn undeclared_surfaces(
    surfaces: &collab_types::app_surface::Surfaces,
    declared: &mut BTreeMap<String, [u8; 32]>,
) -> Vec<(String, tilo_actions::surface::Surface)> {
    let mut known: BTreeMap<String, Vec<tilo_actions::surface::Surface>> = BTreeMap::new();
    for (app, resource) in surfaces.resources() {
        if resource.kind != tilo_resource_store::apps::KIND
            && (system_app(&app)
                || surfaces.system_resource(&app, &resource.kind).is_some()
                || surfaces.is_built_in(&app))
        {
            known.entry(app).or_default().push(resource);
        }
    }
    let mut types = Vec::new();
    for (app, resources) in known {
        let hash = surfaces.hash_of(&app);
        let unchanged = hash.is_some() && declared.get(&app) == hash.as_ref();
        if let Some(hash) = hash {
            declared.insert(app.clone(), hash);
        }
        for resource in resources {
            // A record the system keeps is declared as the system names one, whichever app's
            // types stand beside it: those few are kept every time.
            if unchanged && !surfaces.keeps_system(&resource.kind) {
                continue;
            }
            types.push((app.clone(), resource));
        }
    }
    types
}

/// The changes a member's write of a store document carries, and the reader set the document
/// names when the write founds it.
fn changes_of(
    mutation: collab_types::DocumentMutation,
) -> Result<(Vec<AmChange>, Option<String>), String> {
    match mutation {
        collab_types::DocumentMutation::Snapshot(bytes) => {
            let document = Automerge::load(&bytes).map_err(|error| error.to_string())?;
            let readers = match document.get(ROOT, "w") {
                Ok(Some((value, _))) => value.as_str().map(str::to_owned),
                _ => None,
            };
            Ok((document.get_changes(&[]), readers))
        }
        // A write of one document carries every change one action made of it.
        collab_types::DocumentMutation::Incremental(bytes) => Ok((
            tilo_automerge_isolate::parse_changes(&bytes).map_err(|error| error.to_string())?,
            None,
        )),
    }
}

/// What opening a resource write's payload answered.
enum OpenedWrite {
    /// The write's own bytes.
    Payload(Vec<u8>),
    /// What taking it answers for now: the keys are not here, or the write is not whole.
    Waiting(Taken),
    /// The group this device takes part in holds no keys here yet: the write waits, as one not
    /// whole does, and the keys are asked for ([`HostedWorkspace::ask_to_read`]).
    Unread(WantedKeys),
    /// The write was sealed under keys of its group that lost to another genesis: no device
    /// holds them any more but its author, which makes it again under the winner's keys when
    /// asked ([`Taken::Lost`]).
    Lost,
}

/// What taking one message of a resource write answered.
pub(super) enum Taken {
    /// The write's change is whole here and the store holds it: whether it changed anything is
    /// no part of it, as a write that merges to nothing is taken all the same.
    Kept,
    /// The write's change is not whole here: another segment of it, or the document's reader set,
    /// is still on its way.
    Partial,
    /// The write's change is whole here and held for the rest of the action it is part of: the
    /// store takes every record's change at once, as the last of them comes.
    Held,
    /// The store refused the write's change, or another part of the action it completes: none of
    /// the action is kept. Why, where the store said.
    Refused(Option<tilo_resource_store::Refusal>),
    /// The keys that open what the write is sealed under are not here. They are waited for with
    /// the workspace let go, and the write is taken again then
    /// ([`super::wanted_keys::write_with_keys`]).
    Keys(super::wanted_keys::WantedKeys),
    /// The key service was in a pass, so the lookup could not tell whether the keys are
    /// here. Wait for that pass outside the workspace lock and try the lookup again.
    Busy(super::wanted_keys::WantedKeys),
    /// The write was sealed under keys of its group that lost to another genesis: this device
    /// will never hold them, and only the write's author can make it again under the keys that
    /// won ([`Workspaces::ask_to_remake`]).
    Lost,
}

/// The changes of one member's write a holder's store refused, and why: what the holder owes the
/// write's author a verdict on, as it owes one on a write the workspace's rules refused
/// ([`Workspaces::file_store_refusals`]). The rules decide the write whole, before the store
/// reads it; the store judges each record it changes, so it can refuse some of them where the
/// rules took the write.
pub(super) struct StoreRefused {
    app: String,
    doc: String,
    envelope: collab_types::SignedOp,
    changes: Vec<[u8; 32]>,
    refusal: tilo_peer_state::AdmissionError,
}

impl StoreRefused {
    /// What the store refused of `envelope`, a write of `doc` of `app`, as `refused` lists it;
    /// `None` when it refused nothing. A change built on a refused one says only that, so the
    /// verdict gives the reason of the first change refused for one of its own.
    fn of(
        (app, doc): (&str, &str),
        envelope: &collab_types::SignedOp,
        refused: &[(ChangeHash, Refusal)],
    ) -> Option<Self> {
        let refusal = refused
            .iter()
            .map(|(_, refusal)| refusal)
            .find(|refusal| **refusal != Refusal::OnRefused)
            .or_else(|| refused.first().map(|(_, refusal)| refusal))?
            .clone();
        Some(Self {
            app: app.to_owned(),
            doc: doc.to_owned(),
            envelope: envelope.clone(),
            changes: refused.iter().map(|(change, _)| change.0).collect(),
            refusal: Self::admission(&refusal),
        })
    }

    /// The store's refusal as a verdict says it: the class its author reads, and the store's own
    /// words as the detail.
    fn admission(refusal: &Refusal) -> tilo_peer_state::AdmissionError {
        use neighbour_wire::RefusalReason;
        let reason = match refusal {
            Refusal::NotPermitted(_) | Refusal::OnRefused | Refusal::DevBuild { .. } => {
                RefusalReason::Forbidden
            }
            Refusal::NotYourStep => RefusalReason::NotYourStep,
            Refusal::Unplaced | Refusal::Misclaimed(_) | Refusal::Uncalled(_) => {
                RefusalReason::Malformed
            }
            // Not final: the store decides the change again once the surface that declares or
            // derives it arrives, so the verdict is not one for good.
            Refusal::Undeclared(_) | Refusal::Underived(_) => RefusalReason::MissingDependency,
        };
        tilo_peer_state::AdmissionError::rejected(reason, refusal)
    }
}

/// What a person reads of a change the store did not take: the message of a refusal that names
/// no kind of its own.
const REFUSED_UNPLACED: &str = "store-refused-unplaced";

/// What a person reads when the store refuses a write of theirs: what happened and what they can
/// do about it, in their language. The store's own account names kinds, fields and verbs, which
/// are the app's plumbing and no one's to read in a window's bar: it goes to the log.
///
/// Only a refusal a person's own app can cause is put in their words. A founding, a storage step
/// or a reader set that is not the one every holder derives, and a change whose sealed op claims
/// other kinds than it writes, come from a writer that does not follow the store's rules, never
/// from an app being out of date: telling the person to reinstall would mislead them, so these
/// keep the store's own reason.
pub(crate) fn refused_words(refusal: &tilo_resource_store::Refusal) -> String {
    use tilo_resource_store::Refusal;
    tracing::warn!(?refusal, "the store refused a write");
    let key = match refusal {
        Refusal::Undeclared(_) => "store-refused-undeclared",
        Refusal::NotPermitted(_) => "store-refused-not-permitted",
        Refusal::NotYourStep => "store-refused-not-your-step",
        Refusal::Uncalled(_) => "store-refused-uncalled",
        Refusal::Unplaced | Refusal::OnRefused => REFUSED_UNPLACED,
        Refusal::Underived(_) | Refusal::Misclaimed(_) => {
            return format!("the change was refused: {refusal}");
        }
        Refusal::DevBuild { app, builder } => return dev_build_words(None, app, builder),
    };
    crate::i18n::message(None, key, &tilo_history::FluentArgs::new())
}

/// What a person reads, in `language`, when a change of the development build `app` that the
/// device whose key is `builder` built is refused: only that device installs, changes or brings
/// it back, and the device is named by its key's fingerprint.
pub(crate) fn dev_build_words(language: Option<&str>, app: &str, builder: &str) -> String {
    let name = app.split(".dev.").next().unwrap_or(app);
    let mut words = tilo_history::FluentArgs::new();
    words.set(
        "app",
        tilo_actions::field_type::label_of(name.rsplit('.').next().unwrap_or(name)),
    );
    words.set(
        "device",
        tilo_app_package::trust::short_fingerprint(builder),
    );
    crate::i18n::message(language, "store-refused-dev-build", &words)
}

impl HostedWorkspace {
    /// File this device's verdict on what its store refused of each member's write of `refused`
    /// in the copy, as [`Self::refused`] files the rules' verdict, for a replay to keep before it
    /// sends it ([`Workspaces::keep_replayed`]). Whether it filed any: a member's copy files none,
    /// as [`Workspaces::file_store_refusals`] says.
    pub(super) fn refuse_stored(
        &mut self,
        (cert, key): (&tilo_user_identity::DeviceCert, &ed25519_dalek::SigningKey),
        refused: Vec<StoreRefused>,
    ) -> bool {
        if refused.is_empty() || self.member.is_some() {
            return false;
        }
        let refused = refused
            .into_iter()
            .filter(|refused| refused.envelope.author.as_bytes() != &cert.device_public_key);
        let filed = self.change_sent(|peer| {
            let (mut filed, now) = (false, tilo_clock::wall());
            for refused in refused {
                let (at, why) = (
                    (refused.app.as_str(), refused.doc.as_str()),
                    &refused.refusal,
                );
                let changes = (&refused.envelope, refused.changes);
                filed |= peer
                    .workspace_mut()
                    .refuse_changes(cert, at, changes, why, key, now)?;
            }
            Ok::<_, String>(filed)
        });
        filed.unwrap_or_else(|error| {
            tracing::warn!(workspace = %self.workspace(), %error, "the host did not file its store's refusal of a member's write");
            false
        })
    }

    /// The changes the verdicts `by`, this device, filed on the writes of `message`'s author to
    /// its document name that the store still lacks, when there are any. A later write of the
    /// same author landing says nothing of a record the store refused: its other records may be
    /// taken while that one stays missing, and the verdict is what tells the author so. Only a
    /// store's document is judged by the store; any other verdict clears as a landing write
    /// clears it. So does a verdict on a write the copy never took in, as the rules refused it
    /// or its author could no longer write the record: the store never had it to take, and the
    /// later write is its author's answer to it.
    pub(super) fn store_lacks_refused(
        &self,
        message: &neighbour_wire::NeighbourMsg,
        by: &tilo_user_identity::DeviceCert,
    ) -> Option<Vec<[u8; 32]>> {
        let neighbour_wire::NeighbourMsg::AppDocument {
            app_id,
            document_id,
            ..
        } = message
        else {
            return None;
        };
        if !is_store_document(document_id) {
            return None;
        }
        let at = (app_id.as_str(), document_id.as_str());
        let mut verdicts = self.peer().workspace().own_refusals_of(by, message);
        let copied = |verdict: &neighbour_wire::WriteRefusal| {
            (self.peer().publication()).admitted_write(at, verdict.author, verdict.seq)
        };
        verdicts.retain(copied);
        // Nearly every landing write has none, and the store's lock is shared with its readers.
        if verdicts.is_empty() {
            return None;
        }
        let mut store = self.resources.store_mut();
        let mut lacking: Vec<[u8; 32]> = (verdicts.iter())
            .flat_map(|verdict| verdict.changes.iter().copied())
            .filter(|change| !store.has_change(document_id, &ChangeHash(*change)))
            .collect();
        lacking.sort_unstable();
        lacking.dedup();
        (!lacking.is_empty()).then_some(lacking)
    }
}

impl HostedWorkspace {
    /// The workspace's store, with the types and verbs of the records the system keeps and of
    /// each app the workspace runs, at the version it runs and at every version it ran before,
    /// declared: what this device's writes and the members' are judged by. An app it never ran
    /// declares nothing here, and another workspace's version of it widens nothing.
    fn store_with_surfaces<'a>(
        &'a mut self,
        surfaces: &collab_types::app_surface::Surfaces,
    ) -> super::shared_store::StoreGuard<'a> {
        let named = surfaces
            .registered()
            .wrapping_add(*crate::surfaces::arrivals().borrow());
        // The system's own kind, which no app declares: a reference to another workspace's
        // record, whichever app's it is.
        {
            let mut store = self.resources.store_mut();
            if store
                .schema()
                .get(tilo_resource_store::reference::KIND)
                .is_none()
            {
                let _ = store.declare(tilo_resource_store::reference::schema());
            }
            // And the apps the workspace runs.
            if store
                .schema()
                .get(tilo_resource_store::apps::KIND)
                .is_none()
            {
                let _ = store.declare(tilo_resource_store::apps::schema());
            }
        }
        // Read from the apps' heads, and the versions read only when they move: a write of a
        // record costs a heads read, not every app's version built into a map again.
        let heads = apps_heads_hash(&self.peer());
        // A version whose surface is not here leaves the store declaring none of its types, and a
        // write of it is refused as a kind no surface declares. Such an app is looked for again
        // once its surface is here, by whatever route it came: a package installed here, content
        // a member sent, or a surface another start kept in the store.
        let retry = self
            .resources
            .undeclared
            .values()
            .chain(self.resources.undeclared_ran.iter().map(|(_, hash)| hash))
            .any(|hash| crate::surfaces::holds(&hex::encode(hash)));
        if self.resources.looked != (named, heads) || retry {
            let running: BTreeMap<String, [u8; 32]> = (self.peer().governance().app_versions())
                .into_iter()
                .filter_map(|installed| {
                    // A version that names no surface leaves it unknown, never empty: the surface
                    // this device runs the app with is what its record is judged by, as a reader
                    // of it reads the same ([`super::InWorkspace`]'s `installed_surface`).
                    let hash = installed
                        .release
                        .surface_hash()
                        .or_else(|| collab_types::app_surface::hash_of(&installed.release.app))?;
                    Some((hash, installed.release))
                })
                .map(|(hash, release)| (release.app, hash))
                .collect();
            // The system's own kinds, and the kinds of the versions the workspace runs, from the
            // packages this device holds or the surfaces it keeps. A record kind never depends on
            // an app having run since the start: a person's edits arriving by sync after a reboot
            // are judged by the version the workspace's governance says it runs.
            let mut types = undeclared_surfaces(surfaces, &mut self.resources.declared);
            let mut unresolvable: BTreeMap<String, [u8; 32]> = BTreeMap::new();
            for (app, hash) in &running {
                if self.resources.declared.get(app) == Some(hash) {
                    continue;
                }
                match running_types(surfaces, app, hash) {
                    Some(resources) => {
                        self.resources.declared.insert(app.clone(), *hash);
                        types.extend(resources.into_iter().map(|surface| (app.clone(), surface)));
                    }
                    None => {
                        unresolvable.insert(app.clone(), *hash);
                    }
                }
            }
            types.extend(self.earlier_types(surfaces, &running));
            if !unresolvable.is_empty() {
                tracing::debug!(
                    apps = %unresolvable
                        .iter()
                        .map(|(app, hash)| format!(
                            "{app} {} (this device runs {}, the process names {})",
                            hex::encode(hash),
                            surfaces.hash_of(app).map_or_else(|| "none".to_owned(), hex::encode),
                            collab_types::app_surface::hash_of(app)
                                .map_or_else(|| "none".to_owned(), hex::encode),
                        ))
                        .collect::<Vec<_>>()
                        .join(", "),
                    "the store waits for the surfaces of versions the workspace runs"
                );
            }
            self.resources.undeclared = unresolvable;
            self.resources.looked = (named, heads);
            self.apply_compiled_surfaces(surfaces, named, types);
            // A type that says when it is live lists what the store held before it said so.
            self.resources.publish_live();
        }
        self.resources.store_mut()
    }

    fn apply_compiled_surfaces(
        &self,
        surfaces: &collab_types::app_surface::Surfaces,
        named: u64,
        types: Vec<(String, tilo_actions::surface::Surface)>,
    ) {
        let mut store = self.resources.store_mut();
        let cache_key = compiled_schema_key(
            surfaces,
            named,
            &self.resources.declared,
            &self.resources.declared_ran,
        );
        if let Some(compiled) = lookup_compiled_schema(cache_key) {
            store.install_compiled_declarations(&compiled);
        } else {
            for (app, surface) in types {
                if let Err(error) = store.declare(Schema::of_app(&app, &surface)) {
                    tracing::error!(%error, "the store keeps the type its surface declared before");
                }
            }
            // A kind an app imports is its own to write, as the join its signed surface
            // declares (`reads`), though another app declares the kind.
            let apps: std::collections::BTreeSet<String> = surfaces
                .resources()
                .into_iter()
                .map(|(app, _)| app)
                .collect();
            for app in apps {
                for kind in surfaces.reads_of(&app) {
                    store.declare_import(&app, &kind);
                }
            }
            cache_compiled_schema(cache_key, store.compiled_declarations());
        }
    }

    /// The types of the versions the workspace ran before the ones it runs, `running` by app,
    /// and of the apps it ran and uninstalled, that the store has not declared yet: a record
    /// written under one of them was admitted where it was written, so every copy takes it in
    /// alike, by the version its history names, whatever version the copy runs when the record
    /// reaches it. A kind no version the workspace ran declares is declared by none of them.
    fn earlier_types(
        &mut self,
        surfaces: &collab_types::app_surface::Surfaces,
        running: &BTreeMap<String, [u8; 32]>,
    ) -> Vec<(String, tilo_actions::surface::Surface)> {
        let earlier: Vec<(String, [u8; 32])> = self
            .peer()
            .apps()
            .every_ran()
            .filter_map(|(app, release)| Some((app.to_owned(), release.surface_hash()?)))
            .filter(|(app, hash)| running.get(app) != Some(hash))
            .collect();
        self.resources.undeclared_ran.clear();
        let mut types = Vec::new();
        for (app, hash) in earlier {
            if self.resources.declared_ran.contains(&(app.clone(), hash)) {
                continue;
            }
            match running_types(surfaces, &app, &hash) {
                Some(resources) => {
                    types.extend(resources.into_iter().map(|surface| (app.clone(), surface)));
                    self.resources.declared_ran.insert((app, hash));
                }
                None => {
                    self.resources.undeclared_ran.insert((app, hash));
                }
            }
        }
        types
    }

    /// Declare the surface `named` when the workspace runs it, so the write is decided by it: a
    /// member's surface of another version widens nothing. `surfaces` are the ones every other
    /// declaration of this store reads: a store declared from two registries in turn would find
    /// each one new and declare every type again.
    #[cfg(feature = "apps")]
    fn ensure_surface(
        &mut self,
        surfaces: &collab_types::app_surface::Surfaces,
        app: &str,
        named: Option<&[u8; 32]>,
    ) {
        if named.is_some_and(|named| self.peer().running_surface(app) == Some(*named)) {
            drop(self.store_with_surfaces(surfaces));
        }
    }

    /// Ask to be let into the group of `readers` that seals `group`'s writes this device holds
    /// none of the keys of, once: reading a sealed write asks for nothing, and only the
    /// workspace's own group is asked for as its copy is held ([`Workspaces::take_part_in_keys`]).
    /// A device of a reader that only reads a record sealed to its readers, such as the person's
    /// own records on another of their devices, would otherwise never hold its keys. Asked with
    /// the lock let go; the key holders admit it with every key of the group's past, and the
    /// writes kept meanwhile are taken in once they are here
    /// ([`Workspaces::take_in_what_keys_open`]). A device that is no reader is let into nothing.
    fn ask_to_read(&mut self, wanted: &WantedKeys) {
        let (group, readers) = wanted.names();
        if (group == self.workspace() && readers == collab_types::EVERY_MEMBER)
            || !self
                .asked_keys
                .insert((group.to_owned(), readers.to_owned()))
        {
            return;
        }
        wanted.clone().ask_later();
    }

    /// Takes `author`'s write `envelope` of the store document `doc` of `app` into the
    /// workspace's store, `named` the reader set the write names in the clear. A sealed write is
    /// read with its reader set's keys, under the scope the document's id derives; a device that
    /// holds none keeps and forwards it, as it does any sealed write, and indexes nothing of it.
    ///
    /// A write that is one of an action's writes to several documents is taken with the others,
    /// once every one is here, unless `whole` says the caller keeps all of them now: a store
    /// that stops between two of them, or never gets one, holds none of them.
    ///
    /// The caller declared the surfaces the write is judged by first ([`Self::ensure_surface`],
    /// [`Workspaces::store_of`]).
    ///
    /// What the store refused of each write it took is pushed to `refused`, the action's other
    /// writes included: what a holder owes their authors a verdict on
    /// ([`Workspaces::file_store_refusals`]).
    ///
    /// # Errors
    /// The write does not open or decode, or the store cannot keep it.
    pub(super) async fn take_resources(
        &mut self,
        author: [u8; 32],
        (app, doc): (&str, &str),
        envelope: &collab_types::SignedOp,
        named: Option<&str>,
        whole: bool,
        refused: &mut Vec<StoreRefused>,
    ) -> Result<Taken, String> {
        // The reader set picks the key: every member's for `*`, else the set the store met the
        // document under, else the set the write names in the clear, when the id names that
        // set's digest.
        let in_id = collab_types::store_document_readers(doc).ok_or("not a resource document")?;
        let known = if in_id == collab_types::EVERY_MEMBER {
            Some(collab_types::EVERY_MEMBER.to_owned())
        } else {
            self.resources.readers(doc).or_else(|| {
                named
                    .filter(|readers| {
                        collab_types::reader_set_name(readers) == in_id
                            && collab_types::Readers::parse(readers).is_some()
                    })
                    .map(str::to_owned)
            })
        };
        let payload = match self
            .opened_payload((app, doc), envelope, known.as_deref())
            .await?
        {
            OpenedWrite::Payload(payload) => payload,
            OpenedWrite::Waiting(taken) => {
                if let Taken::Keys(wanted) = &taken {
                    self.ask_to_read(wanted);
                }
                return Ok(taken);
            }
            OpenedWrite::Unread(wanted) => {
                self.ask_to_read(&wanted);
                return Ok(Taken::Partial);
            }
            OpenedWrite::Lost => return Ok(Taken::Lost),
        };
        let (payload, action) =
            collab_types::WorkspaceCommit::split(&payload).map_err(|error| error.to_string())?;
        if action
            .as_ref()
            .is_some_and(|action| envelope.author.as_bytes() != &action.author.device)
        {
            return Err("a write carries an action another device made".into());
        }
        // A change larger than one frame comes as segments, each a write of its own: the store
        // takes it once the last is here.
        let Some(mutation) = self.resources.transfers.take(author, payload)? else {
            return Ok(Taken::Partial);
        };
        let (changes, named_in_document) = changes_of(mutation)?;
        let readers = known
            .or(named_in_document)
            .ok_or("a write of a resource document of readers this device never met")?;
        let Some(action) = action.filter(|action| !whole && action.parts.len() > 1) else {
            // A change the store refused is no change this device holds: it is not taken.
            return self.receive_changes(
                author,
                (app, doc),
                envelope,
                &readers,
                (changes, false),
                refused,
            );
        };
        let id = action.id();
        self.resources
            .actions
            .entry(id)
            .or_default()
            .push(ActionWrite {
                author,
                app: app.to_owned(),
                doc: doc.to_owned(),
                envelope: envelope.clone(),
                readers,
                changes,
            });
        if !self.action_here(&action, &id) {
            return Ok(Taken::Held);
        }
        let mut taken = Taken::Kept;
        for write in self.resources.actions.remove(&id).unwrap_or_default() {
            // A part the store refused is no change this device holds: the action is not whole.
            let part = self.receive_changes(
                write.author,
                (&write.app, &write.doc),
                &write.envelope,
                &write.readers,
                (write.changes, false),
                refused,
            )?;
            if matches!(taken, Taken::Kept) {
                taken = part;
            }
        }
        Ok(taken)
    }

    /// Take `writes`, this device's own changes of `doc` of `app` drafted against the store, into
    /// the store as `author`'s write `envelope` carries them: judged as every holder judges the
    /// write ([`Self::take_resources`]), from the changes the frame was sealed from rather than
    /// from the frame opened again.
    ///
    /// # Errors
    /// The store cannot keep it.
    #[tracing::instrument(level = "trace", name = "records.take_drafted", skip_all)]
    pub(super) fn take_drafted(
        &mut self,
        author: [u8; 32],
        (app, doc): (&str, &str),
        envelope: &collab_types::SignedOp,
        writes: &[tilo_resource_store::Written],
    ) -> Result<Taken, String> {
        let readers = writes
            .first()
            .ok_or("a resource write writes no change")?
            .readers
            .clone();
        let changes = writes.iter().map(|write| write.change.clone()).collect();
        self.receive_changes(
            author,
            (app, doc),
            envelope,
            &readers,
            (changes, true),
            &mut Vec::new(),
        )
    }

    /// The bytes of `envelope`, a write of `doc` of `app`: its own when it is written in the
    /// clear, else its readers' keys open it, which is what this device may not hold yet.
    async fn opened_payload(
        &self,
        (app, doc): (&str, &str),
        envelope: &collab_types::SignedOp,
        known: Option<&str>,
    ) -> Result<OpenedWrite, String> {
        let Some(metadata) = &envelope.encryption else {
            return Ok(OpenedWrite::Payload(envelope.payload.clone()));
        };
        let Some(readers) = known else {
            return Ok(OpenedWrite::Waiting(Taken::Partial));
        };
        let Some(device) = &self.device else {
            return Ok(OpenedWrite::Waiting(Taken::Partial));
        };
        // The group the write is sealed under, and the keys that open it: the document's own, or
        // the workspace's for every other scheme.
        let group = if let collab_types::EncryptionScheme::DocumentContentKey { group, .. } =
            metadata.scheme
        {
            let workspace = collab_types::WorkspaceId::parse(self.workspace())
                .ok_or("invalid resource workspace")?;
            let named = (readers != collab_types::EVERY_MEMBER).then_some(readers);
            let Some(scope) = neighbour_wire::KeyScope::document(workspace, app, doc, named)
                .filter(|scope| scope.group() == group)
            else {
                return Ok(OpenedWrite::Waiting(Taken::Partial));
            };
            scope.to_string()
        } else {
            self.workspace().to_owned()
        };
        let keys = device.group_keys_now(&group, readers).await;
        let wanted = || {
            Taken::Keys(super::wanted_keys::WantedKeys::new(
                device,
                group.clone(),
                readers.to_owned(),
            ))
        };
        let keys = match keys {
            KeysNow::Keys(keys) => keys,
            // A busy service has not looked for the keys yet.
            KeysNow::Busy => {
                return Ok(OpenedWrite::Waiting(Taken::Busy(WantedKeys::new(
                    device,
                    group.clone(),
                    readers.to_owned(),
                ))));
            }
            // The keys this device holds none of yet: the workspace is let go, they are waited
            // for, and the write is taken again ([`super::wanted_keys::write_with_keys`]).
            KeysNow::Uninvolved => return Ok(OpenedWrite::Waiting(wanted())),
            KeysNow::Absent(_) => {
                return Ok(OpenedWrite::Unread(WantedKeys::new(
                    device,
                    group.clone(),
                    readers.to_owned(),
                )));
            }
        };
        let ciphertext =
            collab_types::sealed_ciphertext(envelope).map_err(|error| error.to_string())?;
        // Sealed for the document's own scope, which its id derives, and no other.
        let scope = collab_types::document_artifact_id(app, self.workspace(), doc);
        match keys.open_content(scope, metadata, &ciphertext) {
            Ok(payload) => Ok(OpenedWrite::Payload(payload.to_vec())),
            // The epoch the write was sealed under is one this device does not hold yet: its
            // key's frame comes as the group advances, and the write is taken in once it has.
            Err(collab_types::ContentKeyError::MissingContentKey(_)) => {
                Ok(OpenedWrite::Waiting(wanted()))
            }
            // Sealed under a key of the epoch this device holds, but not that key: the group was
            // founded twice, and the write was sealed under the genesis that lost.
            Err(collab_types::ContentKeyError::ContentCrypto(tilo_seal::Error::WrongKey)) => {
                Ok(OpenedWrite::Lost)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// The documents of the writes held for actions whose other writes are not here yet.
    pub(super) fn held_action_documents(&self) -> Vec<String> {
        self.resources
            .actions
            .values()
            .flatten()
            .map(|write| write.doc.clone())
            .collect()
    }

    /// Whether every write of `action`, `id`, is here: held for it, or in the store already.
    fn action_here(&self, action: &collab_types::WorkspaceCommit, id: &[u8; 32]) -> bool {
        let held = self.resources.actions.get(id);
        let mut store = self.resources.store.lock();
        action.parts.iter().all(|part| {
            part.heads.iter().all(|head| {
                let hash = ChangeHash(*head);
                held.is_some_and(|writes| {
                    writes.iter().any(|write| {
                        write.doc == part.document
                            && write.changes.iter().any(|change| change.hash() == hash)
                    })
                }) || store.has_change(&part.document, &hash)
            })
        })
    }

    /// Take `changes`, `author`'s write `envelope` of `doc` of `app` for `readers`, into the
    /// store: whether any of them took effect. `whole` takes this device's own drafted changes
    /// all or none of them ([`Resources::receive`]). What it refused of a write taken change by
    /// change is pushed to `store_refused`, kept or not: a write of many records whose others
    /// the store took still reads otherwise here than its author wrote it.
    #[tracing::instrument(level = "trace", name = "records.receive", skip_all)]
    fn receive_changes(
        &mut self,
        author: [u8; 32],
        (app, doc): (&str, &str),
        envelope: &collab_types::SignedOp,
        readers: &str,
        (changes, whole): (Vec<AmChange>, bool),
        store_refused: &mut Vec<StoreRefused>,
    ) -> Result<Taken, String> {
        // Every change of one write is its author's: whether they may write the document is
        // asked once, of the workspace's one permission check, and so is who they are.
        let now = tilo_clock::wall();
        let permissions = self.peer().permissions(author, now);
        let placed = self.peer().placed_device(&author, now).is_some();
        let permitted = if placed {
            self.may_start(author, (app, doc), now)
        } else {
            match &permissions {
                Ok(member) => Self::member_may_start(member, (app, doc), now),
                Err(error) => Err(error.to_string()),
            }
        }
        .map_err(|why| format!("its author may not write {doc} of {app}: {why}"));
        // The workspace's governance alone says a key is its owner's backup runner: the governance
        // this copy holds as the write arrives, not the one it was written under.
        let runner = permissions.is_ok() && self.peer().governance().lists_backup_runner(&author);
        let author_person = match permissions {
            Ok(member) => member
                .acting
                .by
                .member_id()
                .and_then(|member| member.person_id())
                .and_then(person_bytes),
            Err(error) => {
                tracing::warn!(%error, "a write's author is no member of the workspace");
                None
            }
        };
        // The origin's write is the platform's own, and no app action makes it: it is admitted
        // only for the account whose sign-in its writer holds, in that account's place, read by
        // the person who wrote it. What it needs is read once for the whole write. Every other
        // change is its author's to make, and a platform verb's wider write the platform's.
        let stamps: Vec<collab_types::Stamp> = origin_stamps(&changes)
            .into_iter()
            .map(|(_, stamp)| stamp)
            .collect();
        let origin = if stamps.is_empty() {
            None
        } else {
            let ground = self.origin_ground(changes.iter().map(|change| (doc, change)));
            self.origin_leave(author, &stamps, false, &ground)
        };
        // Every other change is its author's to make: the grant the governance it was written
        // under gives them at its verb and each kind it touches, read once for the batch.
        let admit = WriteAdmission {
            origin,
            permitted,
            author,
            author_person,
            runner,
            grants: self.verb_grants(app, doc, envelope, author, now),
        };
        // A sealed write was decided, by members without its key, by the kinds its claims name;
        // the store refuses each change unless they are the kinds it reads. A claim that names no
        // kind was decided against the record's own surface, and is left to that.
        let claimed = |change: &AmChange| {
            envelope.encryption.as_ref()?;
            envelope
                .claims
                .iter()
                .find(|claim| claim.change == change.hash().0)
                .and_then(|claim| collab_types::claim::whole_edit_kinds(&claim.action))
                .filter(|kinds| !kinds.is_empty())
        };
        let received: Vec<Received> = changes
            .into_iter()
            .map(|change| Received {
                claimed: claimed(&change),
                change,
                author,
            })
            .collect();
        let taken = received.len();
        let mut refused = self
            .resources
            .receive(doc, readers, (received, whole), &admit)?;
        for (change, refusal) in &refused {
            tracing::info!(workspace = %self.workspace(), %doc, %change, ?refusal, "a member's change to a resource was refused");
        }
        if !whole && let Some(refusal) = StoreRefused::of((app, doc), envelope, &refused) {
            store_refused.push(refusal);
        }
        // A change refused for a kind no surface here declares yet is no final refusal: the store
        // keeps none of it, and the changes built on it wait there for it. The write is not taken
        // while it lacks that change, even when others of it were: it is answered with that
        // refusal, kept, and taken again once the version that declares the kind is here.
        let undeclared = refused.iter().position(|(_, refusal)| {
            matches!(refusal, tilo_resource_store::Refusal::Undeclared(_))
        });
        if let Some(at) = undeclared {
            refused.swap(0, at);
        }
        let applied = undeclared.is_none()
            && if whole {
                refused.is_empty()
            } else {
                refused.len() < taken
            };
        Ok(if applied {
            Taken::Kept
        } else {
            Taken::Refused(refused.into_iter().next().map(|(_, refusal)| refusal))
        })
    }

    /// What an origin's write is judged by, read once for `stamps`: the devices that may author
    /// it, each with the access it wrote under, where the records it touches and the records above
    /// them stand (`places`, read once for the batch), and the outside kind each kind declares.
    /// `None` when the write carries no change of the origin's.
    fn origin_leave(
        &self,
        author: [u8; 32],
        stamps: &[collab_types::Stamp],
        carried: bool,
        ground: &OriginGround,
    ) -> Option<OriginLeave> {
        if stamps.is_empty() {
            return None;
        }
        let now = tilo_clock::wall();
        // The device a change names is the one the workspace service wrote it for, and the
        // device that signed it is the one it came from: either may be the one that holds the
        // account's sign-in, and both are read against the membership now.
        let mut devices = BTreeSet::from([author]);
        devices.extend(stamps.iter().filter_map(device_of));
        let mut writers = std::collections::HashMap::new();
        for device in devices {
            let access = self.peer().permissions(device, now);
            if let Ok(access) = access {
                writers.insert(device, access);
            }
        }
        Some(OriginLeave {
            writers,
            places: std::sync::Arc::clone(&ground.places),
            origins: std::sync::Arc::clone(&ground.origins),
            accounts: std::sync::Arc::clone(&ground.accounts),
            carried,
        })
    }

    /// What every origin's leave of `changes` reads, read once for the batch.
    fn origin_ground<'a>(
        &self,
        changes: impl IntoIterator<Item = (&'a str, &'a AmChange)>,
    ) -> OriginGround {
        let store = self.resources.store.lock();
        let origins = declared_origins(&store);
        let places = origin_places(&store, changes);
        drop(store);
        OriginGround {
            places: std::sync::Arc::new(places),
            accounts: std::sync::Arc::new(account_services(&origins)),
            origins: std::sync::Arc::new(origins),
        }
    }

    /// The origin's leave for each document the `writes` touch by the origin's write, read once
    /// for the batch these writes are checked in.
    fn origin_leaves(
        &self,
        author: [u8; 32],
        writes: &[tilo_resource_store::Written],
        carried: bool,
    ) -> std::collections::HashMap<String, OriginLeave> {
        let mut stamps: BTreeMap<String, Vec<collab_types::Stamp>> = BTreeMap::new();
        for write in writes {
            if let Some(stamp) = collab_types::Stamp::of(&write.change)
                && stamp.verb == collab_types::Stamp::ORIGIN_VERB
            {
                stamps.entry(write.doc.clone()).or_default().push(stamp);
            }
        }
        if stamps.is_empty() {
            return std::collections::HashMap::new();
        }
        let ground = self.origin_ground(
            writes
                .iter()
                .map(|write| (write.doc.as_str(), &write.change)),
        );
        stamps
            .into_iter()
            .filter_map(|(doc, stamps)| {
                self.origin_leave(author, &stamps, carried, &ground)
                    .map(|leave| (doc, leave))
            })
            .collect()
    }

    /// What a call of `app`'s action `action` needs, as the app's declaration of it in this
    /// workspace's store says ([`VerbGrants::call_need`]), with every surface this device knows
    /// (`surfaces`) declared: the kind it is judged at and the field it sits under. `None` for an
    /// action no declaration names.
    pub(crate) fn call_need(
        &mut self,
        surfaces: &collab_types::app_surface::Surfaces,
        app: &str,
        action: &str,
    ) -> Option<tilo_actions::ActionNeed> {
        VerbGrants::call_need(self.store_with_surfaces(surfaces).schema(), app, action)
    }

    /// The grant lookup for a write of `app` by `author`: what the governance the write names
    /// gives them, read once for the batch.
    fn verb_grants(
        &self,
        app: &str,
        doc: &str,
        envelope: &collab_types::SignedOp,
        author: [u8; 32],
        now: web_time::SystemTime,
    ) -> VerbGrants {
        // Judged on a copy: the governance a write names is forked from its history, which takes
        // long, and every read of the replica, the broker's among them, would wait it out.
        let access = self
            .peer
            .read(tilo_peer_state::StatePeer::clone)
            .permissions_as_written(app, doc, envelope, now)
            .map_err(|error| error.to_string());
        VerbGrants::of(access, app, author, now)
    }

    /// A newly joined device can read a root device's answer from a checkpoint before the
    /// older updates arrive. A checkpoint claims every change under the current signer,
    /// so only carry forward that person's own edits and the exact derived founding.
    /// Other people's edits stay in their original signed writes.
    fn draft_resource_bytes(
        &self,
        (app, doc): (&str, &str),
        device: &super::MemberDevice,
        writes: &[tilo_resource_store::Written],
        founding: bool,
    ) -> Result<(Vec<u8>, bool), String> {
        use super::asked_kept;

        let delta: Vec<u8> = writes
            .iter()
            .flat_map(|write| write.change.raw_bytes().iter().copied())
            .collect();
        if founding
            || app != tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER
            || doc != asked_kept::asked_document()
        {
            return Ok((delta, founding));
        }
        let store = self.resources.store.lock();
        let Some(held) = store.document(doc) else {
            return Ok((delta, false));
        };
        let Some(derived) = store
            .founding(asked_kept::KIND, asked_kept::RECORD)
            .map_err(|error| error.to_string())?
        else {
            return Ok((delta, false));
        };
        let own = super::authored::own_edit(&device.cert, held);
        if own.is_empty()
            || held.get_heads().is_empty()
            || writes
                .iter()
                .any(|write| write.change.message() != Some(own.as_str()))
            || held.get_changes_meta(&[]).iter().any(|change| {
                change.message.as_deref() != Some(own.as_str())
                    && !derived.iter().any(|step| step.hash() == change.hash)
            })
        {
            return Ok((delta, false));
        }
        let mut merged = held.clone();
        drop(store);
        merged
            .load_incremental(&delta)
            .map_err(|error| error.to_string())?;
        if !merged.get_missing_deps(&[]).is_empty() {
            return Ok((delta, false));
        }
        Ok((merged.save(), true))
    }

    async fn draft_resource_document(
        &self,
        peer: &tilo_peer_state::StatePeer,
        device: &super::MemberDevice,
        app: &str,
        writes: &[tilo_resource_store::Written],
        context: DraftContext<'_>,
    ) -> Result<Vec<collab_types::SignedOp>, Unkept> {
        let now = tilo_clock::wall();
        let write = writes.first().ok_or("a resource write writes no change")?;
        let named = (collab_types::is_store_document(&write.doc)
            && write.readers != collab_types::EVERY_MEMBER)
            .then_some(write.readers.as_str());
        let isolated = peer.requires_document_keys(app, &write.doc, now)?;
        let group = if isolated {
            let workspace =
                collab_types::WorkspaceId::parse(self.workspace()).ok_or("invalid workspace id")?;
            neighbour_wire::KeyScope::document(workspace, app, &write.doc, named)
                .ok_or_else(|| {
                    format!(
                        "{app}'s document {} names a reader set other than its readers {}",
                        write.doc, write.readers
                    )
                })?
                .to_string()
        } else {
            self.workspace().to_owned()
        };
        let key_device = self
            .device
            .as_ref()
            .ok_or("this device holds no group keys")?;
        // Looked up, never waited for: the workspace's lock is taken here. Keys this device has
        // none of yet are waited for with the lock let go ([`super::wanted_keys`]): a document's own
        // group, which its first write opens, or a reader set this device came to when the
        // workspace gained a member, opened as its reads of it open it.
        let keys = match key_device.group_keys(&group, &write.readers, false).await {
            Some(Ok(keys)) => keys,
            None if !isolated => {
                return Err("this device holds no keys of the document's readers yet".into());
            }
            // A document's group this device has not opened yet is none it knows of at all.
            Some(Err(_)) | None => {
                return Err(Unkept::Keys(WantedKeys::new(
                    key_device,
                    group,
                    write.readers.clone(),
                )));
            }
        };
        let founding = !peer.holds_document(app, &write.doc);
        if founding {
            // A document nobody holds yet is founded by its writes alone: each builds on the
            // ones before it.
            let mut made = BTreeSet::new();
            for write in writes {
                if !write.change.deps().iter().all(|dep| made.contains(dep)) {
                    return Err(
                        "the workspace has not opened this resource's signed history".into(),
                    );
                }
                made.insert(write.change.hash());
            }
        }
        // The changes as they are, one after another: a founding's whole document too, which
        // every holder loads from its changes as from a saved document, without the
        // compression a save of a few changes spends most of its time setting up.
        let (bytes, snapshot) =
            self.draft_resource_bytes((app, &write.doc), device, writes, founding)?;
        #[cfg(test)]
        write_work::sealed(bytes.len());
        let (envelopes, _) = tilo_peer_state::owner::draft_local_write(
            peer,
            self.workspace(),
            &device.device(),
            tilo_peer_state::owner::LocalWrite {
                app,
                document: &write.doc,
                readers: named,
                changes: &bytes,
                founding,
                snapshot,
                sealed: Some(&keys),
                commit: context.action,
                running_version: true,
                now: tilo_clock::wall(),
            },
        )
        .map_err(|error| error.to_string())?;
        // A split frame still names the kinds of the whole change.
        let kinds = if let Some(history) = context.history {
            history.kinds(&mut self.resources.store.lock(), writes)?
        } else {
            writes
                .iter()
                .map(|w| (w.change.hash().0, self.resources.written_kinds(w)))
                .filter(|(_, kinds)| !kinds.is_empty())
                .collect()
        };
        // Signed once, where it is numbered: a drafted envelope is signed by nothing that
        // reads it before [`Self::admit_resource_write`] numbers it, and numbering signs what
        // the reserved sequence changed.
        envelopes
            .into_iter()
            .map(|mut envelope| {
                if envelope.encryption.is_some() {
                    peer.name_record_kinds((app, &write.doc), &mut envelope, &kinds);
                }
                Ok(envelope)
            })
            .collect()
    }
}

/// The device's own reads and writes of a workspace's store, for the tests of the work
/// its agents do on an app's resources.
impl Workspaces {
    /// Answer the read `command` from the store of `workspace`, with only what `person` (their
    /// root, in hex) may read, as an app's window reads it: what a test of the agents' work on an
    /// app's resources stands on.
    ///
    /// # Errors
    /// The workspace is not held here, or `command` writes.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn read_store_as(
        &self,
        workspace: &str,
        person: &str,
        command: &collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        if command.writes() {
            return Err("a read of the store writes nothing".to_owned());
        }
        self.resource_read(workspace, person, command).await
    }

    /// Take `documents` (each whole, by its id) into the store of `workspace`, as a member's
    /// device's writes reach it by sync: what the tests of the agents' work on an app's
    /// resources stand on, the app running where it runs, on a device.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn take_documents(&self, workspace: &str, documents: Vec<(String, Vec<u8>)>) {
        let state = super::fixtures::needed(
            self.workspace(workspace).await,
            &format!("a test's documents reach the workspace {workspace}"),
        );
        let mut hosted = state.lock().await;
        let mut store = hosted.store_with_surfaces(&self.inner.host.surfaces);
        for (doc, bytes) in documents {
            super::fixtures::needed(
                store.load(&doc, &bytes),
                &format!("a test's document {doc} loads"),
            );
        }
        drop(store);
        drop(hosted);
    }
}

/// What a test reads of a workspace's store and the replica beside it: the documents the store
/// placed, what its index holds of them, and the writes the replica keeps of them.
///
/// A test outside this package reads a member's write back through these, as it reads any other
/// answer of the service: the store's own lock and projection stay here.
#[cfg(feature = "test-support")]
impl Workspaces {
    /// How many of `workspace`'s documents the store read into memory: what a start that read
    /// the index's snapshots leaves at none.
    pub async fn store_in_memory(&self, workspace: &str) -> usize {
        let Ok(state) = self.workspace(workspace).await else {
            return 0;
        };
        let mut hosted = state.lock().await;
        hosted
            .store_with_surfaces(&self.inner.host.surfaces)
            .in_memory()
    }

    /// How many queries an app holds open on `workspace`'s store.
    pub async fn store_queries_opened(&self, workspace: &str) -> usize {
        let Ok(state) = self.workspace(workspace).await else {
            return 0;
        };
        let hosted = state.lock().await;
        hosted.resources.opened.len()
    }

    /// Hold `query` open for the app `context` names, in its workspace, as
    /// [`Self::open_resources`] does: what a test of the pages a write sends reads.
    ///
    /// # Errors
    /// As [`Self::open_resources`].
    #[cfg(feature = "apps")]
    pub async fn open_resource_query(
        &self,
        context: &tilo_broker_core::services::ResourceRequestContext,
        query: collab_types::store::Query,
    ) -> Result<tokio::sync::mpsc::UnboundedReceiver<collab_types::store::Page>, String> {
        self.open_resources(context, query).await
    }

    /// Whether `workspace`'s replica holds document `doc` of `app`: what the store placed and
    /// what the member's device wrote there.
    pub async fn peer_holds(&self, workspace: &str, app: &str, doc: &str) -> bool {
        let Ok(state) = self.workspace(workspace).await else {
            return false;
        };
        let hosted = state.lock().await;
        hosted.peer().holds_document(app, doc)
    }

    /// The kinds the replica's sealed writes of `doc`, `app`'s, claim, each write's as one set:
    /// what a member without the document's key decides the edit after the first write by.
    pub async fn sealed_claims(
        &self,
        workspace: &str,
        app: &str,
        doc: &str,
    ) -> Vec<std::collections::BTreeSet<String>> {
        let Ok(state) = self.workspace(workspace).await else {
            return Vec::new();
        };
        let hosted = state.lock().await;
        hosted
            .peer()
            .publication()
            .sealed_history(app, doc)
            .iter()
            .flat_map(|op| op.claims.iter())
            .filter_map(|claim| collab_types::claim::whole_edit_kinds(&claim.action))
            .collect()
    }

    /// Take the member's write `envelope` of `doc`, `app`'s, into `workspace`'s store, `author`
    /// the device that wrote it: whether any change of it took effect, as
    /// [`Self::absorb_member_write`] takes a whole body.
    ///
    /// # Errors
    /// The write does not open or decode, or the store cannot keep it.
    pub async fn take_member_write(
        &self,
        workspace: &str,
        (app, doc): (&str, &str),
        author: [u8; 32],
        envelope: &collab_types::SignedOp,
    ) -> Result<bool, String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let mut hosted = state.lock().await;
        drop(hosted.store_with_surfaces(&self.inner.host.surfaces));
        let taken = hosted
            .take_resources(author, (app, doc), envelope, None, false, &mut Vec::new())
            .await;
        self.follow_apps(&mut hosted);
        drop(hosted);
        taken.map(|taken| matches!(taken, Taken::Kept | Taken::Held))
    }

    /// Hold `workspace` as a write holds it from the moment it is drafted until its change is
    /// kept, until the answer is dropped: what a test that reads a page while a write holds the
    /// workspace holds.
    ///
    /// # Errors
    /// This device holds no such workspace.
    pub async fn hold_workspace(&self, workspace: &str) -> Result<impl Send, String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        Ok(state.lock_owned().await)
    }

    /// Keep `commit`, a signed body this device's own roles wrote, and carry it, answering from
    /// where the frames of `workspace_id` stand.
    ///
    /// # Errors
    /// The body does not decode, or the document could not be kept.
    pub fn carry_document(
        &self,
        workspace_id: tilo_server_protocol::WorkspaceId,
        author: [u8; 32],
        commit: &crate::workspace_documents::HostCommit,
    ) -> Result<u64, String> {
        self.inner.records.carry(workspace_id, author, commit)
    }
}

/// What became of a kept write through [`Workspaces::replay_resource_write`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Restored {
    /// The store's projection holds it, and did not before.
    Taken,
    /// The store's projection held it already.
    Held,
    /// A sealed resource write this device may read, kept until the key of the epoch it was
    /// sealed under, the rest of a change it is a segment of, or the version of its app that
    /// declares its kind, arrives: the metadata names the epoch whose key it waits for.
    Waiting(collab_types::EncryptionMetadata),
    /// A sealed resource write this device may read, sealed under keys of its group that lost to
    /// another genesis: only its author can make it again, under the keys that won. The metadata
    /// names the epoch it was sealed under.
    Lost(collab_types::EncryptionMetadata),
    /// Nothing the store places: not a resource document, written in the clear, a write peer
    /// admission does not hold, or one it refused.
    NotOurs,
}

impl Workspaces {
    /// Restore the store projection of a sealed frame that passed peer admission, and answer what
    /// became of it: the projection holds it, it waits for the key of the epoch it was sealed
    /// under or the rest of a change it is a segment of, or nothing here places it.
    pub(super) async fn replay_resource_write(
        &self,
        hosted: &mut HostedWorkspace,
        author: [u8; 32],
        message: &neighbour_wire::NeighbourMsg,
    ) -> Restored {
        (self.replay_judged(hosted, author, message, &mut Vec::new())).await
    }

    /// [`Self::replay_resource_write`], adding what the store refused of the write to `refused`
    /// for the holder to file.
    pub(super) async fn replay_judged(
        &self,
        hosted: &mut HostedWorkspace,
        author: [u8; 32],
        message: &neighbour_wire::NeighbourMsg,
        refused: &mut Vec<StoreRefused>,
    ) -> Restored {
        let neighbour_wire::NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            readers,
            ..
        } = message
        else {
            return Restored::NotOurs;
        };
        if !is_store_document(document_id)
            || envelope.encryption.is_none()
            || !hosted
                .peer()
                .publication()
                .has_sealed_write(app_id, document_id, envelope)
        {
            return Restored::NotOurs;
        }
        drop(self.store_of(&mut *hosted));
        let before = hosted.resources.heads(document_id);
        let restored = match hosted
            .take_resources(
                author,
                (app_id, document_id),
                envelope,
                readers.as_deref(),
                false,
                refused,
            )
            .await
        {
            Ok(Taken::Kept) if hosted.resources.heads(document_id) == before => Restored::Held,
            Ok(Taken::Kept) => Restored::Taken,
            // Held for the rest of its action, which the store takes with it.
            Ok(Taken::Held) => Restored::Held,
            // A kind whose app version has not reached this copy yet is no refusal of the
            // write: it is kept, as a write sealed under a key not here yet is, and taken in
            // once the version the workspace runs is here, which asks for a replay as the app
            // list moves ([`Self::follow_apps`]) or its surface arrives ([`Self::follow`]).
            Ok(Taken::Refused(Some(tilo_resource_store::Refusal::Undeclared(_)))) => {
                match envelope.encryption {
                    Some(metadata) => Restored::Waiting(metadata),
                    None => Restored::NotOurs,
                }
            }
            Ok(Taken::Refused(_)) => Restored::NotOurs,
            // Retry after the pass. If the keys are here, no key change will wake this write.
            Ok(Taken::Busy(wanted)) => {
                self.take_in_after_the_pass(hosted, wanted);
                match envelope.encryption {
                    Some(metadata) => Restored::Waiting(metadata),
                    None => Restored::NotOurs,
                }
            }
            // Not placed yet: the epoch's key or the rest of a segmented change is still on its
            // way, and the write is taken in when it lands.
            Ok(Taken::Partial | Taken::Keys(_)) => match envelope.encryption {
                Some(metadata) => Restored::Waiting(metadata),
                None => Restored::NotOurs,
            },
            Ok(Taken::Lost) => match envelope.encryption {
                Some(metadata) => Restored::Lost(metadata),
                None => Restored::NotOurs,
            },
            Err(error) => {
                tracing::warn!(workspace = %hosted.workspace(), %document_id, %error, "a retained resource write was not restored");
                Restored::NotOurs
            }
        };
        self.follow_apps(&mut *hosted);
        restored
    }

    /// Takes `message`, `author`'s write, into `workspace`'s store when it writes a document the
    /// store placed, and hands it back so the workspace's replica keeps it; any other write is
    /// handed back untaken.
    pub(super) async fn absorb_resources(
        &self,
        workspace: &str,
        author: [u8; 32],
        message: neighbour_wire::NeighbourMsg,
    ) -> Result<Option<neighbour_wire::NeighbourMsg>, String> {
        let neighbour_wire::NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            readers,
            ..
        } = &message
        else {
            return Ok(Some(message));
        };
        if !is_store_document(document_id) {
            return Ok(Some(message));
        }
        if envelope
            .encryption
            .and_then(|metadata| metadata.retention())
            .is_none()
        {
            return Ok(None);
        }
        let held = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let mut hosted = std::sync::Arc::clone(&held).lock_owned().await;
        let now = tilo_clock::wall();
        let started = hosted.may_start(author, (app_id, document_id), now);
        let mut candidate = hosted.peer().clone();
        let received = candidate.receive_from(
            tilo_peer_state::TransportOrigin::RetainedServerDelta(author),
            message.clone(),
            now,
        );
        if let Err(why) = started {
            // A write its author made before an administrator removed them reaches no copy, as no
            // member's write may now; it is still theirs, signed, of an app the workspace runs,
            // and they are told it was refused.
            let removed = hosted.peer().governance().removed_device(author)
                && hosted.peer().governance().app_version(app_id).is_some()
                && envelope.author.as_bytes() == &author
                && collab_types::verify_op(envelope).is_ok();
            if removed
                || received.is_ok()
                    && candidate
                        .publication()
                        .has_sealed_write(app_id, document_id, envelope)
            {
                self.refuse_unstarted(hosted, (app_id, document_id), envelope, &why)
                    .await;
            }
            return Ok(None);
        }
        received.map_err(|error| error.to_string())?;
        if !candidate
            .publication()
            .has_sealed_write(app_id, document_id, envelope)
        {
            return Ok(None);
        }
        // The store judges the change by the types and verbs of the app surfaces this device
        // knows, so they are declared before the change reaches it, as a restored write finds
        // them ([`Self::replay_resource_write`]): a store that declared none admits none.
        drop(self.store_of(&mut hosted));
        let mut refused = Vec::new();
        let mut taken = hosted
            .take_resources(
                author,
                (app_id, document_id),
                envelope,
                readers.as_deref(),
                false,
                &mut refused,
            )
            .await;
        // Wait only for the pass. If the keys are absent, take_resources keeps the sealed
        // write and asks for them without blocking receipt of the rest of the action.
        while let Ok(Taken::Busy(wanted)) = &taken {
            let wanted = wanted.clone();
            drop(hosted);
            wanted.wait_for_pass().await;
            hosted = std::sync::Arc::clone(&held).lock_owned().await;
            drop(self.store_of(&mut hosted));
            refused.clear();
            taken = hosted
                .take_resources(
                    author,
                    (app_id, document_id),
                    envelope,
                    readers.as_deref(),
                    false,
                    &mut refused,
                )
                .await;
        }
        if matches!(&taken, Ok(Taken::Partial | Taken::Keys(_))) {
            // A write this device cannot place yet — sealed under an epoch whose key it holds not,
            // or a change whose rest is on its way — is kept for the replay that runs once what it
            // waits for lands ([`Workspaces::take_part_in_keys`]).
            hosted.keys_wanted.notify_one();
        }
        self.follow_apps(&mut hosted);
        // The write is told to whoever follows the workspace's records once, where the
        // workspace's replica takes it in ([`Workspaces::absorb_carried`]): the store's
        // projection of a write is no second write to tell them of.
        let _ = taken?;
        let mut staged = Vec::new();
        self.file_store_refusals(&mut hosted, refused, &mut staged)
            .await;
        drop(hosted);
        self.finish_verdicts(staged);
        // The workspace's own replica keeps the document the store indexed, as it keeps every
        // document a member wrote: a change of it is drafted after it, and the workspace's other
        // members follow it as they follow any.
        Ok(Some(message))
    }

    /// File this device's verdict on `envelope`, a member's write of `doc` of `app` the
    /// workspace's rules would take, whose author may not write the record now (`why`): the
    /// rules judge a write by the governance it was written under, and the store asks of now, so
    /// it refuses the write whole.
    async fn refuse_unstarted(
        &self,
        mut hosted: tokio::sync::OwnedMutexGuard<HostedWorkspace>,
        (app, doc): (&str, &str),
        envelope: &collab_types::SignedOp,
        why: &str,
    ) {
        let refused = StoreRefused {
            app: app.to_owned(),
            doc: doc.to_owned(),
            envelope: envelope.clone(),
            changes: envelope.claims.iter().map(|claim| claim.change).collect(),
            refusal: tilo_peer_state::AdmissionError::forbidden(why),
        };
        let mut staged = Vec::new();
        self.file_store_refusals(&mut hosted, vec![refused], &mut staged)
            .await;
        drop(hosted);
        self.finish_verdicts(staged);
    }

    /// File this device's verdict on each member's write of `refused` its store refused, as
    /// [`Self::file_refusal`] files one on a write the workspace's rules refused, and publish it
    /// as the workspace's next governance: the write's author reads it there, and every member
    /// keeps it. This device's own writes are answered to whoever made them, never filed, and a
    /// member's copy files none: only the device holding the workspace judges a member's write.
    /// The verdicts are staged in `staged`, made durable once the workspace is let go
    /// ([`Self::finish_verdicts`]).
    async fn file_store_refusals(
        &self,
        hosted: &mut HostedWorkspace,
        refused: Vec<StoreRefused>,
        staged: &mut Vec<crate::workspace_documents::Carrying>,
    ) {
        let host = &self.inner.host;
        let refused: Vec<StoreRefused> = refused
            .into_iter()
            .filter(|refused| refused.envelope.author.as_bytes() != &host.cert.device_public_key)
            .collect();
        if refused.is_empty() || hosted.member.is_some() {
            return;
        }
        let now = tilo_clock::wall();
        let filed = hosted.change(
            &host.key,
            now,
            |_, candidate| {
                let mut filed = false;
                for refused in refused {
                    filed |= candidate.workspace_mut().refuse_changes(
                        &host.cert,
                        (&refused.app, &refused.doc),
                        (&refused.envelope, refused.changes),
                        &refused.refusal,
                        &host.key,
                        now,
                    )?;
                }
                Ok((filed, filed))
            },
            |record, _| Ok(record.collaboration.clone()),
        );
        let kept = match filed {
            Ok(true) => self.settle_staged(hosted, staged).await,
            filed => filed.map(drop),
        };
        if let Err(error) = kept {
            tracing::warn!(workspace = %hosted.workspace(), %error, "the host did not publish its store's refusal of a member's write");
        }
    }

    /// Make the verdicts [`Self::file_store_refusals`] staged durable, the workspace let go.
    fn finish_verdicts(&self, staged: Vec<crate::workspace_documents::Carrying>) {
        if let Err(error) = self.inner.records.finish(staged) {
            tracing::warn!(%error, "the host did not keep its store's refusal of a member's write");
        }
    }

    /// Commit an existing, staged resource update while the workspace remains held.
    /// Check the same store and peer admissions that will take the retained frame.
    #[cfg(any(feature = "apps", feature = "agents"))]
    async fn commit_resource_update(
        &self,
        hosted: &mut HostedWorkspace,
        device: &super::MemberDevice,
        app: &str,
        write: &tilo_resource_store::Written,
        still_live: impl FnOnce(&HostedWorkspace) -> bool,
    ) -> Result<(), Unkept> {
        let document = &write.doc;
        let author = device.device();
        let now = tilo_clock::wall();
        // A document of the workspace's store is signed for the app whose route already holds
        // it, whichever app's process writes it ([`routed_app`]).
        let routed = routed_app(
            hosted,
            &hosted.peer(),
            &self.inner.host.surfaces,
            app,
            document,
            Proposed::Batch(std::slice::from_ref(write)),
        )?;
        let app = routed.as_str();
        hosted.may_start(author, (app, document), now)?;
        // A staged edit is a delta. Recover its signed base from the same
        // retained history the workspace replays on open.
        if !hosted.peer().holds_document(app, document) {
            self.recall(hosted).await?;
            if !hosted.peer().holds_document(app, document) {
                return Err("the workspace has not opened this resource's signed history".into());
            }
        }
        let mut candidate = hosted.peer().clone();
        let (envelope, messages) = self
            .admit_resource_write(
                hosted,
                &mut candidate,
                device,
                app,
                (std::slice::from_ref(write), DraftContext::default()),
            )
            .await?;
        let kept = if still_live(hosted) {
            self.keep_resource_write(
                hosted,
                device,
                app,
                (std::slice::from_ref(write), true),
                &messages,
                true,
                true,
            )
            .await
        } else {
            Err(Unkept::Refused(
                "the resource writer is no longer authorized".to_owned(),
            ))
        };
        if kept.is_err() {
            self.unnumber_envelopes((hosted.workspace_id(), app, document, author), &envelope);
        }
        kept
    }
    async fn admit_resource_write(
        &self,
        hosted: &HostedWorkspace,
        candidate: &mut tilo_peer_state::StatePeer,
        device: &super::MemberDevice,
        app: &str,
        (writes, context): (&[tilo_resource_store::Written], DraftContext<'_>),
    ) -> Result<
        (
            Vec<collab_types::SignedOp>,
            Vec<neighbour_wire::NeighbourMsg>,
        ),
        Unkept,
    > {
        let write = writes.first().ok_or("a resource write writes no change")?;
        let document = &write.doc;
        let author = device.device();
        let now = tilo_clock::wall();
        hosted.may_start(author, (app, document), now)?;
        let mut envelopes = hosted
            .draft_resource_document(candidate, device, app, writes, context)
            .instrument(tracing::trace_span!("records.seal"))
            .await?;
        let line = (hosted.workspace_id(), app, document.as_str(), author);
        self.number_envelopes(candidate, line, &*device.signer, &mut envelopes)?;
        // What a refused admission hands back: the numbers it took, not a second copy of the
        // envelopes it took them for.
        let numbers = envelopes.first().map(|first| {
            (
                first.seq,
                u64::try_from(envelopes.len()).unwrap_or(u64::MAX),
            )
        });
        let admitted = self
            .admit_numbered(
                hosted,
                candidate,
                (app, author, now),
                (writes, context.action),
                envelopes,
            )
            .await;
        if admitted.is_err()
            && let Some((first, count)) = numbers
        {
            self.unnumber(line, first, count);
        }
        admitted
    }

    /// [`Self::admit_resource_write`] of `writes`, drafted and numbered as `envelopes`.
    async fn admit_numbered(
        &self,
        hosted: &HostedWorkspace,
        candidate: &mut tilo_peer_state::StatePeer,
        (app, author, now): (&str, [u8; 32], web_time::SystemTime),
        (writes, action): (
            &[tilo_resource_store::Written],
            Option<&collab_types::WorkspaceCommit>,
        ),
        envelopes: Vec<collab_types::SignedOp>,
    ) -> Result<
        (
            Vec<collab_types::SignedOp>,
            Vec<neighbour_wire::NeighbourMsg>,
        ),
        Unkept,
    > {
        let write = writes.first().ok_or("a resource write writes no change")?;
        let document = &write.doc;
        let device_keys = hosted
            .device
            .as_ref()
            .ok_or("this device holds no group keys")?;
        let scoped = hosted.peer().requires_document_keys(app, document, now)?;
        // The draft found the group's keys: they are looked up, not waited for under the lock.
        // The key service can be in a pass of its own all the same, and a document's group can
        // still be being founded: keys that are not here yet are waited for with the lock let
        // go, and the write made again ([`super::wanted_keys::write_with_keys`]).
        let ask = crate::documents::sealed::DocumentKeyAsk::of(
            device_keys,
            hosted.workspace(),
            (app, document),
            scoped,
            Some(write.readers.clone()),
        )?;
        let keys = super::wanted_keys::looked_up(device_keys, ask).await?;
        // The frames the write goes out as, built where it is admitted: the keep carries these
        // rather than framing the same envelopes a second time.
        let frames =
            Self::resource_write_messages(hosted.workspace_id(), author, app, write, &envelopes)?;
        let mut taken = None;
        let receiving = tracing::trace_span!("records.receive").entered();
        for message in &frames {
            let report = candidate
                .receive_from_report(
                    tilo_peer_state::TransportOrigin::RetainedServerDelta(author),
                    message.clone(),
                    now,
                )
                .map_err(|error| error.to_string())?;
            taken = Some((
                report.summary().clone(),
                format!("{:?}", report.primary()),
                matches!(
                    report.primary(),
                    tilo_peer_state::InputDisposition::Accepted(_)
                ),
            ));
        }
        drop(receiving);
        let (taken, decided, accepted) =
            taken.ok_or("a resource change was drafted as no write")?;
        // One write of an action across several documents reads only once the action is whole:
        // the workspace took it in when nothing held it back or refused it.
        if action.is_some_and(|action| action.parts.len() > 1)
            && !taken.deferred
            && taken.incomplete.is_none()
            && taken.rejected == 0
        {
            return Ok((envelopes, frames));
        }
        // A sealed document's writes are no changes of the cleartext this device opens it to:
        // what says one landed is the disposition the admission reported for it. Opening the
        // document to confirm it would decrypt and merge its whole history on every write, so a
        // list that grows by a write at a time grows slower with each; it is opened only to say
        // why a write did not land. A document that travels in the clear is looked for in the
        // document itself, which reads as it is saved.
        let sealed = candidate.publication().is_sealed_document(app, document);
        if sealed && accepted {
            return Ok((envelopes, frames));
        }
        // The write's surface, the workspace's and this device's.
        let named = envelopes.last().and_then(|envelope| envelope.surface);
        let known = collab_types::app_surface::hash_of(app);
        let held = named.is_some_and(|hash| {
            known == Some(hash) || crate::surfaces::read(&hex::encode(hash)).is_some()
        });
        let versions = surface_standing(app, [named, candidate.running_surface(app), known], held);
        let opened = candidate
            .publication()
            .opened_document(app, document, &mut keys.open())?
            .ok_or_else(|| {
                // A write the workspace keeps nothing of is held back or refused: saying only
                // that its document does not open leaves the reason nowhere.
                format!(
                    "the workspace took no write of {document} of {app}: {decided}, held back {} \
                     (waiting for {}), duplicate {}, refused {}; {versions}",
                    taken.deferred,
                    taken.incomplete.as_deref().unwrap_or("nothing"),
                    taken.duplicate,
                    taken.rejected
                )
            })?;
        for write in writes {
            resource_write_landed(&opened, sealed, accepted, write, &decided, &taken)?;
        }
        Ok((envelopes, frames))
    }

    /// The frames `write`'s `envelopes` go out as, `author`'s for `app`: what
    /// [`crate::workspace_documents::WorkspaceDocuments::carry_all`] keeps once the store holds
    /// the write.
    fn resource_write_messages(
        workspace_id: tilo_server_protocol::WorkspaceId,
        author: [u8; 32],
        app: &str,
        write: &tilo_resource_store::Written,
        envelopes: &[collab_types::SignedOp],
    ) -> Result<Vec<neighbour_wire::NeighbourMsg>, String> {
        let document = &write.doc;
        let named = (collab_types::is_store_document(document)
            && write.readers != collab_types::EVERY_MEMBER)
            .then_some(write.readers.as_str());
        envelopes
            .iter()
            .map(|envelope| {
                Self::local_document_message(workspace_id, author, app, document, named, envelope)
            })
            .collect()
    }

    /// Have the store take `write`, and carry its frames `messages` to every device that follows
    /// the workspace once it holds it: a frame is carried only after the write is kept, so a
    /// write the store or the workspace refuses leaves nothing of it on the wire, under the
    /// numbers its store's next draft takes again.
    #[cfg(any(feature = "apps", feature = "agents"))]
    async fn keep_resource_write(
        &self,
        hosted: &mut HostedWorkspace,
        device: &super::MemberDevice,
        app: &str,
        (writes, whole): (&[tilo_resource_store::Written], bool),
        messages: &[neighbour_wire::NeighbourMsg],
        compact: bool,
        notice: bool,
    ) -> Result<(), Unkept> {
        if let Some(neighbour_wire::NeighbourMsg::AppDocument { envelope, .. }) = messages.first() {
            hosted.ensure_surface(&self.inner.host.surfaces, app, envelope.surface.as_ref());
        }
        if whole {
            let checked = self
                .store_of(&mut *hosted)
                .check_batch(writes, device.device());
            if let Err(refusal) = checked {
                // The record's own history is not one the store takes: no later write of it
                // passes, so this device's folder answers its change at once. The batch may
                // carry a record's placement and its content alike: the content names it.
                #[cfg(feature = "files")]
                if matches!(refusal, tilo_resource_store::Refusal::Underived(_)) {
                    self.note_refused_writes(
                        &hosted.workspace_id().to_string(),
                        writes,
                        &refused_words(&refusal),
                    );
                }
                return Err(refused_words(&refusal).into());
            }
        }
        self.take_resource_write(
            hosted,
            device,
            app,
            (writes, whole),
            messages,
            compact,
            notice,
        )
        .await?;
        if hosted.unkept {
            hosted.keep_followed()?;
        }
        // Kept by the store and the workspace's copy, the write goes out: what a device is
        // served is never a write its own store refused.
        self.inner
            .records
            .carry_all(hosted.workspace_id(), device.device(), messages)
            .map_err(Unkept::Refused)
    }

    /// [`Self::keep_resource_write`] up to carrying `messages`, which the caller does once the
    /// store keeps them, with `writes` checked against the store before, and up to writing the
    /// workspace's copy through to its file, which the caller does once for the action.
    async fn take_resource_write(
        &self,
        hosted: &mut HostedWorkspace,
        device: &super::MemberDevice,
        app: &str,
        (writes, whole): (&[tilo_resource_store::Written], bool),
        messages: &[neighbour_wire::NeighbourMsg],
        compact: bool,
        notice: bool,
    ) -> Result<(), Unkept> {
        let author = device.device();
        let document = &writes
            .first()
            .ok_or("a resource write writes no change")?
            .doc;
        let count = messages.len();
        for (index, message) in messages.iter().enumerate() {
            // The store takes the change with its last segment.
            let last = index.saturating_add(1) == count;
            let neighbour_wire::NeighbourMsg::AppDocument {
                envelope, readers, ..
            } = message
            else {
                return Err("a resource write must name its document".into());
            };
            // A write kept whole in one frame is taken as it was drafted: the frame was sealed
            // from these very changes, and opening it again here would decrypt and parse what
            // this device holds in hand. One of segments, or one part of an action whose other
            // parts are still to come, is taken as any holder takes it.
            let taken = if whole && count == 1 {
                let _taking = tracing::trace_span!("records.take").entered();
                hosted.take_drafted(author, (app, document), envelope, writes)?
            } else {
                hosted
                    .take_resources(
                        author,
                        (app, document),
                        envelope,
                        readers.as_deref(),
                        whole,
                        &mut Vec::new(),
                    )
                    .await?
            };
            match taken {
                // Held, its part is taken with the action's last.
                Taken::Kept | Taken::Held => {}
                Taken::Refused(Some(refusal)) => {
                    // The store refused the record's own history: no later write of it passes
                    // until it is written again, so this device's folder is told at once.
                    #[cfg(feature = "files")]
                    if matches!(refusal, tilo_resource_store::Refusal::Underived(_)) {
                        self.note_refused_writes(
                            &hosted.workspace_id().to_string(),
                            writes,
                            &refused_words(&refusal),
                        );
                    }
                    return Err(refused_words(&refusal).into());
                }
                Taken::Refused(None) => {
                    return Err(crate::i18n::message(
                        None,
                        REFUSED_UNPLACED,
                        &tilo_history::FluentArgs::new(),
                    )
                    .into());
                }
                // Another segment of the change is still on its way: the last one completes it.
                Taken::Partial if !last => {}
                Taken::Partial => {
                    return Err("the retained resource change did not reach the store".into());
                }
                // The keys that open it are not here yet: waited for with the workspace let go,
                // and the whole write taken again then ([`super::wanted_keys::write_with_keys`]).
                Taken::Keys(wanted) => return Err(Unkept::Keys(wanted)),
                // The keys are here and the service was in a pass: waited out, and the write made
                // again under the same keys.
                Taken::Busy(wanted) => return Err(Unkept::Busy(wanted)),
                Taken::Lost => {
                    return Err(
                        "the resource change is sealed under keys another genesis replaced".into(),
                    );
                }
            }
            self.follow_apps(hosted);
            if hosted.member.is_some() {
                self.follow_member_document(hosted, author, message);
                self.forward_member_document(hosted.workspace_id(), message.clone());
            } else {
                let mut staged = Vec::new();
                self.follow_write(
                    hosted,
                    author,
                    message.clone(),
                    (app.to_owned(), document.clone()),
                    (compact && last, notice, false),
                    &mut staged,
                )
                .await;
                self.inner.records.finish(staged).map_err(Unkept::Refused)?;
            }
        }
        if notice && hosted.member.is_some() {
            self.wrote(hosted.workspace(), app, document);
        }
        Ok(())
    }

    /// Answer a read of `workspace`'s store, `command`, as `context`'s reader reads it: what an
    /// app's window, or the agent engine, reads of the store it writes in.
    #[cfg(feature = "apps")]
    async fn read_store(
        &self,
        context: &tilo_broker_core::services::ResourceRequestContext,
        workspace: &str,
        command: &collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        let reader = person_reading(context.reader());
        self.resource_read_for(
            workspace,
            &reader,
            self.device_reader(context.reader()),
            command,
        )
        .await
    }

    /// Answer an app's read `command` from the workspace `workspace` holds, with only what
    /// `reader` may read: the store a [`super::readings::Reading`] keeps is read without the
    /// workspace's lock, a command at a time, so a read never waits for a write that waits on
    /// the key service or a link, nor for the index of the record to be brought up to date.
    ///
    /// A member copy still catching up with the device serving the workspace holds only part of
    /// what the workspace does, so a resource it reads as none may be one on its way: that answer
    /// waits until the copy caught up ([`Self::member_caught_up`]) and is read again then, unless
    /// the copy caught up once before and has no link up now ([`Self::waited_to_catch_up`]). An app
    /// that took the early none for the workspace's answer would make a record the workspace
    /// holds already (a root a person's other device made), a second first change of it that
    /// every change written on the first then waits behind. Every other answer is given now.
    ///
    /// # Errors
    /// The workspace is not held here, or the store cannot read it.
    pub(crate) async fn resource_read(
        &self,
        workspace: &str,
        reader: &str,
        command: &collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        self.resource_read_for(workspace, reader, DeviceReader::default(), command)
            .await
    }

    /// The same read, with the caller's device known on a certified route. Keep the
    /// decision across a retry while the local copy catches up.
    async fn resource_read_for(
        &self,
        workspace: &str,
        reader: &str,
        device: DeviceReader,
        command: &collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        let mut answer = self
            .resource_read_now(workspace, reader, device, command)
            .await?;
        if !says_none(&answer) {
            return Ok(answer);
        }
        if self.waited_to_catch_up(workspace).await {
            answer = self
                .resource_read_now(workspace, reader, device, command)
                .await?;
        }
        Ok(self.on_its_way(workspace, command, answer).await)
    }

    /// `answer`, a read of `workspace` that says none, or [`Reply::Pending`] where the record
    /// `command` asks for has a change held here waiting for what it builds on: the record is the
    /// workspace's already and lands here once that arrives, which moves the reader to ask again.
    /// None would have the reader make it a second time, a second first change of it.
    ///
    /// [`Reply::Pending`]: collab_types::store::wire::Reply::Pending
    async fn on_its_way(
        &self,
        workspace: &str,
        command: &collab_types::store::wire::Command,
        answer: collab_types::store::wire::Reply,
    ) -> collab_types::store::wire::Reply {
        let collab_types::store::wire::Command::Get { kind, id } = command else {
            return answer;
        };
        if !says_none(&answer) {
            return answer;
        }
        let Ok(state) = self.workspace(workspace).await else {
            return answer;
        };
        let hosted = state.lock().await;
        let named = format!("/{kind}/{id}~0");
        if hosted
            .peer()
            .holds_waiting_where(|record| record.ends_with(&named))
        {
            collab_types::store::wire::Reply::Pending
        } else {
            answer
        }
    }

    /// Wait until `workspace`'s member copy took in what the device serving it told it by the
    /// time of the read ([`Self::took_in_what_was_told`]): whether it waited. A copy that never
    /// caught up (one just joined) waits for its link first, as joining needs the device serving
    /// it anyway. A copy that caught up once ([`Self::caught_up_once`]) and has no link up to that
    /// device (a phone on a plane) answers from what it holds at once, and a link that ends while
    /// it waits ends the wait as well. Writes told after the read never make it wait longer.
    async fn waited_to_catch_up(&self, workspace: &str) -> bool {
        let Some(workspace) = collab_types::WorkspaceId::parse(workspace) else {
            return false;
        };
        let Ok(mut up) = self.member_up(workspace) else {
            return false;
        };
        let mut waited = false;
        loop {
            let down = !*up.borrow_and_update();
            if down && (self.caught_up_once(workspace) || up.wait_for(|up| *up).await.is_err()) {
                return waited;
            }
            waited = true;
            if self.took_in_what_was_told(workspace).await || *up.borrow() {
                return true;
            }
        }
    }

    /// [`Self::resource_read`]'s answer from what the copy holds now.
    async fn resource_read_now(
        &self,
        workspace: &str,
        reader: &str,
        device: DeviceReader,
        command: &collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        // Who is in the workspace is its governance's to say, never a record an app keeps
        // beside it: its names, roles, join times and pictures are read here, where the
        // workspace's profiles and its record of its agents are.
        if is_workspace_members_read(command) {
            return Ok(collab_types::store::wire::Reply::Content(Some(
                serde_json::json!({ "people": self.members(workspace).await? }),
            )));
        }
        // A workspace whose reading is not kept here reads as it opens: it waits for the
        // workspace's lock once.
        let reading = match self.inner.readings.held(workspace) {
            Some(reading) => reading,
            None => self
                .reading_of(workspace)
                .await
                .ok_or_else(|| "this device does not have that workspace".to_owned())?,
        };
        // What the store's index holds is read off the copy its last write published, here;
        // anything else takes the store's lock, on the reads threads.
        let may_read = may_read_in(&reading, reader, device);
        if let Some(answer) =
            tilo_resource_store::wire::read_index(&reading.store.index(), command, &may_read)
        {
            return Ok(answer);
        }
        let command = command.clone();
        self.read_held_store(&reading.store, move |store| {
            read_held(store, &may_read, &command)
        })
        .await
    }

    /// Whether the members resource names this exact actor as a current member.
    /// A workspace can still hold an agent record after its admission ended.
    pub async fn lists_member(
        &self,
        workspace: &str,
        reader: &collab_types::MemberId,
        actor: &collab_types::MemberId,
    ) -> bool {
        self.members(workspace).await.is_ok_and(|rows| {
            rows.iter()
                .filter_map(|row| collab_types::Member::from_members_row(row, reader))
                .any(|member| !member.removed && &member.id == actor)
        })
    }

    /// Who is in `workspace` now, one row each, as its members' resource lists them
    /// ([`workspace_members`]): what reading the resource answers, and what reading or changing
    /// who is in it through its governance answers.
    ///
    /// # Errors
    /// The workspace is not held here, or its governance does not read.
    pub(super) async fn members(&self, workspace: &str) -> Result<Vec<serde_json::Value>, String> {
        let reading = self
            .reading_of(workspace)
            .await
            .ok_or_else(|| "this device does not have that workspace".to_owned())?;
        // The workspace's agents are read under the store's lock ([`Self::read_held_store`]).
        let agents = {
            let workspace = workspace.to_owned();
            self.read_held_store(&reading.store, move |store| agents_in(store, &workspace))
                .await
        };
        let peer = reading.replica.read(tilo_peer_state::StatePeer::clone);
        workspace_members(
            self,
            workspace,
            &peer,
            &agents,
            &reading.invitations.now().owner_invitations,
        )
    }

    /// Answer `command`, a read of `workspace`'s record as `reader` reads it, from the store the
    /// workspace is read through, without its lock: `None` when this server does not know what it
    /// is read through yet, and the read waits for the workspace once
    /// ([`Self::resource_read`]). A record's reads answer here: no reactor, and no thread of its
    /// own.
    #[cfg(any(feature = "apps", feature = "agents"))]
    pub(crate) fn read_record_now(
        &self,
        workspace: &str,
        reader: &str,
        command: &collab_types::store::wire::Command,
    ) -> Option<Result<collab_types::store::wire::Reply, String>> {
        if is_workspace_members_read(command) {
            // Read from the governance and the profiles, which a held reading alone does not
            // answer: [`Self::resource_read`] does.
            return None;
        }
        self.inner
            .readings
            .held(workspace)
            .map(|reading| read_from(&reading, reader, command))
    }

    /// Answer an app's read `command`, sent on the route `context` names, from the copy of the
    /// store's index its last write published, at once and without any lock: `None` for a command
    /// that reads anything else, or a workspace whose reading is not kept here yet, which
    /// [`Self::resource_command`] answers.
    #[cfg(feature = "apps")]
    pub fn read_index_now(
        &self,
        context: &tilo_broker_core::services::ResourceRequestContext,
        command: &collab_types::store::wire::Command,
    ) -> Option<Result<collab_types::store::wire::Reply, String>> {
        use collab_types::store::wire::Command;
        if !matches!(
            command,
            Command::Get { .. }
                | Command::Query(_)
                | Command::Fields { .. }
                | Command::Count { .. }
                | Command::Values { .. }
                | Command::Positions { .. }
                | Command::PageAt { .. }
        ) {
            return None;
        }
        let reading = self.inner.readings.held(context.workspace_id())?;
        let reader = person_reading(context.reader());
        let may_read = may_read_in(&reading, &reader, self.device_reader(context.reader()));
        tilo_resource_store::wire::read_index(&reading.store.index(), command, &may_read).map(Ok)
    }

    /// An action can write a resource its app imports. Its notice names the
    /// acting app, but each imported type has its own search publisher. A
    /// content document names one kind. A shared row document can also have
    /// lost its last row of a kind, so include every declared import there.
    #[must_use]
    pub fn search_imports(&self, app: &str, document: &str) -> std::collections::BTreeSet<String> {
        if !collab_types::is_store_document(document) {
            return std::collections::BTreeSet::new();
        }
        let surfaces = &self.inner.host.surfaces;
        let content = collab_types::store_content_resource(document);
        surfaces
            .reads_of(app)
            .into_iter()
            .filter(|kind| content.is_none_or(|(name, _)| name == kind))
            .filter_map(|kind| {
                let (owner, _) = kind.strip_prefix("tl.")?.rsplit_once('.')?;
                (owner != app && surfaces.kinds_of(owner).contains(&kind)).then(|| owner.to_owned())
            })
            .collect()
    }

    /// The document that owns an app resource's search entries. A content document
    /// holds the text, but only the row document enumerates the resource. Resolve
    /// its current placement without reading text or changing who can read it.
    /// Return no slot for excluded content. Non-content and system documents
    /// already name the slot their own reader understands.
    ///
    /// # Errors
    /// The workspace did not publish a reading for this copy.
    pub fn search_content_owner(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> Result<Option<String>, String> {
        let Some((kind, id)) = tilo_resource_store::content_resource(record) else {
            return Ok(Some(record.to_owned()));
        };
        if super::system_records::of(app, kind).is_some() {
            return Ok(Some(record.to_owned()));
        }
        let owned = match kind.strip_prefix("tl.") {
            Some(qualified) => qualified
                .rsplit_once('.')
                .is_some_and(|(owner, _)| owner == app),
            None => self
                .inner
                .host
                .surfaces
                .kinds_of(app)
                .iter()
                .any(|k| k == kind),
        };
        if !owned {
            return Ok(None);
        }
        let reading = crate::device_documents::on_its_own(self.reading_now(workspace))
            .map_err(|why| why.to_string())?;
        let index = reading.store.index();
        let Some(held) = index.readable_get(kind, id, &|readers| {
            DeviceReader::default().permits(readers)
        }) else {
            return Ok(None);
        };
        let readers = index
            .readers(&held.doc)
            .ok_or_else(|| format!("the readers of {kind} are unavailable"))?;
        Ok(
            (tilo_resource_store::content_id(readers, kind, id) == record)
                .then(|| held.doc.clone()),
        )
    }

    /// The resources the store document `document` of `workspace` holds now, by kind and id:
    /// what search reads of one document at a time, from the store the workspace is read
    /// through, without its lock. `None` when this server does not know what the workspace is
    /// read through yet.
    #[cfg(any(feature = "apps", feature = "agents"))]
    pub(crate) fn held_resources(
        &self,
        workspace: &str,
        document: &str,
    ) -> Option<Vec<(String, String)>> {
        let reading = self.inner.readings.held(workspace)?;
        let index = reading.store.index();
        Some(
            index
                .held(document)
                .map(|(kind, id)| (kind.to_owned(), id.to_owned()))
                .collect(),
        )
    }
    /// What `record` of `app` in `workspace` publishes to search, where the system is the one
    /// that keeps its kind: each row of the records it names, read from the store as every
    /// record of the workspace is, with no window open. `None` for a record of a kind that is
    /// no system record's.
    ///
    /// A write names the store document it landed in, which holds the app's records; a write of
    /// one record names the record; an edit names the content document of one. Every one of them
    /// is read as the records it names, so no name a change lands in is a read that fails.
    ///
    /// # Errors
    /// The workspace is not held here, or a type does not read its record.
    pub(crate) fn system_record_entries(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> Result<Option<Vec<tilo_resource::search_index::IndexEntry>>, String> {
        if !super::system_records::keeps(app) {
            return Ok(None);
        }
        let reading = self
            .inner
            .readings
            .held(workspace)
            .ok_or_else(|| "this device does not have that workspace".to_owned())?;
        let named = {
            let store = reading.store();
            let named: Vec<(String, String)> = if let Some((kind, id)) =
                tilo_resource_store::content_resource(record)
            {
                // An edit of a resource's text names the document the text is kept in.
                vec![(kind.to_owned(), id.to_owned())]
            } else if collab_types::is_store_document(record) {
                // A document of the store holds the resources its writes placed there.
                store
                    .index()
                    .held(record)
                    .map(|(kind, id)| (kind.to_owned(), id.to_owned()))
                    .collect()
            } else {
                // A record's own name: the one resource it is. An app that keeps a system record
                // keeps its own documents beside it (Contacts' people beside the workspace's
                // directory): a name the store holds no system kind of is the app's, read through the
                // app as every app's document is.
                let Some(kind) =
                    record_changes::kind_of(&self.inner.host.surfaces, &store, app, None, record)
                else {
                    return Ok(None);
                };
                vec![(kind, record.to_owned())]
            };
            drop(store);
            named
                .into_iter()
                .filter(|(kind, _)| super::system_records::of(app, kind).is_some())
                .collect::<Vec<_>>()
        };
        // A store places each kind in its own documents: one that holds no system kind holds
        // the app's own (Contacts' people beside the workspace's directory), read through the
        // app as every app's document is.
        if named.is_empty() {
            return Ok(None);
        }
        // Each document is copied out with the store held for that copy alone: a whole files
        // tree read with it held kept every write to the workspace waiting for most of a minute.
        let mut entries = Vec::new();
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        let mut read_tree = false;
        for (kind, id) in named {
            #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
            if super::system_records::of(app, &kind).is_some_and(|declared| declared.tree) {
                if read_tree {
                    continue;
                }
                read_tree = true;
            }
            entries.extend(
                super::system_records::entries(&|| reading.store(), app, &kind, &id)?
                    .unwrap_or_default(),
            );
        }
        drop(reading);
        Ok(Some(entries))
    }
}

/// Answer a read `command` of an app's record from `reading`'s store, with only what `reader`
/// may read: the one store the workspace holds, without the workspace's lock.
#[cfg(any(feature = "apps", feature = "agents"))]
fn read_from(
    reading: &super::readings::Reading,
    reader: &str,
    command: &collab_types::store::wire::Command,
) -> Result<collab_types::store::wire::Reply, String> {
    let may_read = may_read_in(reading, reader, DeviceReader::default());
    // What the index holds is read off the copy the last write published, without the store's
    // lock: a resource, a page or a count never waits for a write.
    if let Some(answer) =
        tilo_resource_store::wire::read_index(&reading.store.index(), command, &may_read)
    {
        return Ok(answer);
    }
    read_held(&mut reading.store.lock(), &may_read, command)
}

/// [`read_from`] of what the index does not answer, from the store `store` holds.
fn read_held(
    store: &mut super::shared_store::StoreGuard<'_>,
    may_read: &dyn Fn(&str) -> bool,
    command: &collab_types::store::wire::Command,
) -> Result<collab_types::store::wire::Reply, String> {
    use collab_types::store::wire::{Command, Reply};
    let answer = match command {
        Command::Versions { kind, id } if store.get(kind, id, &may_read).is_some() => {
            Reply::Versions(
                store
                    .read_versions(kind, id, None, &may_read)
                    .map_err(|error| error.to_string())?,
            )
        }
        Command::VersionEnd { kind, id, last } if store.get(kind, id, &may_read).is_some() => {
            Reply::Versions(
                store
                    .read_versions(kind, id, Some(*last), &may_read)
                    .map_err(|error| error.to_string())?,
            )
        }
        // A record the caller may not read has no versions for them.
        Command::Versions { .. } | Command::VersionEnd { .. } => Reply::Versions(Vec::new()),
        // The caller's last steps still in effect, read from the documents' change graph.
        Command::Steps {
            steps,
            invoker,
            kinds,
        } => tilo_resource_store::wire::steps(store, *steps, invoker, kinds),
        Command::ChildrenAt {
            parent,
            change,
            from,
        } => Reply::ChildrenAt(
            store
                .read_children_at(parent, change, &may_read)
                .map_err(|error| error.to_string())?
                .map(|children| collab_types::store::wire::PastChildren::page(children, *from)),
        ),
        // A review reads the documents of what it restores, wherever they are kept.
        Command::ReviewRestore { resources, change } => {
            let readable = tilo_resource_store::wire::readable(store, resources, &may_read);
            Reply::Review(
                store
                    .review_restore(&readable, change, &may_read)
                    .map_err(|error| error.to_string()),
            )
        }
        _ => store
            .read_sourced(command, may_read)?
            .unwrap_or(Reply::Written),
    };
    Ok(answer)
}

/// The device's one store, as a host's broker answers the channels of the apps it serves: the
/// same command an app process sends over its own connection, answered by the store that decides
/// it, so no transport keeps a store of its own.
#[cfg(feature = "apps")]
impl tilo_broker_core::services::ResourceServices for Workspaces {
    fn command(
        &self,
        decided: tilo_broker_core::services::Decided,
    ) -> tilo_broker_core::services::ResourceAnswer {
        let workspaces = self.clone();
        let writes = decided.command().writes();
        // A write holds the workspace's lock while it waits, so it runs on the service's own
        // writes thread; a read that takes the store's lock waits on its reads threads, never on
        // the broker's, which answers every app's commands.
        let runtime = if writes {
            self.record_writes_runtime()
        } else {
            self.reads_runtime()
        };
        Box::pin(async move {
            let (context, command) = (decided.context(), decided.command());
            // A read of what the store's index holds is answered here, where the app asked: it
            // takes no lock, and needs no turn on a runtime to wait for one.
            if !writes && let Some(answer) = workspaces.read_index_now(context, command) {
                return answer;
            }
            // A drop of retired fields that must wait is answered here, where the app asks, and
            // not behind the writes it would otherwise queue for.
            if writes && workspaces.retire_waits(context, command) {
                return Ok(collab_types::store::wire::Reply::Retire {
                    dropped: 0,
                    waiting: true,
                });
            }
            // A read runs where the service's reads end with it: counted, and cancelled as it
            // stops, so it is answered rather than dropped with their runtime.
            let reads = if writes {
                None
            } else {
                workspaces.reads_threads()
            };
            let work = async move { Box::pin(workspaces.resource_command(decided)).await };
            match reads {
                Some(reads) => match reads.spawn_read(work) {
                    Ok(spawned) => spawned.await.map_err(|_| {
                        "the workspace service stopped before it answered".to_owned()
                    })?,
                    Err(work) => work.await,
                },
                None => match runtime {
                    Some(runtime) => runtime.spawn(work).await.map_err(|_| {
                        "the workspace service stopped before it answered".to_owned()
                    })?,
                    None => work.await,
                },
            }
        })
    }
}

/// The one place a person holds in the workspace, an owner over an administrator and a role it
/// gives beneath them.
pub(super) fn place(owner: bool, administrator: bool, role: Option<&str>) -> Option<&str> {
    if owner {
        Some("owner")
    } else if administrator {
        Some("administrator")
    } else {
        role
    }
}

/// The agents that work in `workspace`, as its record of its agents names them, for the members'
/// resource: read from the store `store` holds, never through the workspace's lock. An app
/// reads the members' resource while it answers a call, and whatever waits on that call may have
/// the workspace locked: a read that took the lock would wait for itself.
fn agents_in(store: &mut super::shared_store::StoreGuard<'_>, workspace: &str) -> Vec<AgentRow> {
    let list = collab_types::workspace_document_id(tilo_workspace_agent::KIND);
    let bytes = store
        .content_document(tilo_workspace_agent::KIND, &list)
        .ok()
        .flatten()
        .map(automerge::Automerge::save);
    let Some(bytes) = bytes else {
        return Vec::new();
    };
    let Ok(agents) = super::actions::agents::read_resource_bytes::<
        tilo_workspace_agent::WorkspaceAgents,
    >((workspace, &list), &bytes) else {
        return Vec::new();
    };
    agents
        .active()
        .map(|agent| AgentRow {
            id: agent.id.0.as_str().to_owned(),
            name: agent.name.clone(),
            avatar: agent.avatar.clone(),
            acts_for: agent.acts_for.clone(),
        })
        .collect()
}

/// The kind of the resource `id` when the workspace builds it from the members and roles it keeps
/// rather than keeping it as a record: its members' resource. Read through the store's content
/// command, here and over a device's link alike ([`super::record_reads`]).
pub(crate) fn built_kind(id: &str) -> Option<&'static str> {
    (id == tilo_resource_store::WORKSPACE_MEMBERS_ID)
        .then_some(tilo_resource_store::WORKSPACE_MEMBERS_KIND)
}

/// Whether `command` reads the workspace's members' resource, which its governance answers.
fn is_workspace_members_read(command: &collab_types::store::wire::Command) -> bool {
    matches!(
        command,
        collab_types::store::wire::Command::Content { kind, id }
            if built_kind(id) == Some(kind.as_str())
    )
}

/// Where the workspace's host serves the picture `photo` of the person `root` to anyone, when it
/// serves a site: what a place outside the workspace (a Discord webhook's avatar) shows them by.
fn public_photo(workspaces: &Workspaces, root: &[u8; 32], photo: Option<&[u8]>) -> Option<String> {
    workspaces
        .public_origin()
        .zip(photo)
        .map(|(origin, photo)| tilo_server_protocol::public_avatars::url(&origin, root, photo))
}

/// The workspace's members' resource as its governance has them: its owner and its members,
/// none who are blocked (they hold nothing), then the agents its grants admit and the bots they
/// installed. Each row carries what a view shows of them — the name the workspace keeps, their
/// role, whether they own or administer it, when they joined and the picture they set — so every
/// surface that shows people reads them here, through the store. `workspace` is the one whose people it lists: this host's own
/// person is left out where it serves the workspace without being one of its people
/// ([`Workspaces::member_list_without`]). `owners_to_be` names the people owner invitations give
/// the owner's place as they join, by the name each gives them.
fn workspace_members(
    workspaces: &Workspaces,
    workspace: &str,
    peer: &tilo_peer_state::StatePeer,
    agents: &[AgentRow],
    owners_to_be: &std::collections::BTreeMap<[u8; 32], Option<String>>,
) -> Result<Vec<serde_json::Value>, String> {
    let now = tilo_clock::unix_now_ns() / 1_000_000_000;
    let policy = peer.governance().member_policy()?;
    let listed = peer.governance().member_list(tilo_clock::wall())?;
    let without = workspaces.member_list_without(workspace);
    let owner = peer.owner();
    let mut rows: Vec<serde_json::Value> = Vec::new();
    for member in &listed.members {
        let Some(root) = member.root() else {
            continue;
        };
        let person = hex::encode(root);
        if without.as_deref() == Some(person.as_str()) {
            continue;
        }
        if !member.removed && policy.is_blocked(&person) {
            continue;
        }
        let mut row = member.clone().joined_at(policy.joined_at(&person));
        let photo = workspaces.person_profile_photo(&root);
        let public_photo = public_photo(workspaces, &root, photo.as_deref());
        row.avatar = photo.map(collab_types::AvatarBytes);
        let mut row = row.members_row(root == owner);
        if let Some(public_photo) = public_photo
            && let Some(fields) = row.as_object_mut()
        {
            fields.insert("public_photo".into(), serde_json::json!(public_photo));
        }
        // The parts of the workspace someone holds a role over, when it is not all of it.
        if let Some(scope) = policy.member_scope(&person).filter(|_| !member.removed)
            && let Some(fields) = row.as_object_mut()
        {
            let scope: Vec<String> = scope.iter().map(ToString::to_string).collect();
            fields.insert("scope".into(), serde_json::json!(scope));
        }
        if owners_to_be.contains_key(&root)
            && let Some(fields) = row.as_object_mut()
        {
            fields.insert("owner_when_joined".into(), serde_json::json!(true));
        }
        rows.push(row);
    }
    // A person an owner invitation names is listed by the place they take as they join.
    for (root, name) in owners_to_be {
        let person = hex::encode(root);
        if without.as_deref() == Some(person.as_str())
            || listed
                .members
                .iter()
                .any(|member| member.root() == Some(*root))
        {
            continue;
        }
        let mut pending = collab_types::member::Member::of_person(
            &tilo_workspace_join::Person::new(person, name.clone().unwrap_or_default()),
            Some(tilo_workspace_join::Role::Editor),
        );
        pending.administrator = true;
        let mut row = pending.members_row(false);
        if let Some(fields) = row.as_object_mut() {
            fields.insert("owner_when_joined".into(), serde_json::json!(true));
        }
        rows.push(row);
    }
    for (agent, _) in policy.agent_members_at(now) {
        let id = agent.id().to_owned();
        let acts_for = agent
            .as_agent()
            .map_or_else(String::new, |(_, person)| person.as_str().to_owned());
        let named = agents
            .iter()
            .find(|named| named.id == id && named.acts_for == acts_for);
        let mut row = collab_types::member::Member::named(
            agent.clone(),
            named.map_or_else(|| id.clone(), |named| named.name.clone()),
        );
        row.avatar = named
            .and_then(|named| named.avatar.as_deref())
            .and_then(collab_types::avatar_of);
        rows.push(row.members_row(false));
    }
    // The workspace's installed bots: the grants it made them name them, and a bot reads what
    // they allow it through the host that runs it.
    let mut bots: Vec<String> = policy
        .grants
        .iter()
        .filter_map(|grant| match &grant.grantee {
            tilo_action_policy::Grantee::Member(tilo_member_types::MemberId::Bot(bot)) => {
                Some(bot.clone())
            }
            _ => None,
        })
        .collect();
    bots.sort_unstable();
    bots.dedup();
    for bot in bots {
        let row =
            collab_types::member::Member::named(tilo_member_types::MemberId::Bot(bot.clone()), bot);
        rows.push(row.members_row(false));
    }
    Ok(rows)
}

/// An agent as the workspace's record of its agents names it, for the members' resource.
pub(crate) struct AgentRow {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) avatar: Option<String>,
    pub(crate) acts_for: String,
}

impl Workspaces {
    /// Commit `command` as an update of the fields of a resource every member reads that stays
    /// where it is, when it is one: `false` for any other command, which is drafted whole.
    #[cfg(any(feature = "apps", feature = "agents"))]
    async fn put_in_place(
        &self,
        hosted: &mut HostedWorkspace,
        device: &super::MemberDevice,
        app: &str,
        command: &collab_types::store::wire::Command,
    ) -> Result<bool, Unkept> {
        let collab_types::store::wire::Command::Put {
            kind,
            id,
            resource,
            stamp,
        } = command
        else {
            return Ok(false);
        };
        let in_place = hosted.member.is_none()
            && resource.readers == collab_types::EVERY_MEMBER
            && hosted
                .resources
                .store_mut()
                .index()
                .get(kind, id)
                .is_some_and(|held| {
                    held.parent == resource.parent
                        && held.order == resource.order
                        && collab_types::store_document_readers(&held.doc)
                            == Some(collab_types::EVERY_MEMBER)
                });
        if !in_place {
            return Ok(false);
        }
        let leave = if stamp.verb == collab_types::Stamp::ORIGIN_VERB {
            // The record stands where the store holds it: its place, and each record above it,
            // are what the origin's write is held to.
            let store = hosted.resources.store.lock();
            let mut places = std::collections::HashMap::new();
            chain_places(&store, &mut places, kind, id);
            let origins = declared_origins(&store);
            let ground = OriginGround {
                places: std::sync::Arc::new(places),
                accounts: std::sync::Arc::new(account_services(&origins)),
                origins: std::sync::Arc::new(origins),
            };
            drop(store);
            hosted.origin_leave(device.device(), std::slice::from_ref(stamp), true, &ground)
        } else {
            None
        };
        let admit = |proposal: &tilo_resource_store::Proposal<'_>| {
            proposal
                .stamp
                .is_none_or(|stamp| stamp.verb != collab_types::Stamp::ORIGIN_VERB)
                || leave
                    .as_ref()
                    .is_some_and(|leave| leave.admits(proposal).is_ok())
        };
        let write = self
            .store_of(&mut *hosted)
            .draft_field_update((kind, id), resource, stamp, device.device(), None, &admit)
            .map_err(|error| match error {
                tilo_resource_store::StoreError::Refused(refusal) => refused_words(&refusal),
                other => other.to_string(),
            })?;
        if let Some(write) = write {
            self.commit_resource_update(hosted, device, app, &write, |_| true)
                .await?;
        }
        Ok(true)
    }

    /// Carries out an app's command on its certified route, once it was decided
    /// ([`tilo_broker_core::services::Decided`]). A write requires the caller's matching local
    /// signer, and a read returns only what this device's person may read. A batch the store
    /// refuses a step of writes nothing.
    ///
    /// # Errors
    /// The workspace is not held here, the store refused the write, or the workspace refused a
    /// document's write.
    #[cfg(feature = "apps")]
    pub async fn resource_command(
        &self,
        decided: tilo_broker_core::services::Decided,
    ) -> Result<collab_types::store::wire::Reply, String> {
        let (context, command) = decided.into_parts();
        let context = &context;
        // Any other read of what the store's index holds is answered from the copy its last write
        // published, at once and without the store's lock, whichever transport asked.
        // A joined copy still catching up answers a read of what it holds none of once it caught
        // up, as every read of the store does ([`Self::resource_read`]): the session's own store
        // reads here, and a root it was told is not there yet it makes a second time.
        if !command.writes()
            && let Some(answer) = self.read_index_now(context, &command)
        {
            let workspace = context.workspace_id();
            let answer = match answer {
                Ok(answer) if says_none(&answer) => answer,
                other => return other,
            };
            let answer = if self.waited_to_catch_up(workspace).await {
                match self.read_index_now(context, &command) {
                    Some(Ok(again)) => again,
                    Some(Err(error)) => return Err(error),
                    None => answer,
                }
            } else {
                answer
            };
            return Ok(self.on_its_way(workspace, &command, answer).await);
        }
        // What a write moves is told the app's windows as its records are noted, with the
        // connection it came on, which holds it already. A write that may move anything names
        // nothing, and its records move whole.
        if matches!(command, collab_types::store::wire::Command::RecordSealed) {
            return Ok(self.record_sealed(context.workspace_id()).await);
        }
        if self.retire_waits(context, &command) {
            return Ok(collab_types::store::wire::Reply::Retire {
                dropped: 0,
                waiting: true,
            });
        }
        if matches!(command, collab_types::store::wire::Command::Retire { .. }) {
            return self.carry_out_retire(context, command);
        }
        let items = command.moves().filter(|_| command.writes());
        // Boxed, so the scope adds nothing to the size of every caller's future.
        let answer = Box::pin(self.answer_resource_command(context, command));
        match items {
            Some(items) => {
                let app = context.app_id().to_owned();
                let by = context.connection();
                let writing = tilo_peer_state::reach::Writing { app, by, items };
                tilo_peer_state::reach::writing(writing, answer).await
            }
            None => answer.await,
        }
    }

    /// Whether `command` drops retired fields the workspace does not yet run the build that
    /// retired: such a drop waits, and the app asks again as it runs. That is read without the
    /// workspace's lock, so an ask that waits never queues behind a write for a lock it does not
    /// need, nor holds up the writes behind it.
    ///
    /// A workspace whose reading this device holds no copy of is not waited for: the ask is
    /// answered here either way. Waiting for the reading would leave the app's store command
    /// unanswered for as long as the reading is not kept, and every store command the app asks
    /// after it waits behind it. The store answers the same question itself, off its own
    /// running surface, when the ask does go through.
    #[cfg(feature = "apps")]
    #[must_use]
    pub fn retire_waits(
        &self,
        context: &tilo_broker_core::services::ResourceRequestContext,
        command: &collab_types::store::wire::Command,
    ) -> bool {
        let collab_types::store::wire::Command::Retire { app, surface, .. } = command else {
            return false;
        };
        let Some(workspace) = collab_types::WorkspaceId::parse(context.workspace_id()) else {
            return false;
        };
        self.copy_now(workspace)
            .is_some_and(|copy| copy.peer.running_surface(app) != *surface)
    }

    /// Answer an app's retire at once, saying its retired fields are not dropped yet, and carry
    /// it out behind the answer: the app asks again as it runs ([`Self::retire_waits`]). A retire
    /// runs wherever the workspace's store is, and on a device that is not its workspace's host
    /// it writes documents sealed to groups whose keys it may have to wait for, over the link to
    /// the device serving the workspace: waited for under the app's command, that leaves the
    /// command unanswered for the app's whole patience, and every command after it fails at once.
    /// The work runs where a write runs, so such a wait holds up no app's store command.
    ///
    /// A retire that lands is answered done to the app's next ask, which does no work; one
    /// refused is answered to it with why.
    #[cfg(feature = "apps")]
    fn carry_out_retire(
        &self,
        context: &tilo_broker_core::services::ResourceRequestContext,
        command: collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        let collab_types::store::wire::Command::Retire { app, .. } = &command else {
            return Err("a retire answers a command that drops no field".into());
        };
        let line = (context.workspace_id().to_owned(), app.clone());
        let waiting = collab_types::store::wire::Reply::Retire {
            dropped: 0,
            waiting: true,
        };
        {
            let mut retiring = self.inner.retiring.lock_recover();
            match retiring.get(&line) {
                // Under way: the app asks again as it runs.
                Some(super::Retiring::Underway) => return Ok(waiting),
                // It landed since the app last asked: the fields are dropped, and nothing of
                // them is left here to do.
                Some(super::Retiring::Landed) => {
                    retiring.remove(&line);
                    return Ok(collab_types::store::wire::Reply::Retire {
                        dropped: 0,
                        waiting: false,
                    });
                }
                // Carried out and refused: the app hears why once.
                Some(super::Retiring::Refused(refusal)) => {
                    let refusal = refusal.clone();
                    retiring.remove(&line);
                    return Err(refusal);
                }
                None => {
                    retiring.insert(line.clone(), super::Retiring::Underway);
                }
            }
        }
        let workspaces = self.clone();
        let inner = std::sync::Arc::clone(&self.inner);
        let context = context.clone();
        let work = async move {
            let ended = match Box::pin(workspaces.answer_resource_command(&context, command)).await
            {
                Ok(collab_types::store::wire::Reply::Retire { waiting: false, .. }) => {
                    super::Retiring::Landed
                }
                // The workspace does not run the build that retired the fields yet: the ask
                // that comes after this one decides again, as it would have.
                Ok(_) => {
                    inner.retiring.lock_recover().remove(&line);
                    return;
                }
                Err(refusal) => super::Retiring::Refused(refusal),
            };
            inner.retiring.lock_recover().insert(line, ended);
        };
        match self.record_writes_runtime() {
            Some(runtime) => drop(runtime.spawn(work)),
            None => drop(tokio::spawn(work)),
        }
        Ok(waiting)
    }

    /// Whether the press `press` still makes what it covers its person's here: a press whose run
    /// ended makes nothing more theirs, however fresh its signature ([`super::press_runs`]).
    #[cfg(feature = "apps")]
    fn press_ran(&self, press: &tilo_actions::remote::SignedInvocation) -> bool {
        self.press_run(
            &press.statement().invocation,
            press.statement().issued_at_ns,
            tilo_clock::unix_now_ns(),
        )
        .covers()
    }

    #[cfg(feature = "apps")]
    async fn answer_resource_command(
        &self,
        context: &tilo_broker_core::services::ResourceRequestContext,
        mut command: collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        use collab_types::store::wire::{Command, Reply};

        let workspace = context.workspace_id();
        let app = context.app_id();
        if let Command::Turn {
            address,
            inputs,
            answer,
        } = command
        {
            return self
                .once_turn(workspace, app, address, inputs, answer)
                .await
                .map(Reply::Turn);
        }
        if let Command::Reach { record } = &command {
            return Ok(Reply::Reach(
                self.record_reach(workspace, app, record).await,
            ));
        }
        let opened = || {
            context
                .record()
                .ok_or("this route opened no record to change")
        };
        if let Command::RecordChanges { after, from, .. } = &command {
            return self
                .opened_record_changes(
                    workspace,
                    (app, context.kind(), opened()?),
                    self.device_reader(context.reader()),
                    after,
                    *from,
                )
                .await;
        }
        if matches!(command, Command::Records) {
            return self
                .app_records(workspace, app, self.device_reader(context.reader()))
                .await
                .map(Reply::Ids);
        }
        // The write is this device's, not a member copy a plain service does not keep: the
        // same device `record_command` signs as.
        let device = self.signing_device();
        let writing = command.writes();
        // Who is in the workspace changes through its governance's own member actions, which the
        // members' resource is read from: an app's write of it would be a second list.
        if writing && writes_kind(&command, tilo_resource_store::WORKSPACE_MEMBERS_KIND) {
            return Err("the workspace's members change through its member actions".into());
        }
        let press_ran = |press: &_| self.press_ran(press);
        let (acting, unserved) = stamp_resource_write(
            context,
            &self.inner.host.surfaces,
            workspace,
            &mut command,
            &device,
            (writing, &press_ran),
        )?;
        if let Command::RecordChange {
            changes,
            more,
            commit,
            ..
        } = &command
        {
            return self
                .record_change_command(
                    context,
                    workspace,
                    (app, context.kind(), opened()?),
                    (&changes.0, commit.as_ref()),
                    *more,
                    acting.as_ref(),
                )
                .await;
        }
        if !writing {
            return self.read_store(context, workspace, &command).await;
        }
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let by_app = app_records::written_by_app(&command, app);
        let (device, command, unserved) = (&device, &command, &unserved);
        // Boxed: a write holds much across its waits for keys, and every app's command awaits it.
        let written = Box::pin(write_with_keys(&state, move |hosted| {
            let (device, command) = (std::sync::Arc::clone(device), command.clone());
            async move {
                if let Some(viewer) = context.viewer() {
                    may_write_as_viewer(&hosted, viewer, app, unserved)?;
                }
                self.write_resources(hosted, device, app, command).await
            }
        }))
        .await;
        match written {
            Err(error) if by_app => Err(self.app_write_refused(workspace, app, error).await),
            written => written,
        }
    }

    /// Whether the workspace seals every record it keeps, as `Command::RecordSealed` is
    /// answered: a workspace this device is still opening answers once it is held, since a
    /// route asks this before it asks for its record's keys and the answer depends on the keys
    /// the workspace's device holds.
    #[cfg(feature = "apps")]
    async fn record_sealed(&self, workspace: &str) -> collab_types::store::wire::Reply {
        let sealed = self
            .reading_now(workspace)
            .await
            .is_ok_and(|reading| reading.device.is_some());
        collab_types::store::wire::Reply::Sealed { sealed }
    }

    /// Carry out the record change `command` names, saying a refusal of the app's own change as
    /// the app's.
    #[cfg(feature = "apps")]
    async fn record_change_command(
        &self,
        context: &tilo_broker_core::services::ResourceRequestContext,
        workspace: &str,
        (app, kind, record): (&str, Option<&str>, &str),
        (changes, commit): (&[u8], Option<&collab_types::WorkspaceCommit>),
        more: bool,
        acting: Option<&tilo_actions::Actor>,
    ) -> Result<collab_types::store::wire::Reply, String> {
        // The broker gathers a write's runs and hands the store the write whole.
        if more {
            return Err("the record's changes reach this device only as a whole write".into());
        }
        // Whether a change is the app's own, made with no person at it: a refusal of one is
        // said as the app's ([`Self::app_write_refused`]).
        let by_app = std::sync::atomic::AtomicBool::new(false);
        // The invocations the changes named, as their labels write them: once the write lands,
        // the route that served them answers for them no more.
        let invoked = std::sync::Mutex::new(Vec::new());
        // A change's label names whoever made it: the caller writing, or the invoker of an
        // invocation the app serves for them. One naming nobody is its signer's own.
        let names_caller = |stamp: &tilo_resource_store::Stamp| {
            use tilo_lock::MutexRecover as _;
            if !stamp.invocation.is_empty() {
                invoked.lock_recover().push(stamp.invocation.clone());
            }
            if app_records::by_app(stamp, app) {
                by_app.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            match stamp.invoked_by() {
                None => true,
                Some(named) => {
                    acting == Some(&named)
                        || context
                            .invoker_of(&stamp.invocation)
                            .is_some_and(|invoker| invoker.by == named)
                }
            }
        };
        let written = self
            .opened_record_change(
                workspace,
                (app, kind, record),
                (changes, commit),
                &names_caller,
                context.founding_refusal(),
            )
            .await;
        if let Err(error) = written {
            return Err(if by_app.load(std::sync::atomic::Ordering::Relaxed) {
                self.app_write_refused(workspace, app, error).await
            } else {
                error
            });
        }
        context.note_landed(
            &invoked
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        Ok(collab_types::store::wire::Reply::Written)
    }

    /// Carry out `command` on `app`'s record of `workspace` for this device's own roles (the agent
    /// engine writing a reply, a record served where no window of its app is open), as the
    /// device this service signs its own writes as: a read answers what `reader` may read, and each
    /// write is stamped with the invoker the command names before it reaches the
    /// workspace ([`crate::tl_records`]).
    ///
    /// # Errors
    /// [`RecordFailure::Refused`] when the store or the workspace refused a write, with why;
    /// [`RecordFailure::Failed`] when the workspace is not held here.
    #[cfg(any(feature = "apps", feature = "agents"))]
    pub async fn record_command(
        &self,
        workspace: &str,
        app: &str,
        reader: &str,
        command: collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, RecordFailure> {
        self.record_command_as(self.signing_device(), workspace, app, reader, command)
            .await
    }

    /// [`Self::record_command`], each write signed by `device`: this device's backup runner, a
    /// workspace service it certified. Before the write, the runner's row holds the certificate
    /// `device` has now, and this device lists it as its runner, so that every copy knows it
    /// ([`tilo_peer_state::PeerGovernance::lists_backup_runner`]).
    ///
    /// # Errors
    /// As [`Self::record_command`].
    #[cfg(any(feature = "apps", feature = "agents"))]
    pub async fn record_command_as(
        &self,
        device: std::sync::Arc<super::MemberDevice>,
        workspace: &str,
        app: &str,
        reader: &str,
        command: collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, RecordFailure> {
        if !command.writes() {
            return self
                .resource_read(workspace, reader, &command)
                .await
                .map_err(RecordFailure::Failed);
        }
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| RecordFailure::Failed(error.to_string()))?;
        let (runner, own) = (device.cert.device_public_key, self.signing_device());
        if device.cert.capabilities.workspace_service
            && device.cert.issuer.as_deref() == Some(&own.cert)
        {
            let mut hosted = state.lock().await;
            if !hosted.peer().governance().lists_device(&device.cert)
                || !hosted.peer().governance().lists_backup_runner(&runner)
            {
                let now = tilo_clock::wall();
                let refused = |why| {
                    let refusal = tilo_resource_store::Refusal::NotPermitted(why);
                    RecordFailure::Refused(refused_words(&refusal))
                };
                let mut candidate = hosted.peer().clone();
                candidate
                    .governance_mut()
                    .admit_member_device(&device.cert, device.signer.as_ref(), now)
                    .map_err(refused)?;
                candidate
                    .governance_mut()
                    .list_backup_runner(Some(runner), own.signer.as_ref(), now)
                    .map_err(refused)?;
                let collaboration = hosted.collaboration().clone();
                hosted
                    .keep(candidate, &self.inner.host.key, now, |_, _| {
                        Ok(collaboration)
                    })
                    .map_err(RecordFailure::Failed)?;
            }
        }
        let by_app = app_records::written_by_app(&command, app);
        let (device, command) = (&device, &command);
        let written = write_with_keys(&state, move |hosted| {
            self.write_resources(hosted, std::sync::Arc::clone(device), app, command.clone())
        })
        .await;
        match written {
            Ok(reply) => Ok(reply),
            Err(error) if by_app => Err(RecordFailure::Refused(
                self.app_write_refused(workspace, app, error).await,
            )),
            Err(error) => Err(RecordFailure::Refused(error)),
        }
    }

    /// This device's changes of `app`'s `record` in `workspace` that no other device keeping the
    /// workspace has taken in yet, and those the workspace refused, as this device's sync keeps
    /// them ([`tilo_peer_state::reach`]): what the app's views read as `reach(r)`. An app asks
    /// only of its own records.
    ///
    /// A device that keeps the workspace answers a write as soon as the workspace's rules take
    /// it, before its store judges each record the write changes; what the store refused of it
    /// that device files as its verdict on the write, for good. Those changes read as refused
    /// too, while the verdict stands.
    #[cfg(any(feature = "apps", feature = "agents"))]
    pub(crate) async fn record_reach(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> collab_types::store::wire::Reach {
        let Some(id) = tilo_server_protocol::WorkspaceId::parse(workspace) else {
            return collab_types::store::wire::Reach::default();
        };
        let reach = self.inner.store.record_reach(id, app, record);
        let changes = |writes: Vec<tilo_peer_state::reach::OwnWrite>| {
            writes
                .into_iter()
                .flat_map(|write| write.changes)
                .map(hex::encode)
                .collect::<Vec<_>>()
        };
        let own = self
            .member_device_key()
            .unwrap_or(self.inner.host.cert.device_public_key);
        let verdicts = match self.reading(id).await {
            Some(reading) => (reading.replica)
                .read(|peer| peer.workspace().write_refusals_of((app, record), own)),
            None => Vec::new(),
        };
        let mut refused = changes(reach.refused);
        for verdict in verdicts {
            if verdict.by != own && verdict.reason.permanent() {
                refused.extend(verdict.changes.iter().map(hex::encode));
            }
        }
        collab_types::store::wire::Reach {
            pending: changes(reach.pending),
            refused,
        }
    }

    /// Each record of a workspace here whose reach moved: one of this device's writes of it was
    /// sent, taken in by another device that keeps the workspace, or refused. What tells an
    /// app's windows to read `reach(r)` again (the app host's `follow_reach`).
    #[must_use]
    pub fn reach_moved(
        &self,
    ) -> tokio::sync::broadcast::Receiver<tilo_peer_state::reach::ReachMoved> {
        self.inner.store.reach_moved()
    }

    /// Whether this device runs `app`'s action `address` on `inputs`, which runs once in
    /// `workspace` ([`crate::work::Turn::Once`]); with `done`, keep that it ran and let the turn
    /// go. Asking again while this device runs it renews its claim.
    #[cfg(any(feature = "apps", feature = "agents"))]
    pub(crate) async fn once_turn(
        &self,
        workspace: &str,
        app: &str,
        address: String,
        inputs: serde_json::Value,
        answer: Option<serde_json::Value>,
    ) -> Result<collab_types::store::wire::Turn, String> {
        use crate::work::{NotTaken, Turn};
        use collab_types::store::wire::Turn as Answer;
        if address.split_once('/').map(|(of, _)| of) != Some(app) {
            return Err(format!(
                "{app} runs only its own actions once, not {address}"
            ));
        }
        let turn = Turn::once(address, inputs);
        if let Some(answer) = answer {
            crate::work::keep_done(self, workspace, &turn, answer).await?;
            self.write_lease(workspace, &turn.lease(), 0).await?;
            let kept = crate::work::turn_done(self, workspace, &turn).await;
            return Ok(Answer::Done(kept.unwrap_or_default()));
        }
        Ok(
            match crate::work::takes_turn(self, workspace, &turn).await {
                Ok(_claim) => Answer::Take,
                Err(NotTaken::Done(answer)) => Answer::Done(answer),
                Err(NotTaken::Ineligible(why)) => {
                    tracing::debug!(%workspace, lease = %turn.lease(), %why, "a once-only action waits for a device that may run it");
                    Answer::Later
                }
                Err(NotTaken::TakenBy(_) | NotTaken::Waiting { .. } | NotTaken::Unwritten(_)) => {
                    Answer::Later
                }
            },
        )
    }

    /// Carry out the write `command` of `app` on the workspace `hosted` holds, as `device`,
    /// holding the workspace until the last of its frames is kept. [`Unkept::Keys`] when it
    /// needs keys this device does not hold yet: nothing was written, and the caller waits for
    /// them with the lock let go ([`write_with_keys`]).
    #[cfg(any(feature = "apps", feature = "agents"))]
    async fn write_resources(
        &self,
        mut hosted: tokio::sync::OwnedMutexGuard<HostedWorkspace>,
        device: std::sync::Arc<super::MemberDevice>,
        app: &str,
        command: collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, Unkept> {
        use collab_types::store::wire::Reply;
        // Every write names who made it, the app itself where nobody is at it: one that names no
        // one is signed by nobody here, as it would be decided as this device's person.
        if app_records::names_no_one(&command) {
            return Err(app_records::nameless(app).into());
        }
        if let collab_types::store::wire::Command::Retire {
            app: retiring,
            active_ids,
            active_names,
            retired,
            surface,
            invoker,
        } = &command
        {
            let running = hosted.peer().running_surface(retiring);
            let (writes, dropped, waiting) = {
                let mut store = self.store_of(&mut hosted);
                tilo_resource_store::wire::retire(
                    &mut store,
                    retiring,
                    (
                        active_ids.as_slice(),
                        active_names.as_slice(),
                        retired.as_slice(),
                    ),
                    running,
                    *surface,
                    invoker,
                )?
            };
            if waiting {
                return Ok(collab_types::store::wire::Reply::Retire {
                    dropped: 0,
                    waiting: true,
                });
            }
            self.keep_writes(hosted, device, app, writes, None).await?;
            return Ok(collab_types::store::wire::Reply::Retire {
                dropped,
                waiting: false,
            });
        }
        // The store's types and verbs are declared before the first write, not by a read that
        // came before it: a store nobody read yet places a write by what its surfaces name.
        drop(self.store_of(&mut hosted));
        // A record's making that the workspace holds already, or whose changes wait here for what
        // they build on, makes nothing: a second making would be a second first change of it, which
        // every change written on the first one would then wait behind.
        let makings = makings(&command);
        let made: Vec<(String, String)> = if makings.is_empty() {
            Vec::new()
        } else {
            let held: Vec<bool> = {
                let store = self.store_of(&mut hosted);
                makings
                    .iter()
                    .map(|(kind, id, _)| store.index().get(kind, id).is_some())
                    .collect()
            };
            let peer = hosted.peer();
            makings
                .into_iter()
                .zip(held)
                .filter(|((kind, id, readers), held)| {
                    *held
                        || (!readers.is_empty()
                            && peer.holds_waiting(
                                app,
                                &tilo_resource_store::store::content_id(readers, kind, id),
                            ))
                })
                .map(|((kind, id, _), _)| (kind, id))
                .collect()
        };
        let command = made_already(command, &made);
        let Some(command) = command else {
            drop(hosted);
            return Ok(Reply::Written);
        };
        if self
            .put_in_place(&mut hosted, &device, app, &command)
            .await?
        {
            drop(hosted);
            return Ok(Reply::Written);
        }

        // A batch the store refuses a step of writes none of its steps.
        let history = HistoryMove::of(&command);
        let writes = tilo_resource_store::wire::draft(&mut self.store_of(&mut hosted), command)
            .map_err(|refused| refused.error.to_string())?;
        self.keep_draft(hosted, device, app, writes, None, history.as_ref())
            .await
    }

    /// Check `writes` against the store as [`Self::check_batch_here`] does, unless they are one
    /// document's write the store judges whole as it takes it in ([`taken_whole`]): whether they
    /// were checked.
    fn check_unless_taken_whole(
        &self,
        hosted: &mut HostedWorkspace,
        device: [u8; 32],
        writes: &[tilo_resource_store::Written],
        action: Option<&collab_types::WorkspaceCommit>,
    ) -> Result<bool, String> {
        let checked = !taken_whole(writes, action.is_none());
        if checked {
            let origin = hosted.origin_leaves(device, writes, true);
            self.check_batch_here(hosted, device, writes, &origin)?;
        }
        Ok(checked)
    }

    /// Judge `writes` against `hosted`'s store before a frame of their batch is retained: the
    /// origin's write by the same leave a holder judges it by, so a write this device carries
    /// for a member is no more than one it would take from them, and every other write against
    /// what the store holds, as the writes before it in the batch leave it.
    ///
    /// One write that builds on what the store holds needs none of it: the store judges it as it
    /// takes it in ([`Self::take_resource_write`]), before a frame of it is carried, so a write
    /// it refuses leaves nothing on the wire. A write whose earlier change is not here would be
    /// held there instead, and the folder must hear that it is not sent.
    #[tracing::instrument(level = "trace", name = "records.check_batch", skip_all)]
    fn check_batch_here(
        &self,
        hosted: &mut HostedWorkspace,
        device: [u8; 32],
        writes: &[tilo_resource_store::Written],
        origin: &std::collections::HashMap<String, OriginLeave>,
    ) -> Result<(), String> {
        let taken_as_is = {
            let mut store = self.store_of(hosted);
            writes.len() == 1
                && origin.is_empty()
                && writes.iter().all(|write| {
                    write
                        .change
                        .deps()
                        .iter()
                        .all(|dep| store.has_change(&write.doc, dep))
                })
        };
        if taken_as_is {
            return Ok(());
        }
        let checked =
            self.store_of(hosted)
                .check_batch_with(writes, device, &OriginAdmission { origin });
        #[cfg(feature = "files")]
        if let Err(refusal) = &checked
            && matches!(refusal, tilo_resource_store::Refusal::Underived(_))
        {
            // The records' own histories are not ones the store takes: no later write of them
            // passes, so the folder that holds them answers at once rather than wait for one.
            self.note_refused_writes(
                &hosted.workspace_id().to_string(),
                writes,
                &refused_words(refusal),
            );
        }
        checked.map_err(|refusal| refused_words(&refusal))
    }

    /// Take in, on a copy whose keys just arrived, a record the workspace holds that `writes` were
    /// drafted to found because its store had not taken it in yet, which the keys open now:
    /// [`Unkept::Behind`] when it did, so the write is drafted again on top of it rather than
    /// founding it a second time.
    ///
    /// Only a record this take-in brought into the store is behind: one the store held already
    /// when the write was drafted is founded again by the caller's own changes, which a second
    /// draft carries as they are, and naming it behind would draft them again without end.
    async fn check_behind(
        &self,
        hosted: &mut HostedWorkspace,
        app: &str,
        writes: &[tilo_resource_store::Written],
    ) -> Result<(), Unkept> {
        if hosted.member.is_none() {
            return Ok(());
        }
        let mut behind: Vec<&str> = writes
            .iter()
            .filter(|write| {
                write.change.deps().is_empty() && hosted.peer().holds_document(app, &write.doc)
            })
            .map(|write| write.doc.as_str())
            .collect();
        {
            let store = self.store_of(hosted);
            behind.retain(|doc| store.document(doc).is_none());
        }
        if behind.is_empty() {
            return Ok(());
        }
        self.recall_member_resources(hosted, None).await?;
        if behind
            .iter()
            .any(|doc| self.store_of(hosted).document(doc).is_some())
        {
            return Err(Unkept::Behind);
        }
        Ok(())
    }

    /// Admit `writes`, drafted against `hosted`'s store, and keep them in order as `device`'s
    /// writes for `app`: the store applies each as it is kept, and every holder is sent it.
    ///
    /// Writes to several documents are one action, which every store takes whole or not at all:
    /// each write carries the action's commit, and a store that stops between two of them takes
    /// none. `action` is the action they are part of when its other writes come apart (an app's
    /// write of several records, one record at a time): the store takes these once the others
    /// are here.
    ///
    /// [`Unkept::Keys`] when a write needs keys this device does not hold yet, before any of
    /// them is kept: the caller lets the lock go, waits for them and drafts the writes again
    /// ([`write_with_keys`]).
    pub(super) async fn keep_writes(
        &self,
        hosted: tokio::sync::OwnedMutexGuard<HostedWorkspace>,
        device: std::sync::Arc<super::MemberDevice>,
        app: &str,
        writes: Vec<tilo_resource_store::Written>,
        action: Option<collab_types::WorkspaceCommit>,
    ) -> Result<collab_types::store::wire::Reply, Unkept> {
        self.keep_draft(hosted, device, app, writes, action, None)
            .await
    }

    #[tracing::instrument(level = "trace", name = "records.keep_writes", skip_all)]
    async fn keep_draft(
        &self,
        mut hosted: tokio::sync::OwnedMutexGuard<HostedWorkspace>,
        device: std::sync::Arc<super::MemberDevice>,
        app: &str,
        mut writes: Vec<tilo_resource_store::Written>,
        action: Option<collab_types::WorkspaceCommit>,
        history: Option<&HistoryMove>,
    ) -> Result<collab_types::store::wire::Reply, Unkept> {
        let app = app.to_owned();
        by_document(&mut writes);
        // The store's types and verbs are declared before the origin's leave reads them.
        drop(self.store_of(&mut hosted));
        // A batch the store refuses a step of keeps none of its steps. One document's write that
        // goes out as one frame is judged as the store takes it in, all of it or none
        // ([`HostedWorkspace::take_drafted`]): each change once, by the leave its author writes
        // under. Any other batch is checked against the store as the writes before each leave
        // it, before a frame of it is retained, its origin's write by the same leave a holder
        // judges it by, so a write this device carries for a member is no more than one it
        // would take from them.
        let checked =
            self.check_unless_taken_whole(&mut hosted, device.device(), &writes, action.as_ref())?;
        // A write of a document that stays on this device is kept here alone: never sealed,
        // retained, written to disk or carried to another device.
        let (here, writes): (Vec<_>, Vec<_>) = writes
            .into_iter()
            .partition(|write| collab_types::stays_on_device(&write.doc));
        if !here.is_empty() {
            hosted.resources.keep_here(&here, device.device())?;
            if writes.is_empty() {
                return Ok(collab_types::store::wire::Reply::Written);
            }
        }
        // The store takes these writes as they are kept, unless the action has others to come.
        let whole = action.is_none();
        let mut documents = BTreeSet::new();
        let missing = {
            let peer = hosted.peer();
            writes.iter().any(|write| {
                documents.insert(&write.doc)
                    && !write.change.deps().is_empty()
                    && !peer.holds_document(&app, &write.doc)
            })
        };
        if missing {
            if hosted.member.is_some() {
                self.recall_member_resources(&mut hosted, None).await?;
            } else {
                self.recall(&mut hosted).await?;
            }
        }
        self.check_behind(&mut hosted, &app, &writes).await?;
        let batches: Vec<&[tilo_resource_store::Written]> =
            writes.chunk_by(|a, b| a.doc == b.doc).collect();
        // Route on the held peer so its document index follows only changes since the
        // last write. Clone that same state for admission before releasing the lock.
        let (apps, mut candidate) = {
            let peer = hosted.peer();
            let apps = routed_apps(&hosted, &peer, &self.inner.host.surfaces, &app, &batches)?;
            (apps, peer.clone())
        };
        let requests = self
            .admit_batches(
                &hosted,
                &mut candidate,
                &device,
                &app,
                (&apps, &batches),
                DraftContext {
                    action: action.as_ref(),
                    history,
                },
            )
            .instrument(tracing::trace_span!("records.admit"))
            .await?;

        // A member copy keeps the write here whether or not the device serving it is reached: it
        // goes to that device now, or the moment the link is back, and `served` answers once it
        // holds it.
        let (complete, answer) = tokio::sync::oneshot::channel();
        let workspaces = self.clone();
        // Once retention starts, every write is kept even if the caller goes away: the batch is
        // one action, and its records are noted as the write the caller is making.
        //
        // Kept on the runtime the service carries its writes on, never on the one that asked:
        // the retained work owns the workspace's lock until it is done, so a caller's runtime
        // that is not driving tasks — a current-thread runtime whose thread is held, as the
        // daemon's layout provider asks through the app runtime while that thread may be sending
        // to a tilolang process — would hold the lock for good and every other write of the
        // workspace behind it. The service's writes thread runs nothing else that waits on a
        // process, and a write waits out the key service or a link there without the thread
        // that asked ([`Workspaces::carry_write`]).
        let retained = tilo_peer_state::reach::carrying(async move {
            let keeping = Keeping::begin(&mut hosted);
            let (result, carrying) = workspaces
                .keep_batches(
                    keeping.0,
                    &device,
                    &apps,
                    (&writes, &requests),
                    (whole, checked),
                )
                .instrument(tracing::trace_span!("records.apply"))
                .await;
            drop(keeping);
            // The workspace's copy is written through once for the whole action, before it is
            // answered, with the workspace let go: every document it wrote at once, and nobody's
            // read or write waits on the disk.
            let kept = if hosted.unkept {
                hosted.keep_later()
            } else {
                Ok(None)
            };
            let log = hosted.resources.change_log();
            let logged = log.appended();
            let workspace = hosted.workspace().to_owned();
            let shared = std::sync::Arc::clone(tokio::sync::OwnedMutexGuard::mutex(&hosted));
            drop(hosted);
            let kept = Self::flush_kept(&shared, kept, (&log, logged)).await;
            let kept = kept.and(workspaces.carry_staged(carrying).await);
            let result = result.and_then(|reply| kept.map(|()| reply).map_err(Unkept::Refused));
            workspaces.wrote_action(&workspace, &app, &writes);
            let _ = complete.send(result);
            Self::compact_when_due(&shared, &log);
        })
        // Its steps are timed as parts of the write, on whichever thread they run.
        .instrument(tracing::Span::current());
        match self.record_writes_runtime() {
            Some(runtime) => drop(runtime.spawn(retained)),
            // No runtime at all is one no caller can be on: a write asks from a task.
            None => drop(tokio::spawn(retained)),
        }
        answer
            .await
            .map_err(|_| Unkept::Refused("the resource writer stopped".to_owned()))?
    }
}

impl Workspaces {
    /// Make what a write kept durable, with the workspace let go: the copy's change `kept` written
    /// through ([`Self::write_kept`]), and what the store's documents took, which is in the same
    /// log, flushed up to `logged`: with the copy's change when there was one, and on its own
    /// when there was none.
    #[tracing::instrument(level = "trace", name = "records.flush", skip_all)]
    async fn flush_kept(
        shared: &std::sync::Arc<tokio::sync::Mutex<HostedWorkspace>>,
        kept: Result<Option<super::peer_parts::Kept>, String>,
        (log, logged): (&super::change_log::ChangeLog, super::change_log::Appended),
    ) -> Result<(), String> {
        Self::write_kept(shared, kept).await?;
        log.sync_apart(logged).await
    }

    /// Tell whoever follows the documents `writes`, one action's, sorted by document, that each
    /// is kept now: every one of them is, so whoever it wakes reads the whole action, and a
    /// message's files are read with the message they were sent with.
    fn wrote_action(&self, workspace: &str, app: &str, writes: &[tilo_resource_store::Written]) {
        let documents: Vec<String> = writes
            .chunk_by(|a, b| a.doc == b.doc)
            .filter_map(|batch| batch.first().map(|write| write.doc.clone()))
            .collect();
        let together = std::sync::Arc::new(documents.clone());
        for document in &documents {
            self.wrote_together(workspace, app, document, std::sync::Arc::clone(&together));
        }
    }

    /// Keep and send out what an action staged at the store ([`Self::keep_batches`]), with nobody
    /// waiting on the workspace for the store's disk. It is kept whatever became of the rest of
    /// the action, as it would have been under the workspace's lock.
    #[tracing::instrument(level = "trace", name = "records.carry", skip_all)]
    async fn carry_staged(
        &self,
        carrying: Option<crate::workspace_documents::Carrying>,
    ) -> Result<(), String> {
        let Some(carrying) = carrying else {
            return Ok(());
        };
        let carrier = self.clone();
        tokio::task::spawn_blocking(move || carrier.inner.records.carried(carrying))
            .await
            .unwrap_or_else(|error| Err(error.to_string()))
    }

    /// Admit each of `batches`, one document's writes each, as `apps` names the app its document
    /// is signed for, answering the frames each goes out as. The action is kept whole or not at
    /// all: what its other documents drafted when one is refused is dropped with it, and their
    /// numbers handed back.
    async fn admit_batches(
        &self,
        hosted: &HostedWorkspace,
        candidate: &mut tilo_peer_state::StatePeer,
        device: &super::MemberDevice,
        app: &str,
        (apps, batches): (&[String], &[&[tilo_resource_store::Written]]),
        context: DraftContext<'_>,
    ) -> Result<Vec<Vec<neighbour_wire::NeighbourMsg>>, Unkept> {
        // A caller-supplied commit is authoritative, including parts that have yet
        // to arrive. Only a complete local draft needs its delivery groups inferred.
        let commits = if context.action.is_none() && batches.len() > 1 {
            commits_by_readers(
                hosted.workspace_id().as_uuid(),
                candidate,
                device,
                app,
                batches,
            )
        } else {
            BTreeMap::new()
        };
        let mut requests = Vec::with_capacity(batches.len());
        for (at, batch) in batches.iter().enumerate() {
            let action = context.action.or_else(|| {
                batch
                    .first()
                    .and_then(|write| commits.get(write.readers.as_str()))
            });
            let admitted = self
                .admit_resource_write(
                    hosted,
                    candidate,
                    device,
                    apps.get(at).map_or(app, String::as_str),
                    (batch, DraftContext { action, ..context }),
                )
                .await;
            match admitted {
                Ok((_envelopes, frames)) => requests.push(frames),
                Err(unkept) => {
                    self.unnumber_unkept(
                        hosted,
                        device.device(),
                        apps.get(..at).unwrap_or_default(),
                        (batches.get(..at).unwrap_or_default(), &requests),
                    );
                    return Err(unkept);
                }
            }
        }
        Ok(requests)
    }

    /// Keep `writes`, sorted by document ([`by_document`]), one document's at a time with the
    /// frames `requests` drafted for them, and stage each to be carried once it is kept: one the
    /// store or the workspace refuses leaves no bytes on the wire, under the numbers its store's
    /// next draft takes again. The batch was checked whole before. What is staged is carried
    /// once the workspace is let go ([`crate::workspace_documents::WorkspaceDocuments::carried`]),
    /// whether or not the batch was kept whole.
    async fn keep_batches(
        &self,
        hosted: &mut HostedWorkspace,
        device: &super::MemberDevice,
        apps: &[String],
        (writes, requests): (
            &[tilo_resource_store::Written],
            &[Vec<neighbour_wire::NeighbourMsg>],
        ),
        (whole, checked): (bool, bool),
    ) -> (
        Result<collab_types::store::wire::Reply, Unkept>,
        Option<crate::workspace_documents::Carrying>,
    ) {
        let author = device.device();
        #[cfg(feature = "files")]
        let workspace = hosted.workspace_id();
        let batches: Vec<&[tilo_resource_store::Written]> =
            writes.chunk_by(|a, b| a.doc == b.doc).collect();
        // The frames the admission built, never framed again here.
        let messages = requests;
        #[cfg(test)]
        write_work::frames(messages.iter().map(Vec::len).sum::<usize>());
        let mut kept: Vec<neighbour_wire::NeighbourMsg> = Vec::new();
        let mut taken = Ok(());
        for (at, (batch, messages)) in batches.iter().zip(messages).enumerate() {
            let app = apps.get(at).map_or("", String::as_str);
            // A batch left to be judged as it is taken in, which went out as more than one frame,
            // is taken as any holder takes it: it is checked whole first.
            let judged_as_taken = checked || (whole && messages.len() == 1);
            if !judged_as_taken
                && let Err(refusal) = self.store_of(&mut *hosted).check_batch(batch, author)
            {
                // The record's own history is not one the store takes: its folder answers at
                // once, rather than wait for a write that can never pass.
                #[cfg(feature = "files")]
                if matches!(refusal, tilo_resource_store::Refusal::Underived(_)) {
                    self.note_refused_writes(
                        &workspace.to_string(),
                        batch,
                        &refused_words(&refusal),
                    );
                }
                taken = Err(refused_words(&refusal).into());
            } else {
                taken = self
                    .take_resource_write(
                        hosted,
                        device,
                        app,
                        (batch, whole),
                        messages,
                        // Compaction can consume a sequence the batch already drafted: it runs
                        // once the whole batch went out, below.
                        false,
                        // One notice per action, once its every document is kept.
                        false,
                    )
                    .await;
            }
            if taken.is_err() {
                // The documents kept before the refused one keep their numbers: from it on,
                // nothing was kept.
                self.unnumber_unkept(
                    hosted,
                    author,
                    apps.get(at..).unwrap_or_default(),
                    (
                        batches.get(at..).unwrap_or_default(),
                        requests.get(at..).unwrap_or_default(),
                    ),
                );
                break;
            }
            kept.extend(messages.iter().cloned());
        }
        // What the store kept goes out together, behind one barrier for the action's frames
        // instead of one for each document it wrote; what was kept before a document was
        // refused goes out too, as it would have one document at a time.
        #[cfg_attr(
            not(feature = "device-keys"),
            expect(unused_mut, reason = "nothing compacts")
        )]
        let mut carrying =
            match self
                .inner
                .records
                .stage_carry(hosted.workspace_id(), author, &kept)
            {
                Ok(carrying) => carrying,
                Err(error) => return (Err(taken.err().unwrap_or(Unkept::Refused(error))), None),
            };
        if let Err(unkept) = taken {
            return (Err(unkept), carrying);
        }
        // A member copy compacts nothing: the device serving it does.
        #[cfg(feature = "device-keys")]
        if hosted.member.is_none() {
            // A compaction is kept at the store at once, and retires the writes it covers that
            // the store serves then: what the action carried is kept before it.
            if self.compacts_sealed_now(hosted)
                && let Some(carrying) = carrying.take()
                && let Err(error) = self.inner.records.carried(carrying)
            {
                return (Err(Unkept::Refused(error)), None);
            }
            let mut staged = Vec::new();
            if let Err(error) = self.compact_sealed_histories(hosted, &mut staged).await {
                tracing::warn!(workspace = %hosted.workspace(), %error, "hosted workspace did not compact a sealed record");
            }
            if let Err(error) = self.inner.records.finish(staged) {
                tracing::warn!(workspace = %hosted.workspace(), %error, "hosted workspace did not carry a compaction");
            }
        }
        (Ok(collab_types::store::wire::Reply::Written), carrying)
    }

    /// Hand back the numbers of `requests`, the drafted writes of `batches` (one document's
    /// writes each) that `author` drops before keeping them ([`Self::unnumber_envelopes`]), each
    /// under the app it was signed for ([`routed_app`]).
    fn unnumber_unkept(
        &self,
        hosted: &HostedWorkspace,
        author: [u8; 32],
        apps: &[String],
        (batches, requests): (
            &[&[tilo_resource_store::Written]],
            &[Vec<neighbour_wire::NeighbourMsg>],
        ),
    ) {
        for ((app, batch), frames) in apps.iter().zip(batches).zip(requests) {
            if let Some(write) = batch.first()
                && let Some(first) = frames.first().and_then(|frame| match frame {
                    neighbour_wire::NeighbourMsg::AppDocument { envelope, .. } => {
                        Some(envelope.seq)
                    }
                    _ => None,
                })
            {
                self.unnumber(
                    (hosted.workspace_id(), app, &write.doc, author),
                    first,
                    u64::try_from(frames.len()).unwrap_or(u64::MAX),
                );
            }
        }
    }
}

/// Only a successful store draft spanning multiple requested steps can supply
/// these links. A stamp on an ordinary write is no evidence of an inverse.
struct HistoryMove {
    invocation: String,
    steps: Vec<String>,
    actor: Option<tilo_actions::Acting>,
}

#[derive(Clone, Copy, Default)]
struct DraftContext<'a> {
    action: Option<&'a collab_types::WorkspaceCommit>,
    history: Option<&'a HistoryMove>,
}

const UNIDENTIFIED: &str = "the write does not identify every record kind it changes";

impl HistoryMove {
    #[cfg(any(feature = "apps", feature = "agents"))]
    fn of(command: &collab_types::store::wire::Command) -> Option<Self> {
        let collab_types::store::wire::Command::UndoMany { invocations, stamp } = command else {
            return None;
        };
        // A single step can split into several writes, including the removal
        // or restoration of a child. The store verifies and attributes each
        // target of that split. Only inverses of separate steps need to look
        // through a staged predecessor to identify an unnamed field edit.
        if invocations.len() < 2 {
            return None;
        }
        Some(Self {
            invocation: stamp.invocation.clone(),
            steps: invocations.clone(),
            actor: collab_types::claim::stamp_invoker(stamp).ok(),
        })
    }

    /// The caller holds one store guard for the individual reads and the joint
    /// resolution. The result owns its kinds and needs no lock during admission.
    fn kinds(
        &self,
        store: &mut Store,
        writes: &[tilo_resource_store::Written],
    ) -> Result<collab_types::claim::RecordKinds, &'static str> {
        let first = writes.first().ok_or(UNIDENTIFIED)?;
        if writes
            .iter()
            .any(|w| w.doc != first.doc || w.readers != first.readers)
        {
            return Err(UNIDENTIFIED);
        }
        let known: collab_types::claim::RecordKinds = writes
            .iter()
            .map(|w| (w.change.hash().0, store.written_kinds(w)))
            .filter(|(_, kinds)| !kinds.is_empty())
            .collect();
        if writes.len() < 2 || known.len() == writes.len() {
            return Ok(known);
        }
        let held = store.document(&first.doc).ok_or(UNIDENTIFIED)?;
        if first.change.deps() != held.get_heads()
            || store.index().readers(&first.doc) != Some(first.readers.as_str())
        {
            return Err(UNIDENTIFIED);
        }
        let changes = self.ordered(held, writes)?;
        let (resolved, missing) =
            collab_types::claim::store_record_kinds_placed(&first.doc, Some(held), &changes);
        if !missing.is_empty()
            || resolved.len() != changes.len()
            || known
                .iter()
                .any(|(hash, set)| resolved.get(hash) != Some(set))
        {
            return Err(UNIDENTIFIED);
        }
        Ok(resolved)
    }

    fn ordered(
        &self,
        held: &Automerge,
        writes: &[tilo_resource_store::Written],
    ) -> Result<Vec<AmChange>, &'static str> {
        let actor = self.actor.as_ref().ok_or(UNIDENTIFIED)?;
        let mut changes = Vec::with_capacity(writes.len());
        let mut remaining = self.steps.iter();
        let mut removed = BTreeSet::new();
        for write in writes {
            let stamp = collab_types::Stamp::of(&write.change).ok_or(UNIDENTIFIED)?;
            let link = stamp.undoes.as_deref().ok_or(UNIDENTIFIED)?;
            let target = stamp.context.as_ref().and_then(|c| c.resource.as_ref());
            if self.invocation.is_empty()
                || stamp.invocation != self.invocation
                || link.is_empty()
                || link == self.invocation
                || !remaining.any(|step| step == link)
                || &collab_types::claim::stamp_invoker(&stamp).map_err(|_| UNIDENTIFIED)? != actor
                || changes
                    .last()
                    .is_some_and(|prev: &AmChange| write.change.deps() != [prev.hash()])
                || !identified_rows(held, write, target, link, &mut removed)
            {
                return Err(UNIDENTIFIED);
            }
            changes.push(write.change.clone());
        }
        Ok(changes)
    }
}

/// Resolve field edits and inverses of distinct row creations against held rows.
/// Neither a missing row nor conflicting kinds can be filled from a call.
fn identified_rows(
    held: &Automerge,
    write: &tilo_resource_store::Written,
    target: Option<&tilo_actions::ActionResource>,
    link: &str,
    removed: &mut BTreeSet<String>,
) -> bool {
    let Some(touched) = collab_types::touch::touches(held, &write.doc, &write.change) else {
        return false;
    };
    if touched.readers.is_some() || touched.resources.is_empty() {
        return false;
    }
    touched.resources.iter().all(|(id, part)| {
        let key = format!("{}{id}", collab_types::claim::STORE_RECORD);
        let Ok(rows) = held.get_all(ROOT, key) else {
            return false;
        };
        let [(_, row)] = rows.as_slice() else {
            return false;
        };
        let Ok(kinds) = held.get_all(row, collab_types::claim::STORE_RECORD_KIND) else {
            return false;
        };
        let [(value, _)] = kinds.as_slice() else {
            return false;
        };
        let Some(kind) = value.as_str().filter(|k| !k.is_empty()) else {
            return false;
        };
        !part.made
            && !part.placed
            && part.retyped_from.is_none()
            && !removed.contains(id)
            && if part.removed {
                // A staged deletion has no fields. Require the exact creation
                // being undone, never an id or kind supplied by the caller.
                touched.resources.len() == 1
                    && part.fields.is_empty()
                    && write.change.decode().operations.len() == 1
                    && held
                        .hash_for_opid(row)
                        .and_then(|hash| held.get_change_by_hash(&hash))
                        .and_then(|change| collab_types::Stamp::of(&change))
                        .is_some_and(|source| source.invocation == link)
                    && removed.insert(id.clone())
            } else {
                !part.fields.is_empty()
            }
            && part.kind.as_deref() == Some(kind)
            && target.is_none_or(|r| r.id == *id && r.kind == kind)
    })
}

/// Whether `writes`, `whole` when they are no part of an action whose other writes come apart, are
/// one document's write that goes out as one frame: what the store takes in all or none of as
/// it judges it ([`HostedWorkspace::take_drafted`]), with no check before. A write of a document
/// that stays on this device is kept here alone, never taken in so.
fn taken_whole(writes: &[tilo_resource_store::Written], whole: bool) -> bool {
    let Some(first) = writes.first() else {
        return false;
    };
    let bytes: usize = writes
        .iter()
        .map(|write| write.change.raw_bytes().len())
        .sum();
    whole
        && !collab_types::stays_on_device(&first.doc)
        && writes.iter().all(|write| write.doc == first.doc)
        && bytes <= collab_types::MAX_DOCUMENT_MUTATION_BYTES
}

/// `writes` as one admitted write per document: each document's changes together, the first of
/// them keeping the call they were made for and the rest naming it, so its readers always receive
/// the call with the changes that name it. Documents keep the order the action first wrote them
/// in, and each its own changes' order.
fn by_document(writes: &mut [tilo_resource_store::Written]) {
    let mut order: Vec<String> = Vec::new();
    for write in &*writes {
        if !order.contains(&write.doc) {
            order.push(write.doc.clone());
        }
    }
    writes.sort_by_key(|write| order.iter().position(|doc| *doc == write.doc));
}

/// The app each of `batches`, a write's documents in order, is signed for: [`routed_app`] of
/// each document, or `app` for a batch naming none.
fn routed_apps(
    hosted: &HostedWorkspace,
    peer: &tilo_peer_state::StatePeer,
    surfaces: &collab_types::app_surface::Surfaces,
    app: &str,
    batches: &[&[tilo_resource_store::Written]],
) -> Result<Vec<String>, String> {
    batches
        .iter()
        .map(|batch| {
            batch.first().map_or_else(
                || Ok(app.to_owned()),
                |write| {
                    routed_app(
                        hosted,
                        peer,
                        surfaces,
                        app,
                        &write.doc,
                        Proposed::Batch(batch),
                    )
                },
            )
        })
        .collect()
}

#[derive(Clone, Copy)]
pub(super) enum Proposed<'a> {
    Batch(&'a [tilo_resource_store::Written]),
    Raw { changes: &'a [u8], snapshot: bool },
}

/// The app a document is written under: `app` for an app's own document, and for a document of
/// the workspace's store the app whose route already holds it, where that app's surface declares
/// or imports the kinds being written.
///
/// A store's document is one document, whichever app's process writes it: the placements of one
/// reader set hold the resources of many apps' kinds, and a person's own state of one kind is
/// kept by each app's process that runs there. A signed frame names the one app whose route every
/// holder keeps the document by, so a second app's write continues that app's history rather than
/// founding a second copy of the same document under its own name, as the record's own app names
/// a change whichever store opened the record ([`collab_types::app_surface::app_of_kind`]).
///
/// This selects the history and keys only. The caller still needs leave to change each record.
pub(super) fn routed_app(
    hosted: &HostedWorkspace,
    peer: &tilo_peer_state::StatePeer,
    surfaces: &collab_types::app_surface::Surfaces,
    app: &str,
    document: &str,
    proposed: Proposed<'_>,
) -> Result<String, String> {
    if !collab_types::is_store_document(document) {
        return Ok(app.to_owned());
    }
    let routes = peer.apps_holding(document);
    let competing = routes.len() > 1;
    if !competing && routes.first().is_none_or(|route| route == app) {
        // Founding and ordinary own writes still pass the normal admission checks.
        return Ok(app.to_owned());
    }
    let refusal = "the write does not identify one signed history of this resource";
    let changes = match proposed {
        Proposed::Batch(writes) => writes
            .iter()
            .map(|write| write.change.clone())
            .collect::<Vec<_>>(),
        Proposed::Raw { changes, snapshot } if competing => {
            if snapshot {
                return Err(refusal.into());
            }
            tilo_automerge_isolate::parse_changes(changes).map_err(|error| error.to_string())?
        }
        Proposed::Raw { .. } => Vec::new(),
    };
    let store = hosted.resources.store_mut();
    let held = store.document(document);
    if held.is_none() && collab_types::store_content_resource(document).is_none() {
        return if competing {
            Err(refusal.into())
        } else {
            Ok(app.to_owned())
        };
    }
    let kinds = if changes.is_empty() {
        None
    } else {
        let (kinds, missing) =
            collab_types::claim::store_record_kinds_placed(document, held, &changes);
        if !missing.is_empty() || kinds.is_empty() {
            return Err("the write does not identify every record kind it changes".into());
        }
        Some(kinds.into_values().flatten().collect::<BTreeSet<_>>())
    };
    drop(store);
    let mut eligible = routes.into_iter().filter(|route| {
        if let Some(kinds) = &kinds {
            let writable = surfaces.writes_kinds_of(route);
            kinds.iter().all(|kind| writable.contains(kind))
        } else {
            collab_types::claim::store_content_kind(document)
                .or_else(|| collab_types::placed_owner(document))
                .is_none_or(|kind| surfaces.kinds_of(route).iter().any(|k| k == kind))
        }
    });
    if !competing {
        return Ok(eligible.next().unwrap_or_else(|| app.to_owned()));
    }
    unique_history(eligible, &changes, |route, parents| {
        peer.holds_parents(route, document, parents)
    })
    .ok_or_else(|| refusal.to_owned())
}

/// Each dependency outside this batch must already belong to the same
/// admitted history. Neither a shared ancestor nor a route we cannot read
/// identifies one history unambiguously.
fn unique_history(
    routes: impl Iterator<Item = String>,
    changes: &[AmChange],
    holds: impl Fn(&str, &[ChangeHash]) -> Option<bool>,
) -> Option<String> {
    let made: BTreeSet<_> = changes.iter().map(AmChange::hash).collect();
    let parents: Vec<_> = changes
        .iter()
        .flat_map(AmChange::deps)
        .filter(|hash| !made.contains(*hash))
        .copied()
        .collect();
    if parents.is_empty() {
        return None;
    }
    let mut selected = None;
    for route in routes {
        if holds(&route, &parents)? && selected.replace(route).is_some() {
            return None;
        }
    }
    selected
}

/// Group the documents of a local action that travel to the same readers. A
/// receiver waits for every head in a commit. Its copy cannot open a document
/// for another reader set, such as a private draft cleared by a shared edit.
/// The store still checks and keeps the entire draft together under one invocation.
///
/// The writes that found their document are no part: they are drafted as the document's first
/// snapshot, which claims no change, so a reader holding the record sealed could never find them
/// taken in, and every record the action names would wait for them for good. A document nobody
/// holds yet has nothing another record's write could land out of step with, and it is kept in
/// its place in the batch all the same.
fn commits_by_readers<'a>(
    workspace: uuid::Uuid,
    peer: &tilo_peer_state::StatePeer,
    device: &super::MemberDevice,
    app: &str,
    batches: &[&'a [tilo_resource_store::Written]],
) -> BTreeMap<&'a str, collab_types::WorkspaceCommit> {
    let mut groups = BTreeMap::<&str, Vec<collab_types::CommitPart>>::new();
    for batch in batches {
        let Some(first) = batch.first() else { continue };
        if !peer.holds_document(app, &first.doc) {
            continue;
        }
        let heads = batch
            .iter()
            .map(|write| write.change.hash())
            .filter(|hash| !batch.iter().any(|other| other.change.deps().contains(hash)))
            .map(|hash| hash.0)
            .collect();
        groups
            .entry(&first.readers)
            .or_default()
            .push(collab_types::CommitPart {
                app: app.to_owned(),
                document: first.doc.clone(),
                heads,
            });
    }
    let at_ms = tilo_clock::wall()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    groups
        .into_iter()
        .filter(|(_, parts)| parts.len() > 1)
        .map(|(readers, parts)| {
            let commit = collab_types::WorkspaceCommit::new(
                workspace,
                collab_types::CommitAuthor {
                    actor: None,
                    device: device.device(),
                },
                at_ms,
                None,
                None,
                parts,
            );
            (readers, commit)
        })
        .collect()
}

impl Workspaces {
    /// Name `app`'s `surface`, the `surface.toml` its package ships, where this device's
    /// workspaces judge their resource writes by it: what launching the package does on a device
    /// that runs it, for a test whose app is a package this build does not carry.
    #[cfg(any(test, feature = "test-support"))]
    #[expect(
        clippy::panic,
        reason = "a test's surface that does not compile is the test's bug"
    )]
    pub fn declare_package_surface(&self, app: &str, surface: &[u8]) {
        if let Err(why) = crate::workspaces::keep_surface(&self.inner.host.surfaces, app, surface) {
            panic!("{why}");
        }
    }

    /// `hosted`'s store with every app surface this device knows declared
    /// ([`HostedWorkspace::store_with_surfaces`]), its live resources shown where this service
    /// shows them ([`Self::show_live`]).
    pub(super) fn store_of<'a>(
        &self,
        hosted: &'a mut HostedWorkspace,
    ) -> super::shared_store::StoreGuard<'a> {
        if let (Some(rows), Ok(device)) = (self.inner.live.get(), self.member_identity()) {
            rows.here_is(device.device());
            hosted
                .resources
                .show_live(rows, hex::encode(device.cert.user_public_key));
        }
        let reader = self.own_reader();
        let policy = hosted
            .peer()
            .permissions(reader, tilo_clock::wall())
            .map(|permissions| std::sync::Arc::clone(&permissions.policy));
        if let Ok(policy) = policy {
            hosted.resources.follow_policy(policy);
        }
        hosted.store_with_surfaces(&self.inner.host.surfaces)
    }

    /// Show the live resources of every workspace held here in `rows` from now on, as this
    /// device's person may read them: what the shell shows in the bar, quick settings and on the
    /// lock screen. Each workspace's store says what of it is live as it opens.
    pub async fn show_live(&self, rows: crate::live::LiveRows) {
        if self.inner.live.set(rows).is_err() {
            return;
        }
        for workspace in self.held_workspaces() {
            let Ok(state) = self.workspace(&workspace).await else {
                continue;
            };
            let mut hosted = state.lock().await;
            drop(self.store_of(&mut hosted));
        }
    }
}

impl Workspaces {
    /// [`Self::resource_command`] as this device's own person, for an app the device starts
    /// itself rather than through the broker: the caller is the device the service signs as. A
    /// write serving one of the invocations `serving` names is its invoker's, an agent acting for
    /// the person included. Only what the daemon handed the device's
    /// [`tilo_broker_core::services::DeviceSelf`] asks it.
    ///
    /// # Errors
    /// As [`Self::resource_command`], or this service serves no device.
    #[cfg(feature = "apps")]
    pub async fn own_resource_command(
        &self,
        itself: &tilo_broker_core::services::DeviceSelf,
        workspace: &str,
        app: &str,
        command: collab_types::store::wire::Command,
        serving: Vec<(tilo_actions::InvocationId, tilo_actions::Acting)>,
    ) -> Result<collab_types::store::wire::Reply, String> {
        self.own_kind_command(itself, workspace, (app, None), command, serving)
            .await
    }

    /// [`Self::own_resource_command`] on `app`'s records of `kind`, as a route naming the kind
    /// asks: a record the command writes first is founded as one of them.
    ///
    /// # Errors
    /// As [`Self::own_resource_command`], or the command names one of the verbs the platform
    /// writes under, which no app writes under.
    #[cfg(feature = "apps")]
    pub async fn own_kind_command(
        &self,
        itself: &tilo_broker_core::services::DeviceSelf,
        workspace: &str,
        (app, kind): (&str, Option<&str>),
        command: collab_types::store::wire::Command,
        serving: Vec<(tilo_actions::InvocationId, tilo_actions::Acting)>,
    ) -> Result<collab_types::store::wire::Reply, String> {
        if let Some(verb) = platform_verb_of(&command) {
            return Err(format!(
                "`{verb}` is the platform's own verb: no app writes under it"
            ));
        }
        let device = self.member_identity()?;
        let caller = tilo_actions::remote::Caller::authenticated(
            device.cert.user_public_key,
            device.device(),
        )
        .in_workspace(workspace);
        let mut context =
            tilo_broker_core::services::ResourceRequestContext::for_the_device_itself(
                itself, app, workspace, caller,
            )
            .serving(serving)
            .of_kind(kind.map(str::to_owned));
        // The device's own reads and writes of an app's record name the record they are of.
        if let collab_types::store::wire::Command::RecordChanges {
            record: Some(record),
            ..
        }
        | collab_types::store::wire::Command::RecordChange {
            record: Some(record),
            ..
        } = &command
        {
            context = context.on_record(record.clone());
        }
        // The device's own command, as its own person: no app asked, so no app's reader decides
        // it.
        let writes = command.writes();
        let decided =
            tilo_broker_core::services::Decided::by_the_device_itself(itself, context, command);
        // Asked on a thread that waits for no store (the broker's, where the shell's commands are
        // answered beside every app's), a write is made on the service's writes thread; a read
        // waits for the store off that thread itself ([`Self::read_held_store`]).
        if writes && super::WAITS_FOR_NO_STORE.get() {
            let workspaces = self.clone();
            return self
                .carry_write(async move { Box::pin(workspaces.resource_command(decided)).await })
                .await;
        }
        self.resource_command(decided).await
    }
}

impl Workspaces {
    /// Holds `query` open for the app `context` names, in its workspace: its first page, then
    /// each page a write here or a member's change makes different, as this device's person
    /// may read it.
    ///
    /// # Errors
    /// The workspace is not held here, or this service serves no device.
    #[cfg(feature = "apps")]
    pub async fn open_resources(
        &self,
        context: &tilo_broker_core::services::ResourceRequestContext,
        query: collab_types::store::Query,
    ) -> Result<tokio::sync::mpsc::UnboundedReceiver<collab_types::store::Page>, String> {
        let reader = person_reading(context.reader());
        let state = self
            .workspace(context.workspace_id())
            .await
            .map_err(|error| error.to_string())?;
        let mut hosted = state.lock().await;
        drop(self.store_of(&mut hosted));
        Ok(hosted
            .resources
            .open_query(query, reader, self.device_reader(context.reader())))
    }
}

/// Whether the resource change `write` landed in `opened`, and what says it did not: `sealed`
/// makes it the disposition the admission reported (`accepted`), where a document that travels
/// in the clear is looked for in the document itself.
fn resource_write_landed(
    opened: &tilo_peer_state::OpenedDocument,
    sealed: bool,
    accepted: bool,
    write: &tilo_resource_store::Written,
    decided: &str,
    taken: &tilo_peer_state::ReceiveOutcome,
) -> Result<(), String> {
    let landed = if sealed {
        accepted
    } else {
        Automerge::load(&opened.document)
            .map_err(|error| error.to_string())?
            .has_change(&write.change.hash())
    };
    if landed {
        return Ok(());
    }
    // As for a document that opens to nothing: a change the workspace holds back or
    // refuses leaves the document short of it, and only these counters and what the open
    // left out say which.
    let left_out: Vec<String> = opened
        .unmerged
        .iter()
        .map(|write| format!("{}: {:?}", hex::encode(write.author), write.reason))
        .collect();
    Err(format!(
        "the staged resource change did not pass document admission: {decided}, held \
         back {}, waiting for {}, duplicate {}, refused {}, left out {}",
        taken.deferred,
        taken.incomplete.as_deref().unwrap_or("nothing"),
        taken.duplicate,
        taken.rejected,
        if left_out.is_empty() {
            "nothing".to_owned()
        } else {
            left_out.join("; ")
        }
    ))
}

/// What a write the app makes outside an invocation it serves carries beside the command: who
/// it writes as, and the resource types and verbs whose invocation it does not serve.
#[cfg(feature = "apps")]
type Stamped = (Option<tilo_actions::Actor>, Vec<(String, String)>);

/// Stamp the writes `command` carries as this device's, the way `record_command` signs its own:
/// each write's invoker, and who the app writes as outside an invocation it serves. None of it,
/// and nothing to stamp, for a command that writes nothing.
#[cfg(feature = "apps")]
fn stamp_resource_write(
    context: &tilo_broker_core::services::ResourceRequestContext,
    surfaces: &collab_types::app_surface::Surfaces,
    workspace: &str,
    command: &mut collab_types::store::wire::Command,
    device: &super::MemberDevice,
    (writing, press_ran): (
        bool,
        &dyn Fn(&tilo_actions::remote::SignedInvocation) -> bool,
    ),
) -> Result<Stamped, String> {
    if !writing {
        return Ok((None, Vec::new()));
    }
    let caller = context.caller();
    // A view this device opened for a caller of its dispatch (a page's reader) is that caller's,
    // on the key the view's link verified: each change it makes is theirs where it keeps the call
    // they signed for the act, and what the app writes of itself their grants decide
    // ([`may_write_as_viewer`]). Its caller is a caller of another device, so the route's own
    // signer cannot be theirs; every other route's caller must be.
    let viewed_for_caller = context.viewer().is_some_and(|viewer| {
        viewer.user_public_key() == caller.user_public_key()
            && viewer.device_public_key() == caller.device_public_key()
    });
    if caller.workspace() != Some(workspace)
        || (!viewed_for_caller
            && (caller.user_public_key() != Some(&device.cert.user_public_key)
                || caller.device_public_key() != Some(&device.device())))
    {
        return Err("the resource write requires the certified caller's own signer".into());
    }
    let person = caller
        .acting()
        .person_id()
        .ok_or("this resource route has no caller-scoped signer for the write")?;
    // What an app's process writes outside an invocation it serves is its own: a timer, a
    // background task or a trigger, with nobody at it, is decided by the app's own grants. Only
    // an invocation delivered to it, or a call its caller signed for the act the write serves (a
    // press in their window), makes a write the invoker's; that someone looks at its window lends
    // it nothing. A view the device opened for a caller still writes no more than that
    // caller may ([`may_write_as_viewer`]). The device's own callers (its shell, a runtime of its
    // own) write for its person, or for the caller the device opened the view for.
    let otherwise = if context.serves_app_process() {
        tilo_actions::Acting::by_app(context.app_id()).in_app(context.app_id())
    } else {
        context.viewer().map_or_else(
            || tilo_actions::Acting::person(person),
            |viewer| viewer.acting().clone(),
        )
    };
    let acting = otherwise.by.clone();
    // The device the write is made on is where a resource it makes live is live.
    let written_on = (
        hex::encode(device.device()),
        device.cert.device_label.clone(),
    );
    // What a view's caller writes outside an invocation: each write's resource type and verb.
    let mut unserved = Vec::new();
    stamp_resource_invoker(
        command,
        &written_on,
        &|stamp| {
            context
                .invoker_of(&stamp.invocation)
                .cloned()
                .or_else(|| signed_by_caller(context, workspace, stamp, press_ran))
        },
        &otherwise,
        person,
        &|kind| reads_by_author_alone(surfaces, context.app_id(), kind),
        &mut unserved,
    )?;
    Ok((Some(acting), unserved))
}

/// The caller whose call `stamp` keeps, signed for this app and the very act the write serves
/// ([`tilo_server_protocol::invocation::verify_act_call`]): on a view the device opened for a
/// caller (a page's reader), that caller, on the key the page's link verified; on any other route,
/// its own certified person, on the device's key, which signs each press they make in a window of
/// the app ([`tilo_server_protocol::invocation::sign_act_now`]). What the app does for either is
/// theirs. That they look at its window lends it nothing: only the call they signed does, and
/// only for the act it names, and only while the press's run is open here (`press_ran`): the
/// call it made ended, and an act kept after it is replayed. Every holder of the change checks
/// the call again.
#[cfg(feature = "apps")]
fn signed_by_caller(
    context: &tilo_broker_core::services::ResourceRequestContext,
    workspace: &str,
    stamp: &tilo_resource_store::Stamp,
    press_ran: &dyn Fn(&tilo_actions::remote::SignedInvocation) -> bool,
) -> Option<tilo_actions::Acting> {
    let call = stamp.signed.as_deref()?;
    if !press_ran(&call.signed) {
        return None;
    }
    let (signer, acting) = if let Some(viewer) = context.viewer() {
        (viewer.device_public_key()?, viewer.acting().clone())
    } else {
        let caller = context.caller();
        (
            caller.device_public_key()?,
            tilo_actions::Acting::person(caller.acting().person_id()?),
        )
    };
    tilo_server_protocol::invocation::verify_act_call(
        call,
        (workspace, context.app_id(), &stamp.invocation),
        signer,
        tilo_clock::unix_now_ns(),
    )
    .is_ok()
    .then_some(acting)
}

/// Whether `app`'s surface makes a `kind` one it declares and only its author reads
/// ([`ReaderRule::Author`](tilo_actions::surface::ReaderRule)): the store keeps such a record in
/// its author's document and refuses one no person made, so the app's own process writes it for
/// the person, never as itself alone.
#[cfg(feature = "apps")]
fn reads_by_author_alone(
    surfaces: &collab_types::app_surface::Surfaces,
    app: &str,
    kind: &str,
) -> bool {
    surfaces.resources_of(app).iter().any(|resource| {
        resource.kind == kind
            && matches!(
                resource.readers.as_ref(),
                Some(tilo_actions::surface::ReaderRule::Author { .. })
            )
    })
}

/// Whether `command` writes a resource of `kind`, itself or in its batch.
#[cfg(feature = "apps")]
fn writes_kind(command: &collab_types::store::wire::Command, kind: &str) -> bool {
    use collab_types::store::wire::Command;
    match command {
        Command::Put { kind: written, .. }
        | Command::Remove { kind: written, .. }
        | Command::Edit { kind: written, .. }
        | Command::Checkpoint { kind: written, .. } => written == kind,
        Command::Batch(commands) => commands.iter().any(|command| writes_kind(command, kind)),
        _ => false,
    }
}

/// The command names the verb and invocation, and the workspace service names who made it:
/// whoever invoked the invocation a write serves, when the workspace service delivered that one
/// to the app or the caller signed it for the act the write serves ([`signed_by_caller`]), and
/// otherwise `otherwise` (the app itself on its own process's route; the device's
/// person, or the caller its view was opened for, on the device's own) for any other write, whose
/// resource type and verb are added to `unserved`. An app's own write may name the person it acts
/// for only on the ruled path of its own actions: a kind its surface declares that only its author
/// reads, for the person the route is certified for; a write naming anyone else, or another app's
/// kind, is refused. `person` is the route's caller; `device` (its key in hex and what it calls
/// itself) is where a resource the write makes live is live.
///
/// # Errors
/// An app's write that names a person other than the one whose session the route is certified
/// for, or on a kind that is not its own author-only one.
#[cfg(feature = "apps")]
fn stamp_resource_invoker(
    command: &mut collab_types::store::wire::Command,
    device: &(String, String),
    served: &dyn Fn(&tilo_resource_store::Stamp) -> Option<tilo_actions::Acting>,
    otherwise: &tilo_actions::Acting,
    person: &str,
    author_read: &dyn Fn(&str) -> bool,
    unserved: &mut Vec<(String, String)>,
) -> Result<(), String> {
    use collab_types::store::wire::Command;
    let (kind, stamp) = match command {
        Command::Put { kind, stamp, .. }
        | Command::Remove { kind, stamp, .. }
        | Command::Edit { kind, stamp, .. }
        | Command::Checkpoint { kind, stamp, .. } => (kind.as_str(), stamp),
        Command::Undo { stamp, .. }
        | Command::UndoMany { stamp, .. }
        | Command::Restore { stamp, .. } => ("", stamp),
        Command::Batch(commands) => {
            for command in commands {
                stamp_resource_invoker(
                    command,
                    device,
                    served,
                    otherwise,
                    person,
                    author_read,
                    unserved,
                )?;
            }
            return Ok(());
        }
        // Every other command writes nothing, and so names no one who made one.
        _ => return Ok(()),
    };
    let serving = served(stamp);
    if serving.is_none()
        && otherwise.by.app().is_some()
        && let Some(named) = stamp.acted_for.as_deref()
        && !(author_read(kind) && named.eq_ignore_ascii_case(person))
    {
        return Err(format!(
            "a write of `{kind}` names `{named}` for the app to act for, which it may not: an \
             app writes for the person whose session it runs in, on a kind of its own that only \
             its author reads"
        ));
    }
    let mut acting = serving.unwrap_or_else(|| {
        unserved.push((kind.to_owned(), stamp.verb.clone()));
        otherwise.clone()
    });
    // An agent works for a person: the person the route's caller is, where its call named none.
    if acting.agent_id().is_some() && acting.acted_for_person().is_none() {
        acting = acting.acting_for(tilo_actions::Acting::person(person));
    }
    if stamp.acted_for.is_none() {
        stamp.acted_for = acting.acted_for_person().map(str::to_owned);
    }
    stamp.invoker = tilo_resource_store::Stamp::by(&acting.by);
    // How an agent acted is recorded, never left to be guessed: handed its session by its
    // person's device, which the device answers for, or under a key of its own, whose call the
    // write must keep.
    if acting.agent_id().is_some() {
        stamp.context.get_or_insert_default().invoker =
            Some(tilo_actions::ActionInvoker::admitted(&acting));
    }
    device.0.clone_into(&mut stamp.device);
    device.1.clone_into(&mut stamp.device_name);
    Ok(())
}

/// Who a caller reads records as: a member as the person they are or act for, and a visitor, who
/// is in no resource's reader set, as nobody ([`may_read`]).
pub fn person_reading(caller: &tilo_actions::remote::Caller) -> String {
    let acting = caller.acting();
    acting
        .by
        .member_id()
        .and_then(tilo_actions::MemberId::person_id)
        .or_else(|| acting.acted_for_person())
        .map(ToString::to_string)
        .unwrap_or_default()
}

/// Refuse the writes `unserved` (each a resource type and the verb the app named it by) that the
/// caller `viewer`, whom the device opened this view of `app` for, may not make: a view runs
/// with its viewer's permissions, never the device's.
#[cfg(feature = "apps")]
fn may_write_as_viewer(
    hosted: &HostedWorkspace,
    viewer: &tilo_actions::remote::Caller,
    app: &str,
    unserved: &[(String, String)],
) -> Result<(), String> {
    caller_may(hosted, viewer, app, unserved)
        .map_err(|verb| format!("the view's caller may not {verb} here: the write was refused"))
}

/// Refuse the writes `unserved` (each a resource type and verb of `app`) that `viewer` may not
/// make in `hosted`'s workspace, as its grants decide: the verb refused.
fn caller_may(
    hosted: &HostedWorkspace,
    viewer: &tilo_actions::remote::Caller,
    app: &str,
    unserved: &[(String, String)],
) -> Result<(), String> {
    if unserved.is_empty() {
        return Ok(());
    }
    let workspace = hosted.workspace();
    let policy = hosted.peer().governance().member_policy()?;
    let access = viewer.access(policy);
    let authority = access.authority();
    let cx = tilo_action_policy::Context::at_time(tilo_clock::wall());
    for (kind, verb) in unserved {
        let mut node = tilo_action_policy::TreePath::workspace(workspace).app(app);
        if !kind.is_empty() {
            node = node.resource(kind.as_str());
        }
        let node = node.action(verb.as_str());
        let decided = authority.decide(&node, tilo_action_types::ActionKind::Undoable, &cx);
        if decided.answer != tilo_action_policy::Answer::Allow {
            return Err(verb.clone());
        }
    }
    Ok(())
}

/// The platform's own verb `command` writes under, when it names one: the admission a verb of
/// that name gives (any field of a declared kind) is the platform's alone, and no app writes
/// under one, whatever action it gave the name to.
#[cfg(feature = "apps")]
fn platform_verb_of(command: &collab_types::store::wire::Command) -> Option<&str> {
    use collab_types::store::wire::Command;
    fn named(stamp: &tilo_resource_store::Stamp) -> Option<&str> {
        tilo_resource_store::PLATFORM_VERBS
            .contains(&stamp.verb.as_str())
            .then_some(stamp.verb.as_str())
    }
    match command {
        Command::Put { stamp, .. }
        | Command::Remove { stamp, .. }
        | Command::Undo { stamp, .. }
        | Command::Edit { stamp, .. }
        | Command::Checkpoint { stamp, .. }
        | Command::Restore { stamp, .. }
        | Command::UndoMany { stamp, .. } => named(stamp),
        Command::Batch(commands) => commands.iter().find_map(platform_verb_of),
        _ => None,
    }
}

/// The person `person`, a member's id, as the key the workspace knows them by.
fn person_bytes(person: &str) -> Option<[u8; 32]> {
    match hex::decode(person) {
        Ok(bytes) => {
            if let Ok(person) = bytes.try_into() {
                Some(person)
            } else {
                tracing::warn!(person, "a member's person id is not 32 bytes");
                None
            }
        }
        Err(error) => {
            tracing::warn!(person, %error, "a member's person id is not hex");
            None
        }
    }
}

/// Whether the author of `stamp`, a change under one of the platform's own verbs or one of the
/// history marks, is the device or person the change belongs to: the change names its invoker
/// (or who it acted for), and that person is the author device's own, or the change carries
/// their signed call. A change under none of those verbs belongs to whoever wrote it.
fn platform_write_belongs(
    stamp: Option<&tilo_resource_store::Stamp>,
    author_person: Option<[u8; 32]>,
) -> bool {
    let Some(stamp) = stamp else {
        return true;
    };
    // The platform's own verbs write any field and content of a declared kind, and the history
    // marks write nothing at all; both are the platform's, and their invoker is their author.
    if !tilo_resource_store::PLATFORM_VERBS.contains(&stamp.verb.as_str())
        && !tilo_resource_store::HISTORY_VERBS.contains(&stamp.verb.as_str())
    {
        return true;
    }
    let acting = stamp.invoked_by().map(tilo_member_types::Acting::from);
    let author = author_person.map(hex::encode);
    let named = author.as_deref().is_some_and(|author| {
        acting
            .as_ref()
            .is_some_and(|acting| acting.people().contains(&author))
            || stamp.acted_for.as_deref() == Some(author)
    });
    if named {
        return true;
    }
    match (acting, stamp.signed.as_deref()) {
        (Some(acting), Some(call)) => {
            tilo_server_protocol::invocation::signs_for(&acting, &call.signed)
        }
        _ => false,
    }
}

/// Whether `proposal`, judged in the batch whose origin's leave is `origin`, may be made: an
/// origin's write is the leave's to admit, and every other write is the caller's own to judge.
fn admits_origin(
    origin: &std::collections::HashMap<String, OriginLeave>,
    proposal: &tilo_resource_store::Proposal<'_>,
) -> Result<(), String> {
    if proposal
        .stamp
        .is_some_and(|stamp| stamp.verb == collab_types::Stamp::ORIGIN_VERB)
    {
        origin.get(proposal.doc).map_or_else(
            || Err("no origin's write of its document was looked for".to_owned()),
            |leave| leave.admits(proposal),
        )
    } else {
        Ok(())
    }
}

/// What a member's write is admitted by ([`HostedWorkspace::receive_changes`]): an origin's change by
/// the origin's leave, and every other change by whether its author may write the document,
/// whether a platform verb's stamp names them, and the grant at its verb and each kind it
/// touches. A refusal names the first of those that failed.
struct WriteAdmission {
    origin: Option<OriginLeave>,
    permitted: Result<(), String>,
    author: [u8; 32],
    author_person: Option<[u8; 32]>,
    /// Whether the author is a backup runner, which alone brings a record back from a backup.
    runner: bool,
    grants: VerbGrants,
}

impl tilo_resource_store::Admit for WriteAdmission {
    fn admit(
        &self,
        proposal: &tilo_resource_store::Proposal<'_>,
    ) -> Result<(), tilo_resource_store::Refusal> {
        use tilo_resource_store::Refusal;
        // What the store read of the change to project it, counted as it hands the projection
        // over: every resource it named for it, and the document it read for a step back.
        #[cfg(test)]
        write_work::admitted();
        #[cfg(test)]
        write_work::projected(proposal.touched.resources.len());
        #[cfg(test)]
        if !matches!(
            &proposal.taken_back,
            tilo_resource_store::TakenBack::Nothing
        ) {
            write_work::taken_back();
        }
        let Some(stamp) = proposal.stamp else {
            return self.permitted.clone().map_err(Refusal::NotPermitted);
        };
        if stamp.verb == collab_types::Stamp::ORIGIN_VERB {
            return self
                .origin
                .as_ref()
                .map_or_else(
                    || Err("no writer of the origin's write was read".to_owned()),
                    |leave| leave.admits(proposal),
                )
                .map_err(Refusal::NotPermitted);
        }
        self.permitted.clone().map_err(Refusal::NotPermitted)?;
        if !platform_write_belongs(Some(stamp), self.author_person) {
            return Err(Refusal::NotPermitted(format!(
                "its `{}` names no person its author's device is, and carries no call of theirs",
                stamp.verb
            )));
        }
        // What a backup brings back is the runner's to write, never a device's own change, and
        // anyone else is refused as a verb they hold no grant of is. A take-back of it names its
        // verb, and is judged as a take-back.
        let restore = collab_types::Stamp::RESTORE_VERB;
        if !self.runner
            && stamp.undoes.is_none()
            && tilo_resource_store::admit::named_verbs(stamp).contains(&restore)
        {
            return Err(Refusal::NotPermitted(format!(
                "the governance this copy holds now lists its author as no backup runner, which \
                 alone writes `{restore}`"
            )));
        }
        for (record, touch) in &proposal.touched.resources {
            if let Some(kind) = touch.kind.as_deref() {
                self.grants
                    .judge(&self.author, stamp, &proposal.taken_back, (kind, record))?;
            }
        }
        Ok(())
    }
}

/// [`admits_origin`] as the store asks it: one batch's origin's leaves.
struct OriginAdmission<'a> {
    origin: &'a std::collections::HashMap<String, OriginLeave>,
}

impl tilo_resource_store::Admit for OriginAdmission<'_> {
    fn admit(
        &self,
        proposal: &tilo_resource_store::Proposal<'_>,
    ) -> Result<(), tilo_resource_store::Refusal> {
        admits_origin(self.origin, proposal).map_err(tilo_resource_store::Refusal::NotPermitted)
    }
}

/// The changes of `changes` that name the origin's write, each with its stamp.
fn origin_stamps(changes: &[AmChange]) -> Vec<(&AmChange, collab_types::Stamp)> {
    changes
        .iter()
        .filter_map(|change| {
            collab_types::Stamp::of(change)
                .filter(|stamp| stamp.verb == collab_types::Stamp::ORIGIN_VERB)
                .map(|stamp| (change, stamp))
        })
        .collect()
}

/// The device a stamp names as the one its change was written on, by its key in hex.
fn device_of(stamp: &collab_types::Stamp) -> Option<[u8; 32]> {
    if stamp.device.len() != 64 {
        return None;
    }
    let mut key = [0_u8; 32];
    hex::decode_to_slice(stamp.device.as_bytes(), &mut key).ok()?;
    Some(key)
}

/// A record as the document holds it: its kind, and the record it is nested in.
struct RecordPlace {
    kind: String,
    parent: Option<String>,
}

/// What every origin's leave of one batch reads: where each record it touches stands, and each
/// record above it, and the outside kind each kind declares. Shared by each document's leave.
struct OriginGround {
    places: std::sync::Arc<std::collections::HashMap<String, RecordPlace>>,
    origins: std::sync::Arc<std::collections::HashMap<String, Option<String>>>,
    /// The services that keep their records in an account (`imap`, `caldav`): a service whose
    /// kinds declare an origin ending `.account`. A service with none (`youtube`, whose client
    /// keeps the workspace's copy with no account) keeps them as its own kinds.
    accounts: std::sync::Arc<std::collections::HashSet<String>>,
}

/// What an origin's write in one document is judged by, read once for the write: the access of
/// every device it may be authored by, where each record it touches stands, and the outside kind
/// each kind declares.
struct OriginLeave {
    writers: std::collections::HashMap<[u8; 32], tilo_action_policy::MemberAccess>,
    /// Where each record the write touches stands, and each record above it, by id: read once for
    /// the batch and shared by each document's leave.
    places: std::sync::Arc<std::collections::HashMap<String, RecordPlace>>,
    origins: std::sync::Arc<std::collections::HashMap<String, Option<String>>>,
    /// The services whose records stand in an account: [`OriginGround::accounts`].
    accounts: std::sync::Arc<std::collections::HashSet<String>>,
    /// This device carried the write for the caller it certified, as a command over its own
    /// route: its stamp names the caller, and the device signed nothing of their own.
    carried: bool,
}

impl OriginLeave {
    /// Whether the origin's write `proposal` is one its writer may make: it names the person it
    /// wrote for, the device it names is one of that person's (or an agent they run), the reader
    /// set includes that person, and every record it touches stands in an origin account's place.
    fn admits(&self, proposal: &tilo_resource_store::Proposal<'_>) -> Result<(), String> {
        let Some(stamp) = proposal.stamp else {
            return Err("the origin's write names no action".to_owned());
        };
        let device = device_of(stamp).unwrap_or(*proposal.author);
        let Some(access) = self.writers.get(&device) else {
            return Err(format!(
                "the device it names, {}, has no access to the workspace here",
                hex::encode(device)
            ));
        };
        // The change names the person it wrote for, or, for an app's own process taking in what
        // its service said, the person whose device holds the sign-in it used.
        let named = stamp
            .invoked_by()
            .and_then(|invoker| invoker.person_id().map(str::to_owned))
            .or_else(|| access.person_id().map(str::to_owned));
        let Some(person) = named else {
            return Err("the origin's write names no person it wrote for".to_owned());
        };
        // The device named wrote for the person, or, on the device that carried a command for
        // the caller it certified, it is that device's own write of what they asked for. That
        // is deliberately as far as this goes: a person's own device, or a device whose policy
        // lets it read a shared account's password, could sign in to that account directly, so
        // writing its data as the origin gives it nothing more. Another member's device is
        // refused.
        let named_person = tilo_member_types::Acting::person(person.as_str());
        if access.invoked_by(&named_person).is_none()
            && !(self.carried && device == *proposal.author)
        {
            return Err(format!(
                "the device it names, {}, does not write for {person}, the person it names",
                hex::encode(device)
            ));
        }
        let Some(key) = person_bytes(&person) else {
            return Err(format!("{person}, the person it names, is no person's key"));
        };
        let Some(readers) = collab_types::Readers::parse(proposal.readers) else {
            return Err(format!(
                "its readers, {}, are no reader set",
                proposal.readers
            ));
        };
        // Every member reads a document written for the workspace; a named set reads it where
        // it names the person, by their key or by a role theirs includes.
        if let Some(named) = readers.named()
            && !named.includes(&key, access.policy.role_of(&person))
        {
            return Err(format!(
                "its readers, {}, leave out {person}, the person it wrote for",
                proposal.readers
            ));
        }
        match proposal
            .touched
            .resources
            .iter()
            .find(|(id, touch)| !self.in_place(id, touch, proposal.touched))
        {
            Some((id, _)) => Err(format!(
                "the record {id} stands in no account of the service it is an origin's of"
            )),
            None => Ok(()),
        }
    }

    /// Whether the record `id` the change `touch` makes stands where its service keeps it: a
    /// service that keeps accounts (`imap`, `caldav`) holds each of its records in one of them,
    /// and a service with none (`youtube`) keeps its own kinds, wherever its client holds them.
    fn in_place(
        &self,
        id: &str,
        touch: &collab_types::touch::Touch,
        touched: &collab_types::touch::Touched,
    ) -> bool {
        let mut kind = self
            .places
            .get(id)
            .map(|place| place.kind.clone())
            .or_else(|| touch.kind.clone());
        let mut parent = self
            .places
            .get(id)
            .map_or_else(|| touch.parent.clone(), |place| place.parent.clone());
        // The service the record is an origin's of is its kind's: a kind an origin keeps names
        // it in the first segment of its origin (`imap.message` is `imap`'s).
        let Some(service) = kind
            .as_deref()
            .and_then(|kind| self.origins.get(kind))
            .and_then(Option::as_deref)
            .map(service_of)
        else {
            return false;
        };
        // A service with no account of its own is its kinds' own: what it keeps is the record
        // itself, with no account to stand in.
        if !self.accounts.contains(service) {
            return true;
        }
        for _ in 0..64 {
            if let Some(kind) = &kind
                && let Some(origin) = self.origins.get(kind).and_then(Option::as_deref)
                && origin.ends_with(".account")
                && service_of(origin) == service
            {
                return true;
            }
            let Some(next) = parent else {
                return false;
            };
            let made = touched.resources.get(&next);
            kind = self
                .places
                .get(&next)
                .map(|place| place.kind.clone())
                .or_else(|| made.and_then(|touch| touch.kind.clone()));
            parent = self.places.get(&next).map_or_else(
                || made.and_then(|touch| touch.parent.clone()),
                |place| place.parent.clone(),
            );
        }
        false
    }
}

/// The outside service an origin names: `imap` for `imap.message`, `youtube` for
/// `youtube.video`.
fn service_of(origin: &str) -> &str {
    origin.split('.').next().unwrap_or(origin)
}

/// The services that keep their records in an account: those whose kinds declare an origin
/// ending `.account`.
fn account_services(
    origins: &std::collections::HashMap<String, Option<String>>,
) -> std::collections::HashSet<String> {
    origins
        .values()
        .flatten()
        .filter(|origin| origin.ends_with(".account"))
        .map(|origin| service_of(origin).to_owned())
        .collect()
}

/// The kind each type declares as the outside service it is kept in step with, by kind.
fn declared_origins(store: &Store) -> std::collections::HashMap<String, Option<String>> {
    store
        .schema()
        .types
        .iter()
        .map(|ty| (ty.name.clone(), ty.origin.clone()))
        .collect()
}

/// The place of the record `id`, whichever document holds it: its kind and the record it is
/// nested in.
fn indexed_place(store: &Store, id: &str) -> Option<RecordPlace> {
    let kind = store.index().kind_anywhere(id)?;
    let parent = store
        .index()
        .get(&kind, id)
        .and_then(|row| row.parent.clone());
    Some(RecordPlace { kind, parent })
}

/// Every record's place, from the index alone: what an origin's leave reads where a change cannot
/// be read against the document that holds it.
fn all_places(store: &Store) -> std::collections::HashMap<String, RecordPlace> {
    let docs: Vec<String> = store.index().documents().map(str::to_owned).collect();
    let mut places = std::collections::HashMap::new();
    for doc in docs {
        for (kind, id) in store.index().held(&doc) {
            let parent = store
                .index()
                .get(kind, id)
                .and_then(|row| row.parent.clone());
            places.insert(
                id.to_owned(),
                RecordPlace {
                    kind: kind.to_owned(),
                    parent,
                },
            );
        }
    }
    places
}

/// [`indexed_place`] and each record above it, by id: the chain an origin's write of `id` of
/// `kind` stands in.
#[cfg(any(feature = "apps", feature = "agents"))]
fn chain_places(
    store: &Store,
    places: &mut std::collections::HashMap<String, RecordPlace>,
    kind: &str,
    id: &str,
) {
    let mut next = Some((kind.to_owned(), id.to_owned()));
    for _ in 0..64 {
        let Some((kind, id)) = next else {
            break;
        };
        if places.contains_key(&id) {
            break;
        }
        let parent = store
            .index()
            .get(&kind, &id)
            .and_then(|row| row.parent.clone());
        places.insert(
            id.clone(),
            RecordPlace {
                kind,
                parent: parent.clone(),
            },
        );
        next = parent.and_then(|parent| {
            store
                .index()
                .kind_anywhere(&parent)
                .map(|kind| (kind, parent))
        });
    }
}

/// Where each record the `changes` of a document touch stands, and every record above it, by id:
/// read once for an origin's leave. A record's parent is not kept in the document that holds the
/// record (a document is named by the parent its records share), so the chain an origin's record
/// stands in crosses documents, and only the index knows all of it.
fn origin_places<'a>(
    store: &Store,
    changes: impl IntoIterator<Item = (&'a str, &'a AmChange)>,
) -> std::collections::HashMap<String, RecordPlace> {
    // What each record a change touches becomes, by id: its kind and its parent as the change
    // leaves them. A change that only edits or removes one touches its place as the index holds
    // it.
    let mut seeds: std::collections::HashMap<String, (Option<String>, Option<String>)> =
        std::collections::HashMap::new();
    // A document the store does not hold yet, as the changes make it.
    let mut made: std::collections::HashMap<&str, Automerge> = std::collections::HashMap::new();
    for (doc_id, change) in changes {
        let touched = if let Some(doc) = store.document(doc_id) {
            collab_types::touch::touched(doc, doc_id, change)
        } else {
            let doc = made.entry(doc_id).or_default();
            let touched = collab_types::touch::touched(doc, doc_id, change);
            if doc.apply_changes([change.clone()]).is_err() {
                return all_places(store);
            }
            touched
        };
        let Some((touched, _)) = touched else {
            // A change the store cannot read against what it holds: read every place from the
            // index rather than judge a record as standing nowhere.
            return all_places(store);
        };
        for (id, touch) in touched.resources {
            let kind = touch
                .kind
                .clone()
                .or_else(|| store.index().kind_anywhere(&id));
            let parent = if touch.placed {
                touch.parent.clone()
            } else {
                touch.parent.clone().or_else(|| {
                    kind.as_deref()
                        .and_then(|kind| store.index().get(kind, &id))
                        .and_then(|row| row.parent.clone())
                })
            };
            seeds.entry(id).or_insert((kind, parent));
        }
    }
    let mut places = std::collections::HashMap::new();
    let ids: Vec<String> = seeds.keys().cloned().collect();
    for id in ids {
        let mut next = Some(id);
        for _ in 0..64 {
            let Some(id) = next else {
                break;
            };
            if places.contains_key(&id) {
                break;
            }
            // A record the batch makes is placed by the change that makes it; one it only
            // touches, or a record above either, by the index.
            let (kind, parent) = match seeds.get(&id) {
                Some((kind, parent)) => (kind.clone(), parent.clone()),
                None => match indexed_place(store, &id) {
                    Some(place) => (Some(place.kind), place.parent),
                    None => break,
                },
            };
            let Some(kind) = kind else {
                break;
            };
            places.insert(
                id.clone(),
                RecordPlace {
                    kind,
                    parent: parent.clone(),
                },
            );
            next = parent;
        }
    }
    places
}

/// The local person, when reading on their own device. The same person's agent
/// and other certified devices hold no such authority.
#[derive(Clone, Copy, Default)]
pub(super) struct DeviceReader(Option<[u8; 32]>);

impl Workspaces {
    /// The service's own reads, never a caller asking it to act on their behalf.
    pub(super) fn service_reader(&self) -> DeviceReader {
        DeviceReader(Some(self.device_person()))
    }

    pub(super) fn device_reader(&self, caller: &tilo_actions::remote::Caller) -> DeviceReader {
        if !caller.acting().is_person()
            || !caller.acting().acted_for.is_empty()
            || caller.acting().agent_session.is_some()
            || caller.is_session_delegated()
            || caller.is_from_another_device()
            || caller.forwarder().is_some()
            || caller.key().is_some()
        {
            return DeviceReader::default();
        }
        let device = self.signing_device();
        let person = device.cert.user_public_key;
        let here = caller.device_public_key() == Some(&device.device())
            && caller.user_public_key() == Some(&person)
            && caller.acting().person_id().and_then(person_bytes) == Some(person);
        DeviceReader(here.then_some(person))
    }

    /// A raw address may name a record by id or the store document holding
    /// its fields or content. A device-only document must have a known owner.
    pub(super) fn device_permits(
        &self,
        caller: &tilo_actions::remote::Caller,
        address: &tilo_actions::remote::ResourceAddress,
    ) -> bool {
        let record = &address.record;
        let Some(reading) = self.inner.readings.held(&address.workspace) else {
            return !collab_types::stays_on_device(record);
        };
        let index = reading.store.index();
        if collab_types::is_store_document(record) {
            return !collab_types::stays_on_device(record)
                || self.device_reader(caller).permits_document(&index, record);
        }
        let Some(kind) = record_changes::kind_in(
            &self.inner.host.surfaces,
            &index,
            &address.app,
            None,
            record,
        ) else {
            return true;
        };
        self.device_reader(caller)
            .permits_record(&index, &kind, record)
    }
}

impl DeviceReader {
    pub(super) fn permits_document(self, index: &tilo_resource_store::Index, doc: &str) -> bool {
        !collab_types::stays_on_device(doc)
            || index.readers(doc).is_some_and(|readers| {
                readers.starts_with(collab_types::DEVICE_READERS) && self.permits(readers)
            })
    }

    pub(super) fn permits_record(
        self,
        index: &tilo_resource_store::Index,
        kind: &str,
        id: &str,
    ) -> bool {
        index
            .readable_get(kind, id, &|readers| self.permits(readers))
            .is_some()
    }

    /// Apply only the device restriction. Workspace policy and the rest of the
    /// reader set are decided as before, including when the caller acts for a person.
    pub(super) fn permits(self, readers: &str) -> bool {
        !readers.starts_with(collab_types::DEVICE_READERS)
            || matches!(collab_types::Readers::parse(readers),
                Some(collab_types::Readers::Device(person)) if self.0 == Some(person))
    }
}

/// Whether the reader set `readers` names `reader` ([`tilo_resource_store::wire::reads_as`]).
fn may_read(reader: &str, device: DeviceReader) -> impl Fn(&str) -> bool + '_ {
    move |readers| device.permits(readers) && tilo_resource_store::wire::reads_as(reader)(readers)
}

/// Whether `reader`, the person this service reads as, reads what the reader set `readers` names,
/// as `reading`'s governance has the workspace now: one of its people, or a member whose role
/// includes the set's ([`collab_types::NamedReaders::includes`]). A set naming a role is read by
/// its holders, never by who held it when the record was written.
pub(super) fn may_read_in(
    reading: &super::readings::Reading,
    reader: &str,
    device: DeviceReader,
) -> impl Fn(&str) -> bool + Send + use<> {
    let peer = reading.replica.read(tilo_peer_state::StatePeer::clone);
    let person = person_bytes(reader);
    let now = tilo_clock::wall();
    move |readers| {
        let (Some(person), Some(set)) = (person, collab_types::Readers::parse(readers)) else {
            return false;
        };
        match set {
            collab_types::Readers::EveryMember => true,
            collab_types::Readers::Device(owner) => device.0 == Some(owner) && person == owner,
            set => set
                .named()
                .is_some_and(|named| peer.governance().reads_named(&named, &person, now)),
        }
    }
}

/// Whether `answer` says the store holds no such resource, knows of none by that id, or lists
/// none of a kind: the answers an app takes for the workspace holding none, and makes one on (a
/// root, or the seed of a development session).
fn says_none(answer: &collab_types::store::wire::Reply) -> bool {
    use collab_types::store::wire::Reply;
    match answer {
        Reply::Resource(None) | Reply::Kind(None) | Reply::Count(0) => true,
        Reply::Page(page) => page.resources.is_empty() && page.next.is_none(),
        _ => false,
    }
}

#[cfg(any(feature = "apps", feature = "agents"))]
mod app_records;
mod offering;
mod record_changes;
#[cfg(all(feature = "apps", target_os = "linux"))]
mod retained_page;
pub(super) use record_changes::NOT_HELD_YET;
#[cfg(test)]
pub(super) use record_changes::kept_on;
#[cfg(test)]
pub(super) use record_changes::write_work;
#[cfg(all(feature = "apps", target_os = "linux"))]
pub use retained_page::{PAGE_MEMORY_BYTES, PageWindow, RetainedPage};
mod verb_grants;

/// What a write held for its app's surface waits for: the surface it names, the one the
/// workspace runs, the one this device runs the app with, and whether it holds the named one.
fn surface_standing(app: &str, hashes: [Option<[u8; 32]>; 3], kept: bool) -> String {
    let [named, running, known] = hashes;
    let hex = |hash: Option<[u8; 32]>| hash.map_or_else(|| "none".to_owned(), hex::encode);
    format!(
        "the write of {app} names surface {}, the workspace runs {}, this device runs {app} with {} and holds the named surface: {}",
        hex(named),
        hex(running),
        hex(known),
        if kept { "yes" } else { "no" }
    )
}

/// The records `command` makes ([`tilo_actions::CREATE_ACTION`]): each one's kind, id and
/// readers.
#[cfg(any(feature = "apps", feature = "agents"))]
fn makings(command: &collab_types::store::wire::Command) -> Vec<(String, String, String)> {
    use collab_types::store::wire::Command;
    match command {
        Command::Put {
            kind,
            id,
            resource,
            stamp,
        } if stamp.verb == tilo_actions::CREATE_ACTION => {
            vec![(kind.clone(), id.clone(), resource.readers.clone())]
        }
        Command::Batch(steps) => steps.iter().flat_map(makings).collect(),
        _ => Vec::new(),
    }
}

/// `command` without the makings of the records in `made`, which the workspace has already: each
/// put that makes one, and every other step of the same invocation on the same record, which
/// fills what the making starts it with. `None` when nothing is left.
#[cfg(any(feature = "apps", feature = "agents"))]
fn made_already(
    command: collab_types::store::wire::Command,
    made: &[(String, String)],
) -> Option<collab_types::store::wire::Command> {
    use collab_types::store::wire::Command;
    if made.is_empty() {
        return Some(command);
    }
    let makes = |step: &Command| match step {
        Command::Put {
            kind, id, stamp, ..
        } if stamp.verb == tilo_actions::CREATE_ACTION => made
            .iter()
            .any(|(k, i)| k == kind && i == id)
            .then(|| (kind.clone(), id.clone(), stamp.invocation.clone())),
        _ => None,
    };
    let skipped: Vec<(String, String, String)> = match &command {
        Command::Batch(steps) => steps.iter().filter_map(makes).collect(),
        single => makes(single).into_iter().collect(),
    };
    for (kind, id, invocation) in &skipped {
        tracing::debug!(
            kind,
            id,
            invocation,
            "a record the workspace has already is not made again"
        );
    }
    let skips = |step: &Command| match step {
        Command::Put {
            kind, id, stamp, ..
        }
        | Command::Edit {
            kind, id, stamp, ..
        } => skipped
            .iter()
            .any(|(k, i, invocation)| k == kind && i == id && invocation == &stamp.invocation),
        _ => false,
    };
    match command {
        Command::Batch(steps) => {
            let kept: Vec<Command> = steps.into_iter().filter(|step| !skips(step)).collect();
            (!kept.is_empty()).then_some(Command::Batch(kept))
        }
        single => (!skips(&single)).then_some(single),
    }
}

// The tests write and read a device's resources through the store (`apps`) and
// the members around it (`agents`, for the device the sealed fixtures make).
#[cfg(all(test, feature = "apps", feature = "agents"))]
mod tests;

#[cfg(all(test, any(feature = "apps", feature = "agents")))]
mod history_kind_tests {
    use super::{HistoryMove, Store, UNIDENTIFIED};
    use collab_types::store::{Cell, Resource, wire::Command};
    use std::collections::{BTreeMap, BTreeSet};
    use tilo_resource_store::{Stamp, wire};

    fn call(verb: &str, invocation: &str) -> Stamp {
        Stamp {
            invoker: "09".repeat(32),
            verb: verb.to_owned(),
            invocation: invocation.to_owned(),
            ..Stamp::default()
        }
    }

    fn note(title: &str, topic: &str) -> Resource {
        Resource {
            parent: Some("notebook".to_owned()),
            readers: "*".to_owned(),
            order: None,
            fields: BTreeMap::from([
                ("title".to_owned(), Cell::One(title.into())),
                ("topic".to_owned(), Cell::One(topic.into())),
            ]),
            read: None,
        }
    }

    #[test]
    fn undo_posts_identifies_only_the_removed_rows_and_keeps_private_changes_apart() {
        let mut store = Store::new("5d2e7c1a-9b3f-4e8d-a6c4-1f0b2e3d4c5a");
        for (id, step) in [
            ("other-a", "a"),
            ("other-b", "b"),
            ("first", "one"),
            ("second", "two"),
        ] {
            store
                .put("Message", id, note(id, ""), &call("send", step))
                .unwrap();
        }
        let mut draft = note("Private", "");
        draft.readers = "09".repeat(32);
        store
            .put("Draft", "draft", draft.clone(), &call("start", "start"))
            .unwrap();
        draft.fields.insert("title".into(), Cell::One("".into()));
        store
            .put("Draft", "draft", draft, &call("clear", "two"))
            .unwrap();
        let command = Command::UndoMany {
            invocations: vec!["two".into(), "one".into()],
            stamp: call("$undo", "back"),
        };
        let history = HistoryMove::of(&command).unwrap();
        let writes = wire::draft(&mut store, command).unwrap();
        let (posts, private): (Vec<_>, Vec<_>) =
            writes.iter().cloned().partition(|w| w.readers == "*");
        assert_eq!(posts.len(), 2);
        assert_eq!(private.len(), 1);
        assert_eq!(private[0].readers, "09".repeat(32));
        assert_eq!(history.kinds(&mut store, &writes), Err(UNIDENTIFIED));
        for (batch, kind) in [(&posts, "Message"), (&private, "Draft")] {
            let expected = batch
                .iter()
                .map(|w| (w.change.hash().0, BTreeSet::from([kind.to_owned()])))
                .collect();
            assert_eq!(history.kinds(&mut store, batch), Ok(expected));
        }
        let held = store.document(&posts[0].doc).unwrap();
        let mut removed = BTreeSet::new();
        assert!(!super::identified_rows(
            held,
            &posts[0],
            None,
            "a",
            &mut removed
        ));
        assert!(super::identified_rows(
            held,
            &posts[0],
            None,
            "two",
            &mut removed
        ));
        assert!(!super::identified_rows(
            held,
            &posts[0],
            None,
            "two",
            &mut removed
        ));
        let mut reversed = posts.clone();
        reversed.reverse();
        assert_eq!(history.kinds(&mut store, &reversed), Err(UNIDENTIFIED));
        for id in ["other-a", "other-b", "first", "second"] {
            assert!(store.get("Message", id, &|r| r == "*").is_some());
        }
        assert!(store.get("Draft", "draft", &|r| r == "*").is_none());
    }

    #[test]
    fn history_kinds_require_the_exact_draft_and_held_predecessor() {
        let mut store = Store::new("5d2e7c1a-9b3f-4e8d-a6c4-1f0b2e3d4c5a");
        for (verb, step, title, topic) in [
            ("make", "start", "Walk", ""),
            ("retitle", "one", "Bay", ""),
            ("tag", "two", "Bay", "Hiking"),
        ] {
            store
                .put("Note", "lantern", note(title, topic), &call(verb, step))
                .unwrap();
        }
        let command = Command::UndoMany {
            invocations: vec!["two".into(), "one".into()],
            stamp: call("$undo", "back"),
        };
        let history = HistoryMove::of(&command).unwrap();
        let writes = wire::draft(&mut store, command).unwrap();
        let [first, second] = writes.as_slice() else {
            panic!("each invocation has one inverse");
        };
        let doc = &first.doc;
        let before = store.document(doc).unwrap().save();
        let index = store.snapshot(doc).unwrap();
        assert!(store.written_kinds(second).is_empty());
        let expected = writes
            .iter()
            .map(|w| (w.change.hash().0, BTreeSet::from(["Note".to_owned()])))
            .collect();
        assert_eq!(history.kinds(&mut store, &writes), Ok(expected));
        let refused = |history: &HistoryMove, store: &mut Store, batch: &[_]| {
            assert_eq!(history.kinds(store, batch), Err(UNIDENTIFIED));
        };
        let wrong = tilo_actions::ActionResource {
            id: "lantern".into(),
            kind: "Tag".into(),
            label: String::new(),
        };
        let held = store.document(doc).unwrap();
        assert!(!super::identified_rows(
            held,
            second,
            Some(&wrong),
            "one",
            &mut BTreeSet::new()
        ));
        assert!(!super::identified_rows(
            &automerge::Automerge::new(),
            second,
            None,
            "one",
            &mut BTreeSet::new()
        ));
        let mut other = writes.clone();
        other[1].readers = "other".into();
        refused(&history, &mut store, &other);
        other[1] = second.clone();
        other[1].doc = "*/elsewhere#0".into();
        refused(&history, &mut store, &other);
        refused(&history, &mut store, &[second.clone(), first.clone()]);
        refused(&history, &mut store, &[first.clone(), first.clone()]);
        for mut stamp in [call("$undo", "back"), call("$undo", "elsewhere")] {
            if stamp.invocation == "back" {
                stamp.invoker = "10".repeat(32);
            }
            let other = HistoryMove::of(&Command::UndoMany {
                invocations: history.steps.clone(),
                stamp,
            })
            .unwrap();
            refused(&other, &mut store, &writes);
        }
        assert_eq!(store.document(doc).unwrap().save(), before);
        assert_eq!(store.snapshot(doc).unwrap(), index);
        store
            .put(
                "Note",
                "lantern",
                note("Later", "Hiking"),
                &call("retitle", "three"),
            )
            .unwrap();
        let later = store.document(doc).unwrap().save();
        let index = store.snapshot(doc).unwrap();
        refused(&history, &mut store, &writes);
        assert_eq!(store.document(doc).unwrap().save(), later);
        assert_eq!(store.snapshot(doc).unwrap(), index);
    }
}

// The origin's write is the platform's own, and no app action makes it: a test of who may
// author one, and where, without a workspace's whole governance around it.
#[cfg(test)]
mod origin_tests {
    use std::collections::BTreeMap;

    use collab_types::touch::{Touch, Touched};
    use tilo_action_policy::{MemberAccess, WorkspacePolicy};
    use tilo_resource_store::{Proposal, Stamp};

    use super::{OriginLeave, RecordPlace, person_bytes, platform_write_belongs};

    const PERSON: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const DEVICE: [u8; 32] = [1; 32];
    const OTHER_DEVICE: [u8; 32] = [2; 32];
    const ACCOUNT: &str = "imap.account";
    const MESSAGE: &str = "imap.message";

    fn leave(writer: &str) -> OriginLeave {
        let policy = WorkspacePolicy::new("workspace", PERSON);
        let access = MemberAccess::person(policy, writer);
        let mut records = std::collections::HashMap::new();
        records.insert(
            "account".to_owned(),
            RecordPlace {
                kind: "tl.mail.Account".to_owned(),
                parent: Some("mail".to_owned()),
            },
        );
        records.insert(
            "message".to_owned(),
            RecordPlace {
                kind: "tl.mail.Message".to_owned(),
                parent: Some("account".to_owned()),
            },
        );
        records.insert(
            "top".to_owned(),
            RecordPlace {
                kind: "tl.mail.Message".to_owned(),
                parent: None,
            },
        );
        OriginLeave {
            writers: std::collections::HashMap::from([(DEVICE, access)]),
            places: std::sync::Arc::new(records),
            origins: std::sync::Arc::new(std::collections::HashMap::from([
                ("tl.mail.Account".to_owned(), Some(ACCOUNT.to_owned())),
                ("tl.mail.Message".to_owned(), Some(MESSAGE.to_owned())),
                ("tl.mail.Mail".to_owned(), None),
            ])),
            accounts: std::sync::Arc::new(std::collections::HashSet::from(["imap".to_owned()])),
            carried: false,
        }
    }

    /// A change touching `id` of `kind`, nested in `parent`.
    fn record(kind: &str, id: &str, parent: Option<&str>) -> Touched {
        Touched {
            resources: BTreeMap::from([(
                id.to_owned(),
                Touch {
                    kind: Some(kind.to_owned()),
                    parent: parent.map(str::to_owned),
                    ..Touch::default()
                },
            )]),
            readers: Some(collab_types::EVERY_MEMBER.to_owned()),
        }
    }

    fn touched(id: &str, parent: Option<&str>) -> Touched {
        Touched {
            resources: BTreeMap::from([(
                id.to_owned(),
                Touch {
                    kind: Some("tl.mail.Message".to_owned()),
                    parent: parent.map(str::to_owned),
                    ..Touch::default()
                },
            )]),
            readers: Some(collab_types::EVERY_MEMBER.to_owned()),
        }
    }

    fn stamp(invoker: &str, device: [u8; 32]) -> Stamp {
        Stamp {
            invoked: String::new(),
            verb: collab_types::Stamp::ORIGIN_VERB.to_owned(),
            invoker: invoker.to_owned(),
            device: hex::encode(device),
            ..Stamp::default()
        }
    }

    fn admits(leave: &OriginLeave, stamp: &Stamp, touched: &Touched, readers: &str) -> bool {
        refusal(leave, stamp, touched, readers).is_none()
    }

    /// Why `leave` refuses the write, or `None` when it admits it.
    fn refusal(
        leave: &OriginLeave,
        stamp: &Stamp,
        touched: &Touched,
        readers: &str,
    ) -> Option<String> {
        leave
            .admits(&Proposal {
                doc: "*/tl.mail#0",
                readers,
                author: &DEVICE,
                stamp: Some(stamp),
                touched,
                taken_back: tilo_resource_store::TakenBack::Nothing,
            })
            .err()
    }

    #[test]
    fn a_device_writes_the_origin_only_for_its_own_person() {
        let here = leave(PERSON);
        // The person's own device, writing in an account's place, is admitted.
        let own = stamp(PERSON, DEVICE);
        assert!(admits(
            &here,
            &own,
            &touched("message", Some("account")),
            "*"
        ));
        // A change naming another person than the device's is refused, though the document is
        // the same: a member's device writes for nobody else.
        let other = stamp(OTHER, DEVICE);
        assert!(!admits(
            &here,
            &other,
            &touched("message", Some("account")),
            "*"
        ));
        // Nor does another device stand in for this one.
        let elsewhere = stamp(PERSON, OTHER_DEVICE);
        assert!(!admits(
            &here,
            &elsewhere,
            &touched("message", Some("account")),
            "*"
        ));
    }

    #[test]
    fn the_device_that_carried_a_call_admits_it_for_the_caller_it_certified() {
        // A member's command on the workspace's host: the stamp names the person who asked, and
        // the host's own device wrote it. Another holder receiving the same write as that
        // member's own requires their device to stand for them.
        let mut host = leave(PERSON);
        host.carried = true;
        let carried = stamp(OTHER, DEVICE);
        assert!(admits(
            &host,
            &carried,
            &touched("message", Some("account")),
            "*"
        ));
        let remote = leave(PERSON);
        assert!(!admits(
            &remote,
            &carried,
            &touched("message", Some("account")),
            "*"
        ));
    }

    #[test]
    fn a_history_mark_belongs_to_the_person_it_names() {
        // checkpoint, describe and link write nothing, so no kind grant judges them: the mark
        // belongs to the person its stamp names, as a platform verb's write does.
        for verb in ["checkpoint", "describe", "link"] {
            let mut mark = stamp(PERSON, DEVICE);
            mark.verb = verb.to_owned();
            assert!(
                platform_write_belongs(Some(&mark), person_bytes(PERSON)),
                "`{verb}` is its author's own"
            );
            assert!(
                !platform_write_belongs(Some(&mark), person_bytes(OTHER)),
                "`{verb}` naming another person is refused"
            );
            let mut unnamed = mark.clone();
            unnamed.invoker.clear();
            assert!(
                !platform_write_belongs(Some(&unnamed), person_bytes(PERSON)),
                "a `{verb}` naming nobody is refused"
            );
        }
    }

    #[test]
    fn the_origin_writes_only_inside_an_accounts_place_and_to_its_readers() {
        let here = leave(PERSON);
        let own = stamp(PERSON, DEVICE);
        // A record at the top of the workspace stands in no account's place.
        assert!(!admits(&here, &own, &touched("top", None), "*"));
        // Neither does one whose parent the document does not hold.
        assert!(!admits(&here, &own, &touched("fresh", Some("gone")), "*"));
        // A reader set that leaves the person out is no reader set of theirs.
        let only_other = hex::encode([9_u8; 32]);
        assert!(!admits(
            &here,
            &own,
            &touched("message", Some("account")),
            &only_other
        ));
        // The account's own record is in its place.
        let mut account = touched("account", Some("mail"));
        account.resources.get_mut("account").unwrap().kind = Some("tl.mail.Account".to_owned());
        assert!(admits(&here, &own, &account, "*"));
    }

    /// An origin's refused write says which check refused it, as the holder logs it.
    #[test]
    fn an_origin_refusal_names_the_check_that_failed() {
        let here = leave(PERSON);
        let in_account = touched("message", Some("account"));
        let only_other = hex::encode([9_u8; 32]);
        let rows = [
            (stamp(OTHER, DEVICE), &in_account, "*", "does not write for"),
            (
                stamp(PERSON, OTHER_DEVICE),
                &in_account,
                "*",
                "has no access to the workspace here",
            ),
            (
                stamp(PERSON, DEVICE),
                &touched("top", None),
                "*",
                "the record top stands in no account",
            ),
            (
                stamp(PERSON, DEVICE),
                &in_account,
                only_other.as_str(),
                "leave out",
            ),
        ];
        for (stamp, touched, readers, why) in rows {
            let refused = refusal(&here, &stamp, touched, readers).unwrap_or_default();
            assert!(refused.contains(why), "{why:?} is not in {refused:?}");
        }
    }

    #[test]
    fn a_service_with_no_account_keeps_its_own_kinds() {
        // YouTube keeps no account: the client holds the workspace's copy, so the service's
        // records stand as its own kinds, wherever the client holds them.
        let mut youtube = leave(PERSON);
        youtube.places = std::sync::Arc::new(std::collections::HashMap::from([
            (
                "root".to_owned(),
                RecordPlace {
                    kind: "tl.tube.Root".to_owned(),
                    parent: None,
                },
            ),
            (
                "video".to_owned(),
                RecordPlace {
                    kind: "tl.tube.Video".to_owned(),
                    parent: Some("root".to_owned()),
                },
            ),
            (
                "loose".to_owned(),
                RecordPlace {
                    kind: "tl.tube.Video".to_owned(),
                    parent: None,
                },
            ),
        ]));
        youtube.origins = std::sync::Arc::new(std::collections::HashMap::from([
            ("tl.tube.Root".to_owned(), Some("youtube.client".to_owned())),
            ("tl.tube.Video".to_owned(), Some("youtube.video".to_owned())),
        ]));
        youtube.accounts = std::sync::Arc::new(std::collections::HashSet::new());
        let own = stamp(PERSON, DEVICE);
        assert!(admits(
            &youtube,
            &own,
            &record("tl.tube.Video", "video", Some("root")),
            "*"
        ));
        assert!(
            admits(&youtube, &own, &record("tl.tube.Video", "loose", None), "*"),
            "a service with no account keeps its kinds wherever its client holds them"
        );
        // What the service says of its own connection is its own record too.
        assert!(admits(
            &youtube,
            &own,
            &record("tl.tube.Root", "root", None),
            "*"
        ));
        // A kind no service keeps is no record of the service's.
        let no_origin = record("tl.tube.Reply", "reply", Some("root"));
        assert!(
            !admits(&youtube, &own, &no_origin, "*"),
            "a kind no origin keeps"
        );
    }

    #[test]
    fn another_services_account_is_no_place_for_a_record() {
        // A service that keeps accounts stands its records in its own: a calendar account is no
        // place for a mail message.
        let mut crossed = leave(PERSON);
        crossed.origins = std::sync::Arc::new(std::collections::HashMap::from([
            (
                "tl.mail.Account".to_owned(),
                Some("caldav.account".to_owned()),
            ),
            ("tl.mail.Message".to_owned(), Some(MESSAGE.to_owned())),
        ]));
        crossed.accounts = std::sync::Arc::new(std::collections::HashSet::from([
            "imap".to_owned(),
            "caldav".to_owned(),
        ]));
        let own = stamp(PERSON, DEVICE);
        assert!(!admits(
            &crossed,
            &own,
            &record("tl.mail.Message", "message", Some("account")),
            "*"
        ));
    }

    #[test]
    fn a_change_naming_no_person_is_its_devices_and_an_unknown_device_is_refused() {
        let here = leave(PERSON);
        // A change naming no person is the person of the device it names.
        let no_person = Stamp {
            verb: collab_types::Stamp::ORIGIN_VERB.to_owned(),
            device: hex::encode(DEVICE),
            ..Stamp::default()
        };
        assert!(admits(
            &here,
            &no_person,
            &touched("message", Some("account")),
            "*"
        ));
        // A device the workspace does not know writes nothing.
        let no_device = stamp(PERSON, [3; 32]);
        assert!(!admits(
            &here,
            &no_device,
            &touched("message", Some("account")),
            "*"
        ));
    }
}
