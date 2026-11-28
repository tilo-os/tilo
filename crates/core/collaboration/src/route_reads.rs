//! What the broker knows of each route's record read: whether the route's first read is here
//! yet, what it staged for the owner being built, and the delivery turn an accepted invocation
//! takes so no read of the record moves under it. The reads themselves are the device store's
//! (`record_sync`); this keeps their readiness and bookkeeping.

use super::{Arc, AtomicBool, Duration, Ordering};
use tilo_lock::MutexRecover as _;

/// Why a route waits for its record: no device of the workspace that is here holds it.
#[cfg(test)]
const NOT_HELD: &str = "no device of the workspace that is here holds the document";

#[derive(Clone, Default)]
pub(super) struct Reads(
    /// Each route's read, by channel.
    Arc<std::sync::Mutex<std::collections::BTreeMap<String, RouteState>>>,
    /// The first read of each route, kept for the owner being built before the window's own
    /// event loop can take it.
    Arc<std::sync::Mutex<std::collections::BTreeMap<String, StagedChanges>>>,
    /// The delivery turn of each route's document owner.
    Arc<std::sync::Mutex<std::collections::BTreeMap<String, Arc<tokio::sync::Semaphore>>>>,
    /// The App's live document owner routes and the generation they belong to.
    Arc<std::sync::Mutex<Option<DocumentOwners>>>,
    Arc<Progress>,
    /// Why each route's read waits: the workspace it belongs to has not opened, or the store
    /// holds no record of it yet.
    Arc<std::sync::Mutex<std::collections::BTreeMap<String, &'static str>>>,
);

/// The App's live document owner routes and the document generation they belong to. Reopening or
/// replacing the document starts a new generation.
#[derive(Clone)]
pub(super) struct DocumentOwners {
    routes: Vec<String>,
    generation: u64,
}

/// The document owner an accepted invocation arrived for. It may run only while that exact owner
/// is still current.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DeliveryOwner {
    generation: Option<u64>,
    route: Option<String>,
}

/// The first read of a route, kept until the owner it was read for takes it in.
#[derive(Clone)]
pub(super) struct StagedChanges {
    mutation: Arc<collab_types::DocumentMutation>,
    merged: Arc<AtomicBool>,
    /// Wakes the route's reader as soon as the app took the read in, so a readiness that
    /// waits for it ends at the merge.
    taken: Arc<tokio::sync::Notify>,
}

impl StagedChanges {
    /// The changes the store read.
    pub(super) fn mutation(&self) -> &collab_types::DocumentMutation {
        &self.mutation
    }
    /// The owner took them in.
    pub(super) fn applied(&self) {
        if !self.merged.swap(true, Ordering::AcqRel) {
            self.taken.notify_waiters();
        }
    }
    pub(super) fn taken_wake(&self) -> tokio::sync::futures::Notified<'_> {
        self.taken.notified()
    }
    fn is_merged(&self) -> bool {
        self.merged.load(Ordering::Acquire)
    }
}

/// Counts changes a constructing owner waits for, so its bounded wait ends at the change
/// instead of at its next look.
#[derive(Default)]
struct Progress {
    closed: AtomicBool,
    changes: std::sync::Mutex<u64>,
    changed: std::sync::Condvar,
    /// Wakes whoever waits for a route's read to change when something here changes instead:
    /// closure, a route replaced, or a first read staged.
    reader: tokio::sync::Notify,
}

#[derive(Clone)]
enum RouteState {
    /// The route reads its record from the device's store: `ready` once the first read has
    /// been delivered (or the store answered that it holds no record of it yet).
    Required(Arc<AtomicBool>),
    /// A route that reads no record of its own (a workspace-scope route): nothing to wait for.
    Ready,
    /// The route of a chain's head, which names whichever part is the newest and holds nothing
    /// of its own: no record is read or staged for it. The part arrives on its own route.
    ChainHead,
    /// The route's join or its first read failed: the next read of the route joins it again.
    Failed(String),
}

/// Read-only phase observations for a failed construction barrier. These independently sampled
/// flags are diagnostic metadata, never admission.
pub(super) struct ReadinessDiagnostic {
    pub(super) required: bool,
    pub(super) staged: bool,
    pub(super) applied: bool,
}

impl Reads {
    /// Terminal closure withdraws every route's readiness before disconnected health is
    /// published.
    pub(super) fn close(&self) {
        self.4.closed.store(true, Ordering::Release);
        {
            let rows = self.0.lock_recover();
            for route_state in rows.values() {
                if let RouteState::Required(ready) = route_state {
                    ready.store(false, Ordering::Release);
                }
            }
        }
        self.1.lock_recover().clear();
        self.progressed();
    }
    fn closed(&self) -> bool {
        self.4.closed.load(Ordering::Acquire)
    }
    /// Publish (or withdraw) the readiness of `ready`'s route. Returns whether it changed.
    pub(super) fn set_ready(&self, ready: &AtomicBool, value: bool) -> bool {
        if !value {
            return ready.swap(false, Ordering::AcqRel);
        }
        let rows = self.0.lock_recover();
        let current = !self.closed()
            && rows.values().any(|route_state| {
                matches!(route_state, RouteState::Required(candidate) if std::ptr::eq(candidate.as_ref(), ready))
            });
        ready.swap(current, Ordering::AcqRel) != current
    }
    /// How many readiness changes happened so far; pass it to [`Self::wait_progress`] after
    /// checking the state it guards.
    pub(super) fn progress(&self) -> u64 {
        *self.4.changes.lock_recover()
    }
    /// Wait until a readiness change after `seen`, or `bound` elapses. Returns whether the
    /// change came.
    pub(super) fn wait_progress(&self, seen: u64, bound: Duration) -> bool {
        let changes = self.4.changes.lock_recover();
        let (changes, waited) = self
            .4
            .changed
            .wait_timeout_while(changes, bound, |changes| *changes == seen)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop(changes);
        !waited.timed_out()
    }
    pub(super) fn progressed(&self) {
        let mut changes = self.4.changes.lock_recover();
        *changes = changes.wrapping_add(1);
        drop(changes);
        self.4.changed.notify_all();
        self.4.reader.notify_waiters();
    }
    /// A wait for the next [`Self::progressed`]. Enable it before checking the state it guards,
    /// so a change in between is kept.
    pub(super) fn reader_wake(&self) -> tokio::sync::futures::Notified<'_> {
        self.4.reader.notified()
    }
    pub(super) fn readiness_diagnostic(&self, key: &str) -> Option<ReadinessDiagnostic> {
        let required = self
            .0
            .lock_recover()
            .get(key)
            .is_some_and(|route_state| matches!(route_state, RouteState::Required(_)));
        let staged = self.1.lock_recover().get(key).map(|read| !read.is_merged());
        let applied = self
            .1
            .lock_recover()
            .get(key)
            .is_some_and(StagedChanges::is_merged);
        Some(ReadinessDiagnostic {
            required,
            staged: staged.unwrap_or(false),
            applied,
        })
    }
    pub(super) fn delivery_generation(&self, key: &str) -> Option<Arc<AtomicBool>> {
        let rows = self.0.lock_recover();
        match rows.get(key)? {
            RouteState::Required(ready) => Some(ready.clone()),
            _ => None,
        }
    }
    pub(super) fn delivery_turn(&self, key: &str) -> Result<Arc<tokio::sync::Semaphore>, String> {
        let mut turns = self.2.lock_recover();
        Ok(turns
            .entry(key.into())
            .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(1)))
            .clone())
    }
    pub(super) fn set_document_owner_routes(&self, mut keys: Vec<String>, generation: u64) {
        keys.sort_unstable();
        keys.dedup();
        {
            let mut owners = self.3.lock_recover();
            *owners = Some(DocumentOwners {
                routes: keys,
                generation,
            });
        }
        self.progressed();
    }
    pub(super) fn document_owner_routes(&self, original: &str) -> Vec<String> {
        self.3
            .lock_recover()
            .as_ref()
            .map_or_else(|| vec![original.into()], |owners| owners.routes.clone())
    }
    /// The owner an invocation arriving on `key` now belongs to.
    pub(super) fn delivery_owner(&self, key: &str) -> DeliveryOwner {
        let owners = self.3.lock_recover();
        DeliveryOwner {
            generation: owners.as_ref().map(|owners| owners.generation),
            route: owners
                .as_ref()
                .filter(|owners| owners.routes.iter().any(|route| route == key))
                .map(|_| key.into()),
        }
    }
    /// Whether `owner` is still the current document owner: same document generation, and its
    /// route is still one of the live owner routes.
    pub(super) fn owns(&self, owner: &DeliveryOwner) -> bool {
        let owners = self.3.lock_recover();
        owners.as_ref().map(|owners| owners.generation) == owner.generation
            && owner.route.as_ref().is_none_or(|key| {
                owners
                    .as_ref()
                    .is_some_and(|owners| owners.routes.iter().any(|route| route == key))
            })
    }
    #[cfg(any(test, feature = "test-support"))]
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "a fixture for the toolkit tests"
    )]
    pub fn close_for_test(&self, key: &str) -> Arc<AtomicBool> {
        self.pending(key).unwrap()
    }
    #[cfg(test)]
    fn key_for_test(&self, ready: &Arc<AtomicBool>) -> String {
        let rows = self.0.lock_recover();
        let found = rows.iter().find(|(_, route_state)| {
            matches!(route_state, RouteState::Required(current) if Arc::ptr_eq(current, ready))
        });
        found.map(|(key, _)| key.clone()).unwrap_or_default()
    }
    #[cfg(test)]
    pub(crate) fn not_here_for_test(&self, ready: &Arc<AtomicBool>) {
        self.arriving(&self.key_for_test(ready), Some(NOT_HELD));
    }
    #[cfg(test)]
    pub(crate) fn fail_for_test(&self, ready: &Arc<AtomicBool>, error: &str) {
        self.join_failed(&self.key_for_test(ready), error.into());
    }
    #[cfg(test)]
    pub(crate) fn open_for_test(&self, ready: &AtomicBool) {
        ready.store(true, Ordering::Release);
        self.progressed();
    }
    pub(super) fn publishable(&self, key: &str) -> bool {
        if self.closed() {
            return false;
        }
        self.0
            .lock_recover()
            .get(key)
            .is_some_and(|route_state| match route_state {
                RouteState::Failed(_) | RouteState::ChainHead => false,
                RouteState::Ready => true,
                RouteState::Required(ready) => ready.load(Ordering::Acquire),
            })
    }
    /// Why `key`'s record is not here to read, while its read waits for it.
    pub(super) fn not_here(&self, key: &str) -> Option<&'static str> {
        self.5.lock_recover().get(key).copied()
    }
    /// Whether `key`'s read now waits for its record to arrive (`why`), or no longer does
    /// (`None`). Whatever waits on the route hears it.
    pub(super) fn arriving(&self, key: &str, why: Option<&'static str>) {
        let mut rows = self.5.lock_recover();
        let changed = match why {
            Some(why) => rows.insert(key.into(), why) != Some(why),
            None => rows.remove(key).is_some(),
        };
        drop(rows);
        if changed {
            self.progressed();
        }
    }
    pub(super) fn required(&self, key: &str) -> bool {
        self.0
            .lock_recover()
            .get(key)
            .is_some_and(|route_state| matches!(route_state, RouteState::Required(_)))
    }
    /// Whether the route of `key` has not resolved how it opens yet: no route_state.
    pub(super) fn resolving(&self, key: &str) -> bool {
        !self.closed() && self.0.lock_recover().get(key).is_none()
    }
    /// The route of `key` could not be joined, or its first read failed, with `error`: whoever
    /// waits for its read is told so at once.
    pub(super) fn join_failed(&self, key: &str, error: String) {
        let mut rows = self.0.lock_recover();
        match rows.get(key) {
            Some(RouteState::Required(ready)) => ready.store(false, Ordering::Release),
            _ => return,
        }
        rows.insert(key.into(), RouteState::Failed(error));
        drop(rows);
        self.progressed();
    }
    /// Why no read of `key` is coming: its join or first read failed, or it was never let join.
    /// `None` while its read is on its way or here.
    pub(super) fn unreadable(&self, key: &str) -> Option<String> {
        if self.closed() {
            return Some("record reader closed".into());
        }
        let rows = self.0.lock_recover();
        match rows.get(key) {
            Some(RouteState::Failed(error)) => Some(error.clone()),
            Some(RouteState::ChainHead) => {
                Some("a chain's head names its newest part and holds no document".into())
            }
            None => Some("record route capacity".into()),
            Some(_) => None,
        }
    }
    /// Why no read of `key` is coming: its join failed. None while its join is still on its
    /// way, so a reader that asked for the join waits for it.
    pub(super) fn failure(&self, key: &str) -> Option<String> {
        match self.0.lock_recover().get(key) {
            Some(RouteState::Failed(error)) => Some(error.clone()),
            _ => None,
        }
    }
    /// The route of `key` reads no record of its own: a workspace's scope, whose views read the
    /// store a resource at a time.
    pub(super) fn ready(&self, key: &str) -> Result<(), String> {
        let mut rows = self.0.lock_recover();
        if self.closed() {
            return Err("record reader closed".into());
        }
        rows.insert(key.into(), RouteState::Ready);
        drop(rows);
        self.progressed();
        Ok(())
    }
    /// The route of `key` is a chain's head: it names the chain's newest part and holds nothing
    /// of its own, so no record is read or staged for it.
    pub(super) fn chain_head(&self, key: &str) -> Result<(), String> {
        let mut rows = self.0.lock_recover();
        if self.closed() {
            return Err("record reader closed".into());
        }
        rows.insert(key.into(), RouteState::ChainHead);
        drop(rows);
        self.progressed();
        Ok(())
    }
    /// The first read of `key`, until its owner took it in.
    pub(super) fn unapplied(&self, key: &str) -> Option<StagedChanges> {
        if !self.required(key) {
            return None;
        }
        self.1
            .lock_recover()
            .get(key)
            .filter(|read| !read.is_merged())
            .cloned()
    }
    /// Keep `mutation`, the newest read of `key`'s record, for the owner being built.
    pub(super) fn stage_first(
        &self,
        key: &str,
        ready: &Arc<AtomicBool>,
        mutation: collab_types::DocumentMutation,
    ) -> Result<(), String> {
        let routes = self.0.lock_recover();
        // Only a route whose readiness waits for its first read stages one; an agent's or a
        // service's route reads its changes as events and waits for nothing.
        if !matches!(routes.get(key), Some(RouteState::Required(_))) {
            return Ok(());
        }
        if self.closed()
            || !matches!(routes.get(key), Some(RouteState::Required(current)) if Arc::ptr_eq(current, ready))
        {
            return Err("record route replaced".into());
        }
        let mut rows = self.1.lock_recover();
        if rows.get(key).is_some_and(|read| !read.is_merged()) {
            return Ok(());
        }
        if !rows.contains_key(key) && rows.len() >= 64 {
            return Err("record staging capacity".into());
        }
        rows.insert(
            key.into(),
            StagedChanges {
                mutation: Arc::new(mutation),
                merged: Arc::new(AtomicBool::new(false)),
                taken: Arc::new(tokio::sync::Notify::new()),
            },
        );
        drop(rows);
        drop(routes);
        self.progressed();
        Ok(())
    }
    /// The app took `key`'s staged read in: readiness that waited for it may publish.
    pub(super) fn applied(&self, key: &str) {
        let read = self
            .1
            .lock_recover()
            .get(key)
            .filter(|read| !read.is_merged())
            .cloned();
        if let Some(read) = read {
            read.applied();
            self.progressed();
        }
    }
    pub(super) fn current(&self, key: &str, ready: &Arc<AtomicBool>) -> bool {
        if self.closed() {
            return false;
        }
        self.0.lock_recover().get(key).is_some_and(
            |route_state| matches!(route_state, RouteState::Required(current) if Arc::ptr_eq(current, ready)),
        )
    }
    fn discard_stage(&self, key: &str) {
        let mut rows = self.1.lock_recover();
        if let Some(read) = rows.remove(key) {
            read.applied();
        }
    }
    /// The route of `key` is joined again: its next read is a fresh one, and its owner hears
    /// that the read it waited for is no longer this route's.
    pub(super) fn pending(&self, key: &str) -> Result<Arc<AtomicBool>, String> {
        let mut rows = self.0.lock_recover();
        if self.closed() {
            return Err("record reader closed".into());
        }
        if let Some(RouteState::Required(old)) = rows.get(key) {
            old.store(false, Ordering::Release);
        }
        self.discard_stage(key);
        if !rows.contains_key(key) && rows.len() >= 64 {
            return Err("record route capacity".into());
        }
        let ready = Arc::new(AtomicBool::new(false));
        rows.insert(key.into(), RouteState::Required(ready.clone()));
        drop(rows);
        self.progressed();
        Ok(ready)
    }
}
