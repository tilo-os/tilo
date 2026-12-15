//! A shell link decides which window can attach or close a page. The
//! workspace watches the actual launcher beyond this link's lifetime.
//! Only a restored window that accepted its page can keep a new record.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::sync::Arc;

use runtime_collab::wire::shell::{Adopt, LaunchKind};
use runtime_portal::process_link::page_item;
use tilo_app_id::apps::BROWSER;
use tilo_socket::peer::Pinned;
use tilo_workspace_service::workspaces::{PageWindow, RetainedPage};

use super::Shell;
use crate::shell::{PageLaunch, ShellLauncher};

const REFUSED: &str = "this shell has no matching live Browser window";
const UNCONFIRMED: &str = "this Browser window has no matching restore to confirm";
const CONFIRM_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);

/// The process pinned *by this link* must also be the one the daemon
/// already knows when an adoption reuses an existing ticket.
pub(super) fn adoption(adopt: &Adopt, fd: &OwnedFd) -> Option<u32> {
    if adopt.kind != LaunchKind::Package
        || adopt.app != BROWSER
        || adopt.windowless
        || adopt.window.is_none_or(|id| id == 0)
    {
        return None;
    }
    let pin = Pinned::from_pidfd(fd.try_clone().ok()?).ok()?;
    (pin.pid() == adopt.pid).then_some(adopt.pid)
}

/// A different link, even of the same seat, has a separate set of grants.
#[derive(Default)]
pub(super) struct Pages {
    grants: HashMap<u64, Rc<Grant>>,
}

struct Grant {
    pid: u32,
    workspace: String,
    original: u64,
    adopted: bool,
    watcher: RefCell<Option<tokio::task::JoinHandle<()>>>,
    windows: RefCell<HashMap<u64, Rc<Slot>>>,
    /// A later ordinary item can use the window, but a released window
    /// cannot restore another reading from before this daemon started.
    released: RefCell<HashSet<u64>>,
}

/// A close can cancel a pending store operation. A later attachment has a
/// different slot even if it reuses the same instance.
struct Slot {
    item: String,
    page: RefCell<Option<Arc<RetainedPage>>>,
    detached: tokio::sync::Notify,
    waiting: RefCell<Option<Waiting>>,
}

struct Waiting {
    started: u64,
    until: tilo_clock::time::Instant,
    timer: tokio::task::JoinHandle<()>,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.timer.abort();
    }
}

impl Slot {
    fn deadline(&self) -> Option<tilo_clock::time::Instant> {
        self.waiting.borrow().as_ref().map(|waiting| waiting.until)
    }

    /// A confirmed page still has an independent watcher in the store.
    /// Only an unconfirmed creation is retired on a lost connection.
    fn detach(&self) {
        self.detached.notify_one();
        drop(self.waiting.take());
        if let Some(page) = self.page.take() {
            page.failed();
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        // Also covers a cancelled shell task while its final check waits.
        self.detach();
    }
}

impl Drop for Grant {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.get_mut().take() {
            watcher.abort();
        }
    }
}

impl Pages {
    pub(super) fn admit(
        &mut self,
        launcher: &dyn ShellLauncher,
        ticket: u64,
        pid: u32,
        adopted: bool,
    ) {
        let Some(launch) = launcher.admitted(ticket) else {
            return;
        };
        let Some(original) = launch.window.filter(|id| *id != 0) else {
            return;
        };
        if ticket == 0
            || pid == 0
            || launch.app != BROWSER
            || launch.windowless
            || launch.workspace.is_empty()
            || launch.member.is_some()
        {
            return;
        }
        self.grants.entry(ticket).or_insert_with(|| {
            Rc::new(Grant {
                pid,
                workspace: launch.workspace,
                original,
                adopted,
                watcher: RefCell::default(),
                windows: RefCell::default(),
                released: RefCell::default(),
            })
        });
    }

    pub(super) fn ended(&mut self, ticket: u64) {
        if let Some(grant) = self.grants.remove(&ticket) {
            grant.detach();
        }
    }

    pub(super) fn disconnect(&mut self) {
        for (_, grant) in self.grants.drain() {
            grant.detach();
        }
    }
}

impl Grant {
    fn detach(&self) {
        for (_, slot) in self.windows.borrow_mut().drain() {
            slot.detach();
        }
    }

    fn release(&self, instance: u64) -> Result<(), String> {
        let slot = self.windows.borrow_mut().remove(&instance).ok_or(REFUSED)?;
        if self.adopted {
            self.released.borrow_mut().insert(instance);
        }
        slot.detached.notify_one();
        drop(slot.waiting.take());
        if let Some(page) = slot.page.take() {
            page.closed();
        }
        Ok(())
    }

    fn retire(&self, instance: u64, slot: &Rc<Slot>) -> bool {
        let mut windows = self.windows.borrow_mut();
        if !windows
            .get(&instance)
            .is_some_and(|current| Rc::ptr_eq(current, slot))
        {
            return false;
        }
        windows.remove(&instance);
        drop(windows);
        if self.adopted && (slot.waiting.borrow().is_some() || slot.page.borrow().is_some()) {
            self.released.borrow_mut().insert(instance);
        }
        slot.detach();
        true
    }

    fn wait_for_window(
        self: &Rc<Self>,
        instance: u64,
        slot: &Rc<Slot>,
        started: u64,
        until: tilo_clock::time::Instant,
    ) {
        let grant = Rc::downgrade(self);
        let tentative = Rc::downgrade(slot);
        let timer = tokio::task::spawn_local(async move {
            tokio::time::sleep_until(until.into()).await;
            if let (Some(grant), Some(slot)) = (grant.upgrade(), tentative.upgrade())
                && slot.deadline() == Some(until)
                && grant.retire(instance, &slot)
            {
                tracing::warn!("Browser's window did not confirm its restored page in time");
            }
        });
        slot.waiting.replace(Some(Waiting {
            started,
            until,
            timer,
        }));
    }

    fn awaiting(&self, instance: u64, item: &str) -> Result<Rc<Slot>, String> {
        self.windows
            .borrow()
            .get(&instance)
            .filter(|slot| {
                slot.item == item
                    && slot
                        .deadline()
                        .is_some_and(|until| until > tilo_clock::now())
            })
            .cloned()
            .ok_or_else(|| UNCONFIRMED.into())
    }

    fn of(shell: &Shell, ticket: u64) -> Result<Rc<Self>, String> {
        let device = shell.services.workspaces.signing_device();
        let scope = &device.cert.capabilities;
        if shell.link.ended().is_some()
            || shell
                .seat
                .is_none_or(|seat| !shell.services.links.live(seat))
        {
            return Err("this shell has no matching live Browser window on its seat".into());
        }
        if shell.caller.person != shell.services.workspaces.device_person()
            || device.cert.user_public_key != shell.caller.person
            || scope.agent.is_some()
            || scope.workspace.is_some()
            || scope.records.is_some()
            || scope.placing.is_some()
            || shell.broker.state.placement.get().is_some()
        {
            return Err("only the device owner's local shell may retain a Browser page".into());
        }
        shell
            .pages
            .borrow()
            .grants
            .get(&ticket)
            .cloned()
            .ok_or_else(|| "Browser's launch was not admitted on this shell link".into())
    }

    fn watch(self: &Rc<Self>, shell: &Shell, ticket: u64, process: Pinned) {
        if self.watcher.borrow().is_some() {
            return;
        }
        let pages = Rc::downgrade(&shell.pages);
        let grant = Rc::downgrade(self);
        let watcher = tokio::task::spawn_local(async move {
            process.exited().await;
            if let (Some(pages), Some(grant)) = (pages.upgrade(), grant.upgrade()) {
                let mut pages = pages.borrow_mut();
                if pages
                    .grants
                    .get(&ticket)
                    .is_some_and(|held| Rc::ptr_eq(held, &grant))
                {
                    pages.ended(ticket);
                }
            }
        });
        self.watcher.replace(Some(watcher));
    }

    /// The package's signed surface and process record are read off the
    /// broker's loop. Neither the launch nor this link may change meanwhile.
    #[allow(clippy::future_not_send, reason = "one shell on the broker's LocalSet")]
    async fn verified(self: &Rc<Self>, shell: &Shell, ticket: u64) -> Result<PageLaunch, String> {
        let launcher = super::launcher(&shell.services)?;
        let launch = tokio::task::spawn_blocking(move || launcher.page_launch(ticket))
            .await
            .map_err(|_| "Browser's launch verification stopped")??;
        if !Rc::ptr_eq(self, &Self::of(shell, ticket)?)
            || launch.workspace != self.workspace
            || launch.window != self.original
            || launch.process.pid() != self.pid
            || !launch.process.alive()
        {
            return Err(REFUSED.into());
        }
        Ok(launch)
    }
}

/// The reservation is withdrawn on cancellation or failure. Close and
/// replacement both compare the slot before touching the registration.
struct Pending {
    grant: Rc<Grant>,
    instance: u64,
    slot: Rc<Slot>,
    installed: bool,
}

impl Pending {
    fn reserve(grant: Rc<Grant>, instance: u64, item: &str, restore: bool) -> Result<Self, String> {
        if instance == 0
            || !page_item(item)
            || (restore && (!grant.adopted || grant.released.borrow().contains(&instance)))
        {
            return Err(REFUSED.into());
        }
        let slot = Rc::new(Slot {
            item: item.to_owned(),
            page: RefCell::default(),
            detached: tokio::sync::Notify::new(),
            waiting: RefCell::default(),
        });
        match grant.windows.borrow_mut().entry(instance) {
            std::collections::hash_map::Entry::Occupied(_) => return Err(REFUSED.into()),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Rc::clone(&slot));
            }
        }
        Ok(Self {
            grant,
            instance,
            slot,
            installed: false,
        })
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.installed {
            self.grant.retire(self.instance, &self.slot);
        }
    }
}

#[allow(clippy::future_not_send, reason = "one shell on the broker's LocalSet")]
pub(super) async fn retain(
    shell: &Shell,
    ticket: u64,
    instance: u64,
    item: String,
    memory: File,
    restore: bool,
) -> Result<(), String> {
    let grant = Grant::of(shell, ticket)?;
    let reads = shell
        .broker
        .state
        .records()
        .ok_or("Browser's record reader is unavailable")?;
    let mut pending = Pending::reserve(grant, instance, &item, restore)?;
    let grant = &pending.grant;
    let attach = async {
        let before = grant.verified(shell, ticket).await?;
        grant.watch(shell, ticket, before.process.clone());
        let window = PageWindow {
            workspace: grant.workspace.clone(),
            item,
            instance,
            launcher: grant.pid,
            started: before.started,
            person: shell.caller.person,
            epoch: shell.services.links.epoch(),
        };
        let page = shell
            .services
            .workspaces
            .retain_page(window, memory, restore, reads)
            .await?;
        page.watch_launcher(before.process.clone());
        // A close during the final check must clear exactly this reading.
        pending.slot.page.replace(Some(page));
        let after = tokio::time::timeout(CONFIRM_WITHIN, grant.verified(shell, ticket))
            .await
            .map_err(|_| "Browser's final launch check timed out")??;
        if !before.process.alive() || before.started != after.started {
            return Err(REFUSED.to_owned());
        }
        Ok(before.started)
    };
    let started = tokio::select! {
        biased;
        () = pending.slot.detached.notified() => return Err(REFUSED.into()),
        result = attach => result?,
    };
    if restore {
        let now = tilo_clock::now();
        grant.wait_for_window(
            instance,
            &pending.slot,
            started,
            now.checked_add(CONFIRM_WITHIN).unwrap_or(now),
        );
    }
    pending.installed = true;
    Ok(())
}

/// Confirmation belongs to the exact slot offered to this renderer. A
/// close, timeout or new attempt while revalidating cannot confirm it.
#[allow(clippy::future_not_send, reason = "one shell on the broker's LocalSet")]
pub(super) async fn confirm(
    shell: &Shell,
    ticket: u64,
    instance: u64,
    item: &str,
) -> Result<(), String> {
    let grant = Grant::of(shell, ticket)?;
    let slot = grant.awaiting(instance, item)?;
    let checked = grant.verified(shell, ticket).await;
    if !Rc::ptr_eq(&slot, &grant.awaiting(instance, item)?) {
        return Err(UNCONFIRMED.into());
    }
    let waiting = slot.waiting.take().ok_or(UNCONFIRMED)?;
    let verified = checked.and_then(|launch| {
        (launch.started == waiting.started)
            .then_some(())
            .ok_or_else(|| REFUSED.to_owned())
    });
    if let Err(reason) = verified {
        grant.retire(instance, &slot);
        return Err(reason);
    }
    let confirmed = slot
        .page
        .borrow()
        .as_ref()
        .is_some_and(|page| page.confirmed());
    if !confirmed {
        grant.retire(instance, &slot);
        return Err("Browser's restored record changed before confirmation".into());
    }
    Ok(())
}

pub(super) fn release(shell: &Shell, ticket: u64, instance: u64) -> Result<(), String> {
    Grant::of(shell, ticket)?.release(instance)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adopted() -> Rc<Grant> {
        Rc::new(Grant {
            pid: std::process::id(),
            workspace: "workspace".into(),
            original: 5,
            adopted: true,
            watcher: RefCell::default(),
            windows: RefCell::default(),
            released: RefCell::default(),
        })
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_browser_confirmation_expires_with_its_own_attempt() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let grant = adopted();
                let first = Pending::reserve(Rc::clone(&grant), 5, "root-pages/a", true).unwrap();
                assert!(
                    grant.awaiting(5, "root-pages/a").is_err(),
                    "an early acknowledgment"
                );
                let sibling = Pending::reserve(Rc::clone(&grant), 6, "root-pages/b", true).unwrap();
                let now = tilo_clock::now();
                grant.wait_for_window(
                    6,
                    &sibling.slot,
                    13,
                    now.checked_add(CONFIRM_WITHIN).unwrap(),
                );
                assert!(grant.awaiting(6, "root-pages/a").is_err());
                grant.wait_for_window(5, &first.slot, 13, now);
                tokio::time::timeout(tilo_test_env::hang_bound(), first.slot.detached.notified())
                    .await
                    .unwrap();
                assert!(grant.awaiting(5, "root-pages/a").is_err());
                assert!(Pending::reserve(Rc::clone(&grant), 5, "root-pages/a", true).is_err());
                let next = Pending::reserve(Rc::clone(&grant), 5, "root-pages/a", false).unwrap();
                assert!(!grant.retire(5, &first.slot), "a late timer");
                assert!(grant.awaiting(5, "root-pages/a").is_err());
                assert!(grant.awaiting(6, "root-pages/b").is_ok());
                grant.release(next.instance).unwrap();
                grant.detach();
                assert!(grant.awaiting(6, "root-pages/b").is_err());
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn closing_a_pending_page_cannot_detach_another_window_or_a_later_item() {
        let grant = adopted();
        let first = Pending::reserve(Rc::clone(&grant), 5, "root-pages/a", true).unwrap();
        let sibling = Pending::reserve(Rc::clone(&grant), 6, "root-pages/b", true).unwrap();
        assert!(Pending::reserve(Rc::clone(&grant), 5, "root-pages/c", false).is_err());
        grant.release(5).unwrap();
        first.slot.detached.notified().await;
        assert!(Pending::reserve(Rc::clone(&grant), 5, "root-pages/a", true).is_err());
        let next = Pending::reserve(Rc::clone(&grant), 5, "root-pages/c", false).unwrap();
        drop(first);
        grant.release(5).unwrap();
        next.slot.detached.notified().await;
        assert!(grant.release(5).is_err());
        grant.detach();
        sibling.slot.detached.notified().await;
        assert!(grant.release(6).is_err());
    }
}
