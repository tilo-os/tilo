//! An unconfirmed adoption may undo only its own making of a missing
//! page. A confirmed window, or a page written since, owns its record.

use std::sync::Arc;

use tilo_lock::MutexRecover as _;
use tilo_socket::peer::Pinned;

use super::super::Resources;
use super::{Memory, PAGE, PageWindow, RetainedPage};

/// A device-only item occupies a document of its own. Its first and
/// only change proves which adoption made it.
pub(super) struct Provisional {
    pub doc: String,
    pub change: automerge::ChangeHash,
}

impl Provisional {
    pub(super) fn discard(self, resources: &mut Resources, window: &PageWindow) {
        let mut store = resources.store_mut();
        let index = store.index();
        if !collab_types::stays_on_device(&self.doc)
            || index.heads(&self.doc) != Some(std::slice::from_ref(&self.change))
            || !index
                .held(&self.doc)
                .eq(std::iter::once((PAGE, window.item.as_str())))
            || store.author_person(PAGE, &window.item) != Some(hex::encode(window.person))
            || store
                .content_doc(PAGE, &window.item)
                .is_some_and(|id| index.heads(&id).is_some_and(|heads| !heads.is_empty()))
            || !store.nested(PAGE, &window.item).is_empty()
        {
            return;
        }
        store.forget_document(&self.doc);
        drop(store);
        resources.tell_opened();
        resources.publish_live();
    }
}

pub(super) struct Attachment {
    pub memory: Memory,
    pub provisional: Option<Provisional>,
    pub watching: Option<tokio::task::AbortHandle>,
}

impl Drop for Attachment {
    fn drop(&mut self) {
        if let Some(watching) = self.watching.take() {
            watching.abort();
        }
    }
}

impl RetainedPage {
    /// The workspace continues watching the committed item while the
    /// shell link is down. Watch an independent descriptor so the broker
    /// and sibling tabs never register the same descriptor twice.
    pub fn watch_launcher(self: &Arc<Self>, process: Pinned) {
        let watching = process
            .pidfd()
            .try_clone_to_owned()
            .and_then(Pinned::from_pidfd);
        drop(process);
        let Ok(process) = watching else {
            self.closed();
            return;
        };
        if !process.is(self.window.launcher, self.window.started) {
            self.closed();
            return;
        }
        let mut slot = self.attached.lock_recover();
        if let Some(attached) = slot.as_mut()
            && attached.watching.is_none()
        {
            let held = Arc::downgrade(self);
            let task = tokio::spawn(async move {
                process.exited().await;
                if let Some(page) = held.upgrade() {
                    page.closed();
                }
            });
            attached.watching = Some(task.abort_handle());
        }
        drop(slot);
    }

    /// The original window acknowledged this item's replacement host.
    #[must_use]
    pub fn confirmed(&self) -> bool {
        let mut held = self.attached.lock_recover();
        let Some(attached) = held.as_mut().filter(|slot| slot.memory.current()) else {
            return false;
        };
        attached.provisional = None;
        drop(held);
        true
    }

    /// An interrupted handover affects only an unconfirmed re-creation.
    /// Losing the link alone never ends an already established window.
    pub fn failed(self: &Arc<Self>) {
        self.end(true);
    }

    /// The original window closed or its pinned launcher exited.
    pub fn closed(self: &Arc<Self>) {
        self.end(false);
    }

    fn end(self: &Arc<Self>, failed_only: bool) {
        let mut held = self.attached.lock_recover();
        if failed_only && held.as_ref().is_none_or(|slot| slot.provisional.is_none()) {
            return;
        }
        let Some(mut slot) = held.take() else { return };
        drop(held);
        if slot.memory.clear().is_err() {
            tracing::warn!("the closed window no longer owns its page memory");
        }
        let pending = slot.provisional.take();
        drop(slot);
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        if let Ok(mut hosted) = workspace.try_lock() {
            self.release(&mut hosted.resources, pending);
            drop(hosted);
            return;
        }
        // A close cannot block the broker's dispatch. The memory is
        // already inactive. Check the registration again under the lock.
        let page = Arc::clone(self);
        tokio::spawn(async move {
            let mut hosted = workspace.lock().await;
            page.release(&mut hosted.resources, pending);
            drop(hosted);
        });
    }

    fn release(self: &Arc<Self>, resources: &mut Resources, pending: Option<Provisional>) {
        if resources
            .pages
            .0
            .get(&self.window.item)
            .is_some_and(|active| Arc::ptr_eq(active, self))
        {
            resources.pages.0.remove(&self.window.item);
            if let Some(pending) = pending {
                pending.discard(resources, &self.window);
            }
        }
    }
}
