//! A workspace's one store, as the workspace's writes and every reader outside its lock share it.
//!
//! The store is taken whole by one caller at a time ([`SharedStore::lock`]). How long a caller
//! waited for it, and how long it was held, is said at the `store_lock` target: a read that waits
//! behind a write is the time an app's command spends queued, whatever the machine's load.
//!
//! A read that needs the store itself takes it where no one holds it, and otherwise waits for it
//! on the reads threads ([`super::Workspaces::read_held_store`]), never on the thread that asked.
//!
//! What the store's index holds is read without the lock at all ([`SharedStore::index`]): whoever
//! changed the store publishes a copy of its index as it lets the store go, and a reader reads the
//! copy last published. A copy costs what the commits since the last one changed, since the
//! index's maps share every part a commit leaves alone. A reader so sees the store as one holder
//! of the lock left it, never a commit half made, and a writer whose write was answered reads it
//! back. During a retained batch, new documents can share a publication before the batch
//! answers. Readers of existing documents and independent writers keep the same guarantees.

use std::panic::Location;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use tilo_lock::MutexRecover as _;
use tilo_resource_store::{Index, Store};

/// A wait or a hold at least this long is said at debug.
const NOTED: Duration = Duration::from_millis(1);

/// A wait or a hold at least this long is said at info: an app's command that queued this long
/// for the store shows in a window's open.
const LONG: Duration = Duration::from_millis(50);

/// The store a workspace's writes and its readers share. See the module docs.
pub(super) struct SharedStore {
    store: Mutex<Store>,
    /// The store's index as the last holder that changed the store left it.
    published: ArcSwap<Index>,
}

impl SharedStore {
    pub(super) fn new(store: Store) -> Self {
        let published = ArcSwap::from_pointee(store.index().clone());
        Self {
            store: Mutex::new(store),
            published,
        }
    }

    /// The store, held by this caller alone until the guard drops.
    #[track_caller]
    pub(super) fn lock(&self) -> StoreGuard<'_> {
        let asked = tilo_clock::now();
        let store = self.store.lock_recover();
        let taken = tilo_clock::now();
        let waited = taken.saturating_duration_since(asked);
        let at = Location::caller();
        if waited >= NOTED {
            said(waited, "waited for", at);
        }
        StoreGuard {
            store,
            published: &self.published,
            changed: false,
            taken,
            at,
        }
    }

    /// The store, held by this caller alone until the guard drops, if no one holds it now:
    /// `None` rather than a wait.
    #[track_caller]
    pub(super) fn try_lock(&self) -> Option<StoreGuard<'_>> {
        let store = match self.store.try_lock() {
            Ok(store) => store,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        Some(StoreGuard {
            store,
            published: &self.published,
            changed: false,
            taken: tilo_clock::now(),
            at: Location::caller(),
        })
    }

    /// The store's index as the last holder that changed the store left it: read without the
    /// store's lock, and never changed by a later write.
    pub(super) fn index(&self) -> Arc<Index> {
        self.published.load_full()
    }
}

/// A retained action can add many new documents. Keep the last published index for
/// lock-free reads until the action ends, without changing how any other holder publishes.
pub(super) struct Batch {
    store: Arc<SharedStore>,
    pending: bool,
}

impl Batch {
    pub(super) fn new(store: &Arc<SharedStore>) -> Self {
        Self {
            store: Arc::clone(store),
            pending: false,
        }
    }

    /// The live store judges and applies every change. Only a previously absent document
    /// can wait: no reader can lose access to an existing row through this publication.
    /// App changes have their own immediate wake, so always publish those here too.
    pub(super) fn receive_whole(
        &mut self,
        doc: &str,
        readers: &str,
        changes: Vec<tilo_resource_store::Received>,
        admit: &dyn tilo_resource_store::Admit,
    ) -> Result<
        Option<(automerge::ChangeHash, tilo_resource_store::Refusal)>,
        tilo_resource_store::StoreError,
    > {
        let mut held = self.store.lock();
        // Reading the claims opens the document, even for its first change. Require
        // that reading to have found no history and the index to know no placement.
        let new = held.index().readers(doc).is_none()
            && held
                .document(doc)
                .is_some_and(|document| document.get_heads().is_empty())
            && tilo_resource_store::content_resource(doc).is_none()
            && !tilo_resource_store::apps::holds_records(doc);
        let result = held.receive_whole(doc, readers, changes, admit);
        if new && matches!(result, Ok(None)) && {
            // A new placement alone does not prove that the identities are new.
            let published = self.store.published.load();
            held.index()
                .held(doc)
                .all(|(kind, id)| published.get(kind, id).is_none())
        } {
            self.pending = true;
            held.changed = false;
        }
        result
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        if self.pending {
            // Publish the current index under the lock, including any intervening writer.
            self.store.lock().changed = true;
        }
    }
}

/// The store, held: see [`SharedStore::lock`].
pub(super) struct StoreGuard<'a> {
    store: MutexGuard<'a, Store>,
    published: &'a ArcSwap<Index>,
    /// The holder took the store to change it: its index is published as it lets go.
    changed: bool,
    taken: Instant,
    at: &'static Location<'static>,
}

impl StoreGuard<'_> {
    /// Resolving claims loads the document without changing the index. As with
    /// a sourced read, preserve any earlier mutation's obligation to publish.
    pub(super) fn written_kinds(
        &mut self,
        write: &tilo_resource_store::Written,
    ) -> std::collections::BTreeSet<String> {
        self.store.written_kinds(write)
    }

    /// Loading record content and history fills the document cache alone. A read
    /// between two receives must not publish the pending index or clear an earlier write.
    pub(super) fn content_document(
        &mut self,
        kind: &str,
        id: &str,
    ) -> Result<Option<&automerge::Automerge>, tilo_resource_store::StoreError> {
        self.store.content_document(kind, id)
    }

    pub(super) fn read_versions(
        &mut self,
        kind: &str,
        id: &str,
        end: Option<bool>,
        may_read: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<collab_types::history::Version>, tilo_resource_store::StoreError> {
        self.store.read_versions(kind, id, end, may_read)
    }

    /// Reading can bring a saved document into memory without changing the
    /// index. Keep the published copy and any earlier write's changed flag.
    pub(super) fn read_sourced(
        &mut self,
        command: &collab_types::store::wire::Command,
        may_read: &dyn Fn(&str) -> bool,
    ) -> Result<Option<collab_types::store::wire::Reply>, String> {
        tilo_resource_store::wire::read_sourced(&mut self.store, command, may_read)
    }
}

impl std::ops::Deref for StoreGuard<'_> {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

impl std::ops::DerefMut for StoreGuard<'_> {
    fn deref_mut(&mut self) -> &mut Store {
        self.changed = true;
        &mut self.store
    }
}

impl Drop for StoreGuard<'_> {
    fn drop(&mut self) {
        // Published while the store is still held: the next holder, and the reader after a
        // write's answer, read at least this.
        if self.changed {
            self.published.store(Arc::new(self.store.index().clone()));
        }
        let held = tilo_clock::now().saturating_duration_since(self.taken);
        if held >= NOTED {
            said(held, "held", self.at);
        }
    }
}

/// Say that the store was `how` for `took` by the caller at `at`, on this thread.
fn said(took: Duration, how: &str, at: &Location<'_>) {
    let thread = std::thread::current();
    let thread = thread.name().unwrap_or("unnamed");
    let ms = took.as_secs_f64() * 1000.0;
    if took >= LONG {
        tracing::info!(target: "store_lock", ms, how, %at, thread, "the workspace's store was taken long");
    } else {
        tracing::debug!(target: "store_lock", ms, how, %at, thread, "the workspace's store was taken");
    }
}
