//! Whether this device still owns a workspace, as its host checks it.
//!
//! The owner of a workspace commits only what this device still owns: a device the
//! workspace removed, or whose certificate ran out, finds out before it commits. Each host keeps
//! its own proof of that — this desktop's signed ownership over the peer network, a page's
//! over its own transport.
//!
//! What a session keeps between sessions is files of the device's [`Backend`]: its certified
//! peer's record, its channel state, and the record of the workspaces it holds. The device key
//! itself never passes through here: it lives behind a
//! [`DeviceSigner`](tilo_server_client::DeviceSigner) (a non-extractable
//! `WebCrypto` key in the page, a `SigningKey` natively). The files keep only public material —
//! the device's certificate, the pinned host certificate — and the commit outbox that must
//! survive a reload.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use collab_types::DocumentRoute;
use serde::{Deserialize, Serialize};
use tilo_desktop_model::WorkspaceId;
use tilo_lock::MutexRecover as _;
use tilo_peer_state::owner::DeviceWorkspaces;
use tilo_peer_state::store::{Backend, MemoryBackend};
use tilo_user_identity::DeviceCert;

/// The durable part of a device's session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerEntry {
    /// This device's root-signed certificate.
    pub cert: Option<DeviceCert>,
    /// The host certificate pinned at certification.
    pub server_cert: Option<DeviceCert>,
}

/// What a peer keeps between sessions, as files of a [`Backend`] under `root`.
///
/// A page implements the backend over `IndexedDB` (strict durability), a native session over
/// memory; a save counts only once the backend made it durable.
#[derive(Clone)]
pub struct PeerFiles {
    backend: Arc<dyn Backend>,
    /// The directory of the backend this peer's files are kept in.
    root: PathBuf,
    /// Seals the channel state at rest, kept apart from it: in the page, wrapped by a
    /// non-extractable `WebCrypto` key. A peer without one seals channel state under a key of
    /// the session's own, so stored state does not open in the next session.
    vault: Option<[u8; 32]>,
    /// Whether the record of the workspaces this device holds is kept at all. A session that no
    /// later session starts over keeps none: the record holds every record it replicates, and
    /// making it after each write costs as much as all of them.
    keeps: bool,
}

impl PeerFiles {
    /// The files of the peer kept under `root` in `backend`, its workspaces kept.
    #[must_use]
    pub fn new(backend: Arc<dyn Backend>, root: impl Into<PathBuf>) -> Self {
        Self {
            backend,
            root: root.into(),
            vault: None,
            keeps: true,
        }
    }

    /// [`Self::new`], sealing channel state under `vault`.
    #[must_use]
    pub fn with_vault(
        backend: Arc<dyn Backend>,
        root: impl Into<PathBuf>,
        vault: [u8; 32],
    ) -> Self {
        Self {
            vault: Some(vault),
            ..Self::new(backend, root)
        }
    }

    /// Files under `root` for one session, which no later session starts over: it keeps no
    /// record of the device's workspaces, which the session holds itself while it runs.
    #[must_use]
    pub fn for_session(backend: Arc<dyn Backend>, root: impl Into<PathBuf>) -> Self {
        Self {
            keeps: false,
            ..Self::new(backend, root)
        }
    }

    /// A peer's files in memory, keeping the record of its workspaces for a session started
    /// again over it.
    ///
    /// The channel state is sealed under a vault of the files' own, so a session started again
    /// over them opens the groups it settled before, as it does over a page's profile. One vault
    /// per set of files, not one per session: a session of its own choosing could not read what
    /// the last one kept.
    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            vault: Some(rand::random()),
            ..Self::new(Arc::new(MemoryBackend::new()), "")
        }
    }

    /// A peer's files in memory for one session, which keeps no record of its workspaces.
    #[must_use]
    pub fn session_only() -> Self {
        Self::for_session(Arc::new(MemoryBackend::new()), "")
    }

    /// The backend these files are kept in.
    #[must_use]
    pub fn backend(&self) -> &Arc<dyn Backend> {
        &self.backend
    }

    /// The directory of the backend these files are kept in.
    #[must_use]
    pub fn root(&self) -> &PathBuf {
        &self.root
    }

    /// The file `name` of this peer.
    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// The file `name`, if it is kept.
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        match self.backend.read(&self.path(name)) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                tracing::warn!(%error, file = %name, "a peer's file does not read");
                None
            }
        }
    }

    /// Keep `bytes` as the file `name`.
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.backend
            .replace(&self.path(name), bytes)
            .map_err(|error| error.to_string())
    }

    /// The record of this peer, if it kept one.
    #[must_use]
    pub fn record(&self) -> Option<PeerEntry> {
        postcard::from_bytes(&self.read("record")?).ok()
    }

    /// Replace the stored record.
    ///
    /// # Errors
    /// The record does not encode or the file cannot be written.
    pub fn save_record(&self, record: &PeerEntry) -> Result<(), String> {
        let bytes = postcard::to_stdvec(record).map_err(|error| error.to_string())?;
        self.write("record", &bytes)
    }

    /// The stored channel state (encrypted-channel membership and the edits held for it), if any.
    #[must_use]
    pub fn channels(&self) -> Option<Vec<u8>> {
        self.read("channels")
    }

    /// Replace the stored channel state.
    ///
    /// # Errors
    /// The file cannot be written.
    pub fn save_channels(&self, bytes: &[u8]) -> Result<(), String> {
        self.write("channels", bytes)
    }

    /// The key channel state is sealed under at rest, kept apart from that state.
    #[must_use]
    pub fn channel_vault(&self) -> Option<[u8; 32]> {
        self.vault
    }

    /// Whether [`Self`] keeps the record of the workspaces the device holds.
    #[must_use]
    pub fn keeps_workspaces(&self) -> bool {
        self.keeps
    }

    /// The workspaces `device`'s session keeps in these files, as they last kept them: the
    /// owner's storage for the workspaces a session holds, so what it holds, and the writes it
    /// made there, survive a session started again over the same files.
    ///
    /// What the owner decides is admitted into its replica by the link every workspace is synced
    /// over ([`tilo_peer_state::direct::DirectSync::owning`]), never by the session itself.
    #[must_use]
    pub fn workspaces(&self, device: &DeviceCert) -> DeviceWorkspaces {
        // The owner's record is kept as the parts a later session reads it from; a peer that
        // keeps none starts empty. A record that no longer restores is let go.
        tilo_peer_state::owner::open_owner(
            device,
            Arc::clone(&self.backend),
            self.path("parts"),
            self.keeps,
        )
    }
}

/// This device's channel state and the writes held for their keys, kept as one file of its
/// [`PeerFiles`] ([`PeerFiles::save_channels`]). Each channel's state is sealed under the files'
/// vault before it lands here.
#[derive(Clone, Debug, Default)]
pub(crate) struct StoredKeys(Arc<Stored>);

#[derive(Debug, Default)]
struct Stored {
    saved: Mutex<KeySnapshot>,
    changed: AtomicBool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct KeySnapshot {
    keys: SavedKeys,
    scopes: BTreeMap<WorkspaceId, String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SavedKeys {
    peers: BTreeMap<WorkspaceId, Vec<u8>>,
    /// Writes held until their route's keys arrive.
    held: Vec<(DocumentRoute, collab_types::DocumentMutation)>,
}

/// Tags stored channel state of this format: state of an earlier format does not open, and the
/// device asks for its channels again.
const SAVED_KEYS_TAG: &[u8] = b"tilo.browser-keys.v9";

impl StoredKeys {
    /// What `files` kept.
    pub(crate) fn load(files: &PeerFiles) -> Self {
        let saved = files
            .channels()
            .and_then(|bytes| postcard::from_bytes(bytes.strip_prefix(SAVED_KEYS_TAG)?).ok())
            .unwrap_or_default();
        Self(Arc::new(Stored {
            saved: Mutex::new(saved),
            changed: AtomicBool::new(false),
        }))
    }

    /// The writes held for their keys when the state was kept.
    pub(crate) fn held(&self) -> Vec<(DocumentRoute, collab_types::DocumentMutation)> {
        self.0.saved.lock_recover().keys.held.clone()
    }

    /// Keep `held` as the writes waiting for their keys.
    pub(crate) fn hold(&self, held: Vec<(DocumentRoute, collab_types::DocumentMutation)>) {
        self.change(|saved| saved.keys.held = held);
    }

    /// Write what changed since the last save to `files`.
    pub(crate) fn save(&self, files: &PeerFiles) -> Result<(), String> {
        if !self.0.changed.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        let mut bytes = SAVED_KEYS_TAG.to_vec();
        postcard::to_io(&*self.0.saved.lock_recover(), &mut bytes)
            .map_err(|error| error.to_string())?;
        files.save_channels(&bytes).inspect_err(|_| {
            self.0.changed.store(true, Ordering::Release);
        })
    }

    fn change(&self, change: impl FnOnce(&mut KeySnapshot)) {
        change(&mut self.0.saved.lock_recover());
        self.0.changed.store(true, Ordering::Release);
    }
}

impl key_group::KeyStorage for StoredKeys {
    fn peers(&self) -> Arc<dyn key_group::PeerStates> {
        Arc::new(self.clone())
    }

    fn held(&self) -> Vec<WorkspaceId> {
        self.0
            .saved
            .lock_recover()
            .keys
            .peers
            .keys()
            .copied()
            .collect()
    }

    fn scopes(&self) -> Vec<neighbour_wire::KeyScope> {
        self.0
            .saved
            .lock_recover()
            .scopes
            .iter()
            .filter_map(|(group, route)| {
                let scope = neighbour_wire::KeyScope::parse(route)?;
                (scope.group() == *group).then_some(scope)
            })
            .collect()
    }

    fn keep_scope(&self, scope: &neighbour_wire::KeyScope) -> Result<(), String> {
        self.change(|saved| {
            saved.scopes.insert(scope.group(), scope.to_string());
        });
        Ok(())
    }
}

impl key_group::PeerStates for StoredKeys {
    fn read(&self, workspace: WorkspaceId) -> key_group::Result<Option<Vec<u8>>> {
        Ok(self
            .0
            .saved
            .lock_recover()
            .keys
            .peers
            .get(&workspace)
            .cloned())
    }

    fn write(&self, workspace: WorkspaceId, sealed: &[u8]) -> key_group::Result<()> {
        self.change(|saved| {
            saved.keys.peers.insert(workspace, sealed.to_vec());
        });
        Ok(())
    }

    fn forget(&self, workspace: WorkspaceId) -> key_group::Result<()> {
        self.change(|saved| {
            saved.keys.peers.remove(&workspace);
            saved.scopes.remove(&workspace);
        });
        Ok(())
    }
}

/// The workspaces `owner` holds, as its session joined them.
pub(crate) fn held_workspaces(owner: &DeviceWorkspaces) -> std::collections::BTreeSet<WorkspaceId> {
    owner
        .storage()
        .held()
        .map(|(workspace, _)| workspace)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_state_and_held_edits_survive_reopen() -> Result<(), Box<dyn std::error::Error>> {
        let files = PeerFiles::in_memory();
        let route = DocumentRoute {
            app_id: "so.tilo.notes".into(),
            cluster_id: "workspace".into(),
            document: "note".into(),
        };
        let workspace = WorkspaceId::new();
        let held = vec![(
            route,
            collab_types::DocumentMutation::Incremental(b"before the reload".to_vec()),
        )];
        let scope = neighbour_wire::KeyScope::Document {
            workspace,
            app: "so.tilo.notes".into(),
            document: "note".into(),
            readers: None,
        };
        let stored = StoredKeys::load(&files);
        stored.hold(held.clone());
        key_group::KeyStorage::keep_scope(&stored, &scope)?;
        key_group::KeyStorage::peers(&stored).write(scope.group(), b"sealed")?;
        stored.save(&files)?;

        let reopened = StoredKeys::load(&files);
        if reopened.held() != held {
            return Err("the held edit changed on reopen".into());
        }
        if key_group::KeyStorage::peers(&reopened)
            .read(scope.group())?
            .as_deref()
            != Some(&b"sealed"[..])
        {
            return Err("the channel's state changed on reopen".into());
        }
        if key_group::KeyStorage::held(&reopened) != vec![scope.group()] {
            return Err("the reopened state does not list its channel".into());
        }
        if key_group::KeyStorage::scopes(&reopened) != vec![scope] {
            return Err("the document scope changed on reopen".into());
        }
        Ok(())
    }
}
