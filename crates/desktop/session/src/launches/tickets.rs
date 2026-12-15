//! A daemon numbers launches from scratch. A session therefore keeps its own launch ids
//! across links and resolves each to a daemon ticket only on the link that issued it.

use std::collections::BTreeMap;
use std::os::fd::OwnedFd;
use std::sync::{Arc, MutexGuard};

use runtime_collab::wire::shell::{Adopt, LaunchAsk, LaunchKind, LaunchOrder, OrderCommand};
use runtime_collab::{ShellClient, ShellLink};
use tilo_lock::MutexRecover as _;
use tokio::sync::watch;

use super::{Ahead, LINK_ENDED, Launch, Launches, start_time};

/// Only a package the shell asked to run for its own person may be adopted as that person.
/// An order alone omits who asked for it and cannot prove this.
pub(super) struct Ordinary {
    app: String,
    workspace: String,
    instance: u64,
}

impl Ordinary {
    fn of(ask: &LaunchAsk, order: &LaunchOrder) -> Option<Self> {
        let instance = ask.window.filter(|window| *window != 0)?;
        let OrderCommand::Package(command) = &order.command else {
            return None;
        };
        (ask.kind == LaunchKind::Package
            && ask.member.is_none()
            && !ask.visitor
            && !ask.windowless
            && !ask.workspace.is_empty()
            && order.app == ask.app
            && order.workspace == ask.workspace
            && order.window == Some(instance)
            && !order.windowless
            && !command.visitor
            && command.open == ask.open)
            .then(|| Self {
                app: ask.app.clone(),
                workspace: ask.workspace.clone(),
                instance,
            })
    }

    pub(super) fn bind(
        &self,
        launch: &mut Launch,
        generation: u64,
        recorded: watch::Receiver<Option<bool>>,
    ) {
        if launch.sandboxed
            && !launch.windowless
            && !launch.every_workspace
            && launch.app == self.app
            && launch.workspace == self.workspace
        {
            launch.original = Some(Original {
                instance: self.instance,
                generation,
                recorded,
                page_launcher: None,
            });
        }
    }
}

#[derive(Clone)]
pub(super) struct Original {
    instance: u64,
    generation: u64,
    recorded: watch::Receiver<Option<bool>>,
    page_launcher: Option<Arc<OwnedFd>>,
}

pub(super) struct Ticket {
    pub number: u64,
    /// A launch decided ahead is assigned a window only when the person opens it.
    pub window: Option<u64>,
    pub ordinary: Option<Ordinary>,
    pub admission: Admission,
}

#[derive(Clone)]
pub(super) enum Admission {
    Ordered,
    Recording(watch::Receiver<Option<bool>>),
    Adopted,
    /// A run with no process of the shell's spends its ticket on one connection.
    Hosted,
}

#[derive(Default)]
pub(super) struct Decisions {
    generation: u64,
    next: u64,
    pub ahead: Ahead,
    pub ordered: Vec<LaunchOrder>,
    pub issued: BTreeMap<u64, Ticket>,
    pub processes: BTreeMap<u32, u64>,
}

impl Decisions {
    fn follow(&mut self, generation: u64) {
        if self.generation != generation {
            *self = Self {
                generation,
                next: self.next,
                ..Self::default()
            };
        }
    }

    fn issue(&mut self, ticket: Ticket) -> u64 {
        self.next = self.next.wrapping_add(1);
        self.issued.insert(self.next, ticket);
        self.next
    }

    /// Keep the daemon's decision and hand the rest of the session its local id.
    pub fn keep(
        &mut self,
        mut order: LaunchOrder,
        ask: Option<&LaunchAsk>,
        ahead: bool,
    ) -> LaunchOrder {
        order.ticket = self.issue(Ticket {
            number: order.ticket,
            window: if ahead { order.window } else { None },
            ordinary: ask.and_then(|ask| Ordinary::of(ask, &order)),
            admission: if ask.is_some_and(|ask| ask.kind == LaunchKind::Hosted) {
                Admission::Hosted
            } else {
                Admission::Ordered
            },
        });
        order
    }

    pub fn adopted(&mut self, pid: u32, number: u64) {
        let id = self.issue(Ticket {
            number,
            window: None,
            ordinary: None,
            admission: Admission::Adopted,
        });
        self.processes.insert(pid, id);
    }

    pub fn forget(&mut self, id: u64) {
        self.processes.retain(|_, ticket| *ticket != id);
        self.issued.remove(&id);
    }
}

impl Launches {
    /// Only the process of a person's own Browser package can ever
    /// request a new service line. Visitor and delegated opens lack
    /// this original decision.
    pub(crate) fn keep_page_launcher(&self, pid: u32, control: OwnedFd) {
        if let Some(launch) = self.started.lock_recover().get_mut(&pid)
            && launch.app == tilo_app_id::apps::BROWSER
            && let Some(original) = launch.original.as_mut()
            && original.page_launcher.is_none()
        {
            original.page_launcher = Some(Arc::new(control));
        }
    }

    /// Check a registered launch directly, without looking up a process
    /// tree on the UI thread. The socket checks the live process again.
    pub(crate) fn has_current_launch(&self, pid: u32) -> bool {
        self.linked_generation()
            .and_then(|generation| self.decisions_on(generation))
            .is_some_and(|decisions| decisions.processes.contains_key(&pid))
    }

    pub(crate) fn linked_generation(&self) -> Option<u64> {
        let shell = self.shell.get()?;
        (shell.link_status() == ShellLink::Linked).then(|| shell.generation())
    }

    /// Check the standing generation under the same lock as the decisions. A late answer
    /// from an earlier generation cannot bring back its tickets or finish a newer request.
    pub(super) fn decisions_on(&self, generation: u64) -> Option<MutexGuard<'_, Decisions>> {
        let mut decisions = self.decisions.lock_recover();
        if self.linked_generation() != Some(generation) {
            return None;
        }
        decisions.follow(generation);
        Some(decisions)
    }

    /// Resolve a session launch id after the daemon has bound its process. Both the ticket and
    /// the descriptors naming that process travel on the returned link alone.
    pub(crate) async fn recorded_ticket(
        &self,
        generation: u64,
        id: u64,
    ) -> Option<(ShellClient, u64)> {
        let admission = self
            .decisions_on(generation)?
            .issued
            .get(&id)?
            .admission
            .clone();
        match admission {
            Admission::Ordered => return None,
            Admission::Recording(mut waiting) => {
                if *waiting.wait_for(Option::is_some).await.ok()? != Some(true) {
                    return None;
                }
            }
            Admission::Adopted | Admission::Hosted => {}
        }
        let shell = self.shell.get()?.for_generation(generation)?;
        let mut decisions = self.decisions_on(generation)?;
        let ticket = decisions.issued.get(&id)?;
        let number = ticket.number;
        if matches!(ticket.admission, Admission::Hosted) {
            decisions.forget(id);
        }
        drop(decisions);
        Some((shell, number))
    }

    /// The original tab whose process the daemon accepted. Later windows never change it.
    pub(crate) fn recoverable_window(&self, pid: u32, app: &str, workspace: &str) -> Option<u64> {
        self.original(pid, app, workspace)
            .map(|(_, original)| original.instance)
    }

    fn original(&self, pid: u32, app: &str, workspace: &str) -> Option<(u64, Original)> {
        let (start, original) = {
            let started = self.started.lock_recover();
            let launch = started.get(&pid)?;
            if !launch.sandboxed
                || launch.windowless
                || launch.every_workspace
                || launch.app != app
                || launch.workspace != workspace
            {
                return None;
            }
            let held = (launch.start, launch.original.clone()?);
            drop(started);
            held
        };
        let confirmed = *original.recorded.borrow() == Some(true);
        (confirmed && start_time(pid) == Some(start)).then_some((start, original))
    }

    /// Have the new daemon decide and bind the ordinary launch again. The original open
    /// and any input on that window ended with their original calls.
    pub(crate) async fn readopt_window(
        &self,
        generation: u64,
        pid: u32,
        app: &str,
        workspace: &str,
        instance: u64,
    ) -> Result<Option<Arc<OwnedFd>>, String> {
        const GONE: &str = "the original package window is no longer available";
        let shell = self
            .shell
            .get()
            .and_then(|shell| shell.for_generation(generation))
            .ok_or(LINK_ENDED)?;
        let pinned = tilo_app_launch::kept::pidfd(pid).ok_or(GONE)?;
        let (start, original) = self.original(pid, app, workspace).ok_or(GONE)?;
        if original.instance != instance || original.generation == generation {
            return Err(GONE.to_owned());
        }
        let adopt = Adopt {
            app: app.to_owned(),
            workspace: workspace.to_owned(),
            kind: LaunchKind::Package,
            window: Some(instance),
            windowless: false,
            pid,
            process: 0,
        };
        let ticket = tokio::time::timeout(super::DECISION_WAIT, shell.adopt(adopt, pinned))
            .await
            .map_err(|_| "the device did not decide the running window's launch")?
            .map_err(|error| error.to_string())?;
        if start_time(pid) != Some(start) {
            return Err(GONE.to_owned());
        }
        let mut decisions = self.decisions_on(generation).ok_or(LINK_ENDED)?;
        let started = self.started.lock_recover();
        let same = started
            .get(&pid)
            .and_then(|launch| launch.original.as_ref())
            .ok_or(GONE)?;
        if !original.recorded.same_channel(&same.recorded) {
            return Err(GONE.to_owned());
        }
        decisions.adopted(pid, ticket);
        drop(started);
        drop(decisions);
        Ok(original.page_launcher)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
