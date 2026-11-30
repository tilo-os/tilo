//! Optional exact-component wake intake. This module does not schedule, service, freeze, or skip any
//! component.
use crate::application::AppComponent;
use crate::bound_dispatch::{BoundDispatchError, CallbackBinding};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak as LocalWeak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use tilo_lock::MutexRecover as _;
use tilo_process_services::wake::{WakeEvent, WakeHandle};
use uuid::Uuid;

/// Non-authoritative progress from an actual snapshot service.
#[derive(Debug)]
pub struct OwnerModelServiceReport {
    pub attempted: bool,
    /// A save-status-only service changed what an owner shows (its window bar's notice or unsaved
    /// mark): the next frame draws it.
    pub presented: bool,
    pub completed: usize,
    pub result: Result<(), BoundDispatchError>,
}

struct Token {
    id: Uuid,
    open: AtomicBool,
    lifetime: WakeHandle,
}
impl Token {
    fn accepts(&self, event: &WakeEvent) -> bool {
        self.open.load(Ordering::Acquire) && self.lifetime.accepts(event)
    }
}
struct Packet {
    token: Weak<Token>,
    event: WakeEvent,
    requires_sync: bool,
    /// Every wake coalesced here said only that a save moved on.
    save_progress_only: bool,
}
#[derive(Default)]
struct PendingState {
    entries: HashMap<Uuid, Packet>,
    order: Vec<Uuid>,
}
#[derive(Default)]
struct Pending(Mutex<PendingState>, Condvar);
impl Pending {
    fn push(
        &self,
        token: &Arc<Token>,
        event: WakeEvent,
        requires_sync: bool,
        save_progress_only: bool,
    ) -> bool {
        let mut pending = self.0.lock_recover();
        // Close may race a Send sink. Recheck while holding only the queue loan.
        if !token.accepts(&event) {
            return false;
        }
        let weak = Arc::downgrade(token);
        match pending.entries.entry(token.id) {
            std::collections::hash_map::Entry::Occupied(mut slot) => {
                if !Weak::ptr_eq(&slot.get().token, &weak) {
                    return false;
                }
                let packet = slot.get_mut();
                packet.requires_sync |= requires_sync;
                packet.save_progress_only &= save_progress_only;
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(Packet {
                    token: weak,
                    event,
                    requires_sync,
                    save_progress_only,
                });
                pending.order.push(token.id);
            }
        }
        drop(pending);
        self.1.notify_all();
        true
    }
}
struct Entry {
    token: Weak<Token>,
    binding: CallbackBinding,
}
type Index = RefCell<HashMap<Uuid, Entry>>;

/// UI-affine registration index with a Send-safe, weak pending intake.
#[derive(Clone, Default)]
pub struct OwnerWakeQueue {
    pending: Arc<Pending>,
    index: Rc<Index>,
}

/// An opaque index locator. Equality requires the exact registration allocation as well as the UUID
/// bucket.
#[derive(Clone)]
pub struct OwnerWakeKey {
    id: Uuid,
    token: Weak<Token>,
}
impl PartialEq for OwnerWakeKey {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && Weak::ptr_eq(&self.token, &other.token)
    }
}
impl Eq for OwnerWakeKey {}
impl Hash for OwnerWakeKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

/// Weak Send sink for the component's ORIGINAL mount callback.
#[derive(Clone)]
pub struct OwnerWakeSink {
    token: Weak<Token>,
    pending: Weak<Pending>,
}
impl OwnerWakeSink {
    /// Queue a signal only if its original scope and registration remain open.
    pub fn enqueue(&self, event: WakeEvent) -> bool {
        let _profile = tilo_actions::profiling::Phase::start(if event.requires_sync() {
            "ui.owner_wake.enqueue_sync"
        } else {
            "ui.owner_wake.enqueue_events"
        });
        let (Some(token), Some(pending)) = (self.token.upgrade(), self.pending.upgrade()) else {
            return false;
        };
        let requires_sync = event.requires_sync();
        let save_progress_only = event.save_progress();
        pending.push(&token, event, requires_sync, save_progress_only)
    }
}

/// One taken signal with the original checked binding retained privately.
pub struct OwnerWakeRequest {
    key: OwnerWakeKey,
    event: WakeEvent,
    requires_sync: bool,
    save_progress_only: bool,
    binding: CallbackBinding,
}
impl OwnerWakeRequest {
    pub(crate) fn binding(&self) -> &CallbackBinding {
        &self.binding
    }
    pub fn key(&self) -> &OwnerWakeKey {
        &self.key
    }
    /// The registration this wake belongs to: the owner it wakes, across every wake it queues.
    pub fn registration(&self) -> Uuid {
        self.key.id
    }
    /// Aggregate OR, independent of the representative event's original reason.
    pub const fn requires_sync(&self) -> bool {
        self.requires_sync
    }
    /// Every wake taken here said only that the owner's record's save moved on
    /// ([`tilo_process_services::wake::WakeHandle::wake_save_progress`]): its service shows the save status, and runs
    /// no model callback.
    pub const fn save_progress_only(&self) -> bool {
        self.save_progress_only
    }
    /// Check current exact component/root/registry ownership afresh. This is not a document loan, and
    /// cannot authorize any later opaque model callback.
    pub fn check_current(&self, component: &mut AppComponent) -> Result<(), BoundDispatchError> {
        let token = self
            .key
            .token
            .upgrade()
            .ok_or(BoundDispatchError::ClosedLifetime)?;
        if !token.accepts(&self.event) {
            return Err(BoundDispatchError::ClosedLifetime);
        }
        component.with_live_component(&self.binding, |_, _, _| ())
    }
}

/// Registration ownership belongs to the actual AppComponent, not its label, checkout, container, or a
/// retained root address.
pub(crate) struct OwnerWakeRegistration {
    token: Arc<Token>,
    pending: Weak<Pending>,
    index: LocalWeak<Index>,
}
impl Drop for OwnerWakeRegistration {
    fn drop(&mut self) {
        self.token.open.store(false, Ordering::Release);
        if let Some(index) = self.index.upgrade() {
            let mut entries = index.borrow_mut();
            if entries
                .get(&self.token.id)
                .is_some_and(|entry| Weak::ptr_eq(&entry.token, &Arc::downgrade(&self.token)))
            {
                entries.remove(&self.token.id);
            }
        }
        if let Some(pending) = self.pending.upgrade() {
            let mut entries = pending.0.lock_recover();
            if entries
                .entries
                .get(&self.token.id)
                .is_some_and(|entry| Weak::ptr_eq(&entry.token, &Arc::downgrade(&self.token)))
            {
                entries.entries.remove(&self.token.id);
                entries.order.retain(|id| *id != self.token.id);
            }
        }
    }
}
impl OwnerWakeQueue {
    pub(crate) fn register(
        &self,
        binding: CallbackBinding,
    ) -> Result<(OwnerWakeRegistration, OwnerWakeSink), BoundDispatchError> {
        let _entry = binding.enter()?;
        let token = Arc::new(Token {
            id: binding.lifetime_id,
            open: AtomicBool::new(true),
            lifetime: binding.lifetime.clone(),
        });
        let mut index = self.index.borrow_mut();
        // Reject instead of overwriting even a same-UUID entry. Allocation and
        // original binding jointly identify this registration.
        if index.contains_key(&token.id) {
            return Err(BoundDispatchError::ClosedLifetime);
        }
        index.insert(
            token.id,
            Entry {
                token: Arc::downgrade(&token),
                binding,
            },
        );
        drop(index);
        let sink = OwnerWakeSink {
            token: Arc::downgrade(&token),
            pending: Arc::downgrade(&self.pending),
        };
        Ok((
            OwnerWakeRegistration {
                token,
                pending: Arc::downgrade(&self.pending),
                index: Rc::downgrade(&self.index),
            },
            sink,
        ))
    }
    /// Take the whole pending collection BEFORE any consumer callback. Return owners in first-dirty
    /// arrival order; coalescing retains their position.
    pub fn take_pending(&self) -> Vec<OwnerWakeRequest> {
        let mut packets = {
            let mut pending = self.pending.0.lock_recover();
            std::mem::take(&mut *pending)
        };
        let index = self.index.borrow();
        std::mem::take(&mut packets.order)
            .into_iter()
            .filter_map(|id| {
                let packet = packets.entries.remove(&id)?;
                let entry = index.get(&id)?;
                if !Weak::ptr_eq(&entry.token, &packet.token) {
                    return None;
                }
                let token = packet.token.upgrade()?;
                if !token.accepts(&packet.event) {
                    return None;
                }
                Some(OwnerWakeRequest {
                    key: OwnerWakeKey {
                        id,
                        token: packet.token,
                    },
                    event: packet.event,
                    requires_sync: packet.requires_sync,
                    save_progress_only: packet.save_progress_only,
                    binding: entry.binding.clone(),
                })
            })
            .collect()
    }
    /// Return an unserviced signal without clearing work raised after the take. A failed fresh
    /// admission never becomes a successful receipt.
    pub fn requeue(&self, request: OwnerWakeRequest) -> bool {
        let Some(token) = request.key.token.upgrade() else {
            return false;
        };
        {
            let index = self.index.borrow();
            if !index
                .get(&request.key.id)
                .is_some_and(|entry| Weak::ptr_eq(&entry.token, &request.key.token))
            {
                return false;
            }
        }
        self.pending.push(
            &token,
            request.event,
            request.requires_sync,
            request.save_progress_only,
        )
    }
    /// Queue presence only, not current-owner ownership or model purity.
    pub fn has_pending(&self) -> bool {
        !self.pending.0.lock_recover().entries.is_empty()
    }
    /// Whether a queued wake asks for an owner's model, not only for its save status: what a frame may
    /// have to show.
    pub fn has_pending_model_work(&self) -> bool {
        self.pending
            .0
            .lock_recover()
            .entries
            .values()
            .any(|packet| !packet.save_progress_only)
    }
    /// Park the calling thread, as an idle host's event loop does, until a wake is queued or `deadline`
    /// passes.
    pub fn wait_pending_until(&self, deadline: tilo_process_services::time::Instant) -> bool {
        let mut pending = self.pending.0.lock_recover();
        loop {
            if !pending.entries.is_empty() {
                return true;
            }
            let left = deadline.saturating_duration_since(tilo_process_services::time::now());
            if left.is_zero() {
                return false;
            }
            pending = self
                .pending
                .1
                .wait_timeout(pending, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

/// A snapshot owns retry ownership until each admitted callback completes.
pub struct OwnerWakeBatch {
    queue: OwnerWakeQueue,
    requests: std::collections::VecDeque<OwnerWakeRequest>,
}
impl OwnerWakeBatch {
    pub fn front(&self) -> Option<&OwnerWakeRequest> {
        self.requests.front()
    }
    pub fn complete_front(&mut self) {
        self.requests.pop_front();
    }
    /// Every owner in the batch was woken only because its save moved on.
    pub fn all_save_progress_only(&self) -> bool {
        self.requests
            .iter()
            .all(OwnerWakeRequest::save_progress_only)
    }
}
impl Drop for OwnerWakeBatch {
    fn drop(&mut self) {
        self.queue.restore_failed_prefix(self.requests.drain(..));
    }
}
impl OwnerWakeQueue {
    fn restore_failed_prefix(&self, requests: impl Iterator<Item = OwnerWakeRequest>) {
        let retained = {
            let index = self.index.borrow();
            requests
                .filter_map(|request| {
                    let token = request.key.token.upgrade()?;
                    index
                        .get(&request.key.id)
                        .filter(|entry| Weak::ptr_eq(&entry.token, &request.key.token))?;
                    Some((token, request))
                })
                .collect::<Vec<_>>()
        };
        let mut pending = self.pending.0.lock_recover();
        let mut prefix = Vec::new();
        for (token, request) in retained {
            if !token.accepts(&request.event) {
                continue;
            }
            match pending.entries.entry(token.id) {
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    if !Weak::ptr_eq(&slot.get().token, &request.key.token) {
                        continue;
                    }
                    let packet = slot.get_mut();
                    packet.requires_sync |= request.requires_sync;
                    packet.save_progress_only &= request.save_progress_only;
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(Packet {
                        token: request.key.token,
                        event: request.event,
                        requires_sync: request.requires_sync,
                        save_progress_only: request.save_progress_only,
                    });
                }
            }
            prefix.push(token.id);
        }
        let restored = prefix
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>();
        prefix.extend(
            pending
                .order
                .iter()
                .copied()
                .filter(|id| !restored.contains(id)),
        );
        pending.order = prefix;
    }
    pub fn take_batch(&self) -> OwnerWakeBatch {
        OwnerWakeBatch {
            queue: self.clone(),
            requests: self.take_pending().into(),
        }
    }
}
