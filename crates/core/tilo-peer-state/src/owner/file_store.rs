//! The record as an index and one snapshot per workspace, kept as [`Journaled`] keeps a record,
//! on a [`Backend`]: a directory on this device's disk ([`FsBackend`]), or the files a page keeps
//! in its database. The caller holds exclusive access to the directory. A host that keeps state of
//! its own derived from the record (its workspaces of the workspaces) follows each publication
//! through a [`FileHost`].
//!
//! A publication writes what it changed, never the record whole, so a device holding many
//! workspaces pays for the one it touched, and a workspace for the change: an entry appended to its
//! snapshot's journal, or a snapshot written again with the chunks of its replica that changed. The
//! index is the commit point of a change, and a file the index does not name is not the record's:
//! a publication that stopped before it leaves the record as it was, and the next open lets the
//! files it left go.
//!
//! Each part is a file in the directory the record's parts are kept in, named by
//! [`journaled::file_of`], so a record's files never share the name of the file the host keeps
//! them beside.
#[cfg(not(target_arch = "wasm32"))]
use crate::owner::HistoryContent;
use crate::owner::journaled::{Journaled, Parts};
use crate::owner::{Change, DeviceWorkspaces, NativeAuthorityStorage, Store};
use crate::store::Backend;
#[cfg(not(target_arch = "wasm32"))]
use crate::store::FsBackend;
use parking_lot::{Mutex, RwLock};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tilo_desktop_model::WorkspaceId;

/// The file a host whose own state is the file `state` keeps its owner's record in, beside it
/// (`state.json` keeps it in `state.owner.json`).
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn owner_file_of(state: &Path) -> PathBuf {
    state.with_extension("owner.json")
}

/// What a host that keeps state derived from the record does around each publication of it.
pub trait FileHost: std::any::Any + Send + Sync {
    /// Whether the host's shell holds `workspace`.
    fn shows(&self, _workspace: WorkspaceId) -> bool {
        false
    }
    /// Run `write`, which makes `next` durable and installs it, with whatever the host keeps
    /// beside the record: it may refuse the publication before calling `write`, and follows
    /// `change` once `write` succeeded. Nothing is installed when `write` is not called or fails.
    ///
    /// # Errors
    /// The publication is refused, or `write` failed.
    fn publish(
        &self,
        next: &NativeAuthorityStorage,
        change: Change,
        write: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        let _ = (next, change);
        write()
    }
}

/// A host that keeps nothing beside the record.
pub(crate) struct NoHost;
impl FileHost for NoHost {}

/// The directory beside the record file that holds the record: its index and one file per
/// workspace.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn parts_of(path: &Path) -> PathBuf {
    path.with_extension("workspaces")
}

/// The record's index, in the directory beside the record file.
#[cfg(test)]
pub(crate) fn index_of(parts: &std::path::Path) -> PathBuf {
    parts.join("index.json")
}

/// Every file of the record at `path` as the disk holds it — the index and each workspace's files
/// — sorted by path.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn document_files(
    path: &std::path::Path,
) -> Result<Vec<(PathBuf, Vec<u8>)>, std::io::Error> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(parts_of(path)) else {
        return Ok(files);
    };
    for entry in entries {
        let entry = entry?;
        files.push((entry.path(), std::fs::read(entry.path())?));
    }
    files.sort();
    Ok(files)
}

#[cfg(not(target_arch = "wasm32"))]
fn provision(parts: &Path) -> Result<(), String> {
    if parts.is_dir() {
        return Ok(());
    }
    #[cfg(unix)]
    tilo_files::native::atomic::provision_directory(
        parts,
        tilo_files::native::atomic::Privacy::OwnerOnly,
    )
    .map_err(|error| error.into_io_error().to_string())?;
    // Windows has no durable directory provisioning; the private directory carries the same
    // owner-only access through its ACL.
    #[cfg(not(unix))]
    tilo_files::native::private::directory(parts).map_err(|error| error.to_string())?;
    Ok(())
}

/// Compact JSON of what this device holds of one workspace.
#[cfg(test)]
pub(super) fn part_bytes(
    stored: &crate::owner::stored::StoredWorkspace,
) -> Result<Vec<u8>, String> {
    serde_json::to_vec(stored).map_err(|error| error.to_string())
}

/// The record kept through `backend`, its parts under `parts`, the index and one file per
/// workspace, and the journaled form of it the next publication writes in.
pub struct FileStore {
    backend: Arc<dyn Backend>,
    /// Where the record's parts start in the backend.
    parts: PathBuf,
    /// Whether this store keeps the record of the workspaces at all: a session that no later
    /// session starts over keeps none.
    keeps: bool,
    host: Arc<dyn FileHost>,
    /// The record as its files keep it, as this store read or last wrote it.
    journaled: Mutex<Journaled>,
    healthy: AtomicBool,
    uncertain: RwLock<BTreeSet<WorkspaceId>>,
    #[cfg(not(target_arch = "wasm32"))]
    history: Option<HistoryContent>,
}

impl FileStore {
    /// The record `backend` keeps under `parts`, keeping it when `keeps` says so.
    #[must_use]
    pub fn over(
        backend: Arc<dyn Backend>,
        parts: PathBuf,
        keeps: bool,
        host: Arc<dyn FileHost>,
    ) -> Self {
        Self {
            backend,
            parts,
            keeps,
            host,
            journaled: Mutex::new(Journaled::start(&NativeAuthorityStorage::default())),
            healthy: AtomicBool::new(true),
            uncertain: RwLock::new(BTreeSet::new()),
            #[cfg(not(target_arch = "wasm32"))]
            history: None,
        }
    }

    /// The record this device keeps at `path` on its disk, beside the host's own state.
    #[cfg(not(target_arch = "wasm32"))]
    fn at(path: &Path, host: Arc<dyn FileHost>) -> Self {
        let parts = parts_of(path);
        let root = parts.parent().map_or_else(PathBuf::new, Path::to_path_buf);
        let name = parts.file_name().map_or_else(PathBuf::new, PathBuf::from);
        Self {
            backend: Arc::new(FsBackend::owner_only(root)),
            parts: name,
            keeps: true,
            host,
            journaled: Mutex::new(Journaled::start(&NativeAuthorityStorage::default())),
            healthy: AtomicBool::new(true),
            uncertain: RwLock::new(BTreeSet::new()),
            history: Some(HistoryContent::for_state_file(path)),
        }
    }

    /// The parts of the record as this store reads or writes them.
    fn parts(&self) -> Parts<'_> {
        Parts::new(self.backend.as_ref(), &self.parts)
    }

    /// Fence the store after a write whose publication may have happened: the record the backend
    /// holds is read back before anything else is published.
    fn fence(&self, next: &NativeAuthorityStorage) {
        self.uncertain.write().extend(next.workspaces());
        self.healthy.store(false, Ordering::Release);
    }

    /// The record this store keeps, and the journaled form of it the next publication writes in.
    /// A store that keeps nothing starts empty.
    fn read_record(&self) -> Result<(Journaled, NativeAuthorityStorage), String> {
        if !self.keeps {
            let empty = NativeAuthorityStorage::default();
            return Ok((Journaled::start(&empty), empty));
        }
        Ok(Journaled::open(&self.parts())?.unwrap_or_else(|| {
            let empty = NativeAuthorityStorage::default();
            (Journaled::start(&empty), empty)
        }))
    }

    /// Let go the files the record as published does not name: those a publication stopped before
    /// its index wrote.
    #[cfg(not(target_arch = "wasm32"))]
    fn prune(&self) {
        let named = self.journaled.lock().named();
        self.parts().prune(&named);
    }
}

impl Store for FileStore {
    #[cfg(not(target_arch = "wasm32"))]
    fn put_history(&self, bytes: &[u8]) -> Result<[u8; 32], String> {
        match &self.history {
            Some(history) => history.put(bytes),
            None => Err("native owner history content is unavailable".into()),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn read_history(&self, hash: [u8; 32]) -> Result<Vec<u8>, String> {
        match &self.history {
            Some(history) => history.read(hash),
            None => Err("native owner history content is unavailable".into()),
        }
    }

    fn healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }

    fn uncertain(&self, workspace: WorkspaceId) -> bool {
        self.uncertain.read().contains(&workspace)
    }

    fn shows(&self, workspace: WorkspaceId) -> bool {
        self.host.shows(workspace)
    }

    fn publish(
        &self,
        next: &NativeAuthorityStorage,
        change: Change,
        install: &mut dyn FnMut(),
    ) -> Result<(), String> {
        if !self.healthy() {
            return Err("joined-workspace store is fenced after an uncertain publication".into());
        }
        if !self.keeps {
            install();
            return Ok(());
        }
        let written = match &change {
            Change::Pending => Change::Pending,
            Change::Workspace { workspace, shown } => Change::Workspace {
                workspace: *workspace,
                shown: *shown,
            },
            Change::Released { workspace } => Change::Released {
                workspace: *workspace,
            },
        };
        let fence = || self.fence(next);
        let parts = Parts::fenced(self.backend.as_ref(), &self.parts, &fence);
        self.host.publish(next, change, &mut || {
            let indexed = self
                .journaled
                .lock()
                .publish_indexed(&parts, next, &written)?;
            install();
            // Once the index moved, what it named before is not the record's.
            if indexed {
                let named = self.journaled.lock().named();
                parts.prune(&named);
            }
            Ok(())
        })
    }
}

/// The workspaces the record `store` keeps restores into it, and the journaled form of the record
/// the next publication writes in.
fn restored(store: &Arc<FileStore>) -> Result<(DeviceWorkspaces, Journaled), String> {
    let (mut journaled, authority) = store.read_record()?;
    let owner = DeviceWorkspaces::restore(
        Arc::clone(store) as Arc<dyn Store>,
        authority,
        tilo_clock::wall(),
    )?;
    // A write that changes neither the index nor the workspaces held appends to the journal it
    // read.
    journaled.resume(&owner);
    Ok((owner, journaled))
}

/// Whether `owner` holds only the workspaces `device` is a device of.
fn holds_only(owner: &DeviceWorkspaces, device: &tilo_user_identity::DeviceCert) -> bool {
    owner.storage().held().all(|(workspace, _)| {
        owner
            .with_current(workspace, |view| Ok(view.device() == device))
            .unwrap_or(false)
    })
}

/// Read the record kept at `path`: the index beside it and the workspace files the index names.
/// Empty when there is none.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_file(path: &Path) -> Result<NativeAuthorityStorage, String> {
    let parts = parts_of(path);
    let root = parts.parent().map_or_else(PathBuf::new, Path::to_path_buf);
    let name = parts.file_name().map_or_else(PathBuf::new, PathBuf::from);
    let backend = FsBackend::new(root);
    let reading = Parts::new(&backend, &name);
    Ok(Journaled::open(&reading)?
        .map_or_else(NativeAuthorityStorage::default, |(_, record)| record))
}

/// Open the owner whose record is the file at `path`, starting empty.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_file(path: &Path) -> Result<DeviceWorkspaces, String> {
    open_file_with(path, Arc::new(NoHost))
}

/// [`open_file`] for a host that follows each publication through `host`.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_file_with(path: &Path, host: Arc<dyn FileHost>) -> Result<DeviceWorkspaces, String> {
    provision(&parts_of(path))?;
    let store = Arc::new(FileStore::at(path, host));
    let (owner, journaled) = restored(&store)?;
    *store.journaled.lock() = journaled;
    // A publication that stopped before the index left files the record does not name.
    store.prune();
    Ok(owner)
}

/// The owner holding the workspaces `store` keeps, as the store last kept them. A record that no
/// longer restores is let go: the links bring its workspaces back.
#[must_use]
pub fn open_owner(
    device: &tilo_user_identity::DeviceCert,
    store: Arc<dyn Backend>,
    parts: PathBuf,
    keeps: bool,
) -> DeviceWorkspaces {
    let store = Arc::new(FileStore::over(store, parts, keeps, Arc::new(NoHost)));
    match restored(&store) {
        Ok((owner, journaled)) if holds_only(&owner, device) => {
            *store.journaled.lock() = journaled;
            owner
        }
        // A record that no longer restores is let go: the links bring its workspaces back.
        _ => DeviceWorkspaces::empty(store),
    }
}

#[cfg(test)]
#[path = "file_store_tests.rs"]
mod tests;
