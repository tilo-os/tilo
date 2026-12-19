//! Who starts a launch's process once the daemon decided it, and the record each launch is
//! admitted by.
//!
//! The daemon decides every launch: before any process exists it checks the app is installed,
//! the workspace is served here and the launch's kind may start, and records the launch under a
//! ticket ([`Tickets`]). Then the launch is executed. Where the daemon runs as the person's own
//! account (macOS, a developer's machine, a nested session) it starts the process itself. On Tilo
//! OS it runs as the device's own account, which cannot start a process as the person, reach
//! their display or see their processes: there a launch that shows a window is ordered of the
//! seat's shell ([`SeatOrders`]), which starts it as the person, held, and reports the process
//! back before letting it go on. An app's held connection needs no display and outlives any
//! person's session: the device's app host starts it ([`runtime_portal::app_host`]), as an
//! unprivileged account of its own, never as the device's. A daemon of the person's own account
//! orders a window of the seat's shell too while one follows its orders: the shell holds the
//! display and what the person gave the app (the files they chose for it, the devices they
//! allowed it), so a window gets the same grants whoever asked for it. Either way a connection
//! is admitted from the daemon's record, by its ticket, never from what the process or the shell
//! says it is.
//!
//! The shell reports what became of each launch it started ([`LaunchEvent`]): the phases of its
//! start, the processes its windows came from, its memory tier and how it ended. The daemon keeps
//! them on the launch's record. A process the shell holds that no order of this link started (a
//! kept app it takes back after the desktop restarted in place, a window it draws itself) is
//! adopted: decided as any launch, and bound to its ticket.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use app_catalogue::apps::InstalledApp;
use runtime_collab::wire::shell::{
    Adopt, HostEntry, HostKind, LaunchAsk, LaunchEnd, LaunchEvent, LaunchKind, LaunchOrder,
    MemoryTier, OrderCommand,
};
use tilo_app_host::shell::AdmittedLaunch;
use tilo_lock::MutexRecover as _;

/// Who starts a decided package launch's process. A host app's is always started by the seat's
/// shell, which holds the person's display and keeps their windows across a restart; this daemon
/// resolves no desktop entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Executor {
    /// This daemon, which runs as the person's own account.
    Local,
    /// The seat's shell, for every launch that shows a window: this daemon runs as the device's
    /// own account.
    Seat,
}

impl Executor {
    /// The executor of the daemon serving the profile at `profile`: the seat's shell for the
    /// computer's own daemon on a computer whose daemon is the system's, this daemon otherwise.
    pub(crate) fn of_daemon(profile: &std::path::Path) -> Self {
        if crate::daemon_args::serves_the_computer(profile) {
            Self::Seat
        } else {
            Self::Local
        }
    }
}

/// The launches ordered of the seat's shell that it has not taken yet.
#[derive(Default)]
pub(crate) struct SeatOrders {
    waiting: Mutex<VecDeque<LaunchOrder>>,
    ordered: tokio::sync::Notify,
}

impl SeatOrders {
    /// Order `order` of the seat's shell.
    fn order(&self, order: LaunchOrder) {
        self.waiting.lock_recover().push_back(order);
        self.ordered.notify_one();
    }

    /// How many orders wait, without waiting for one.
    #[cfg(test)]
    pub(crate) fn waiting_now(&self) -> usize {
        self.waiting.lock_recover().len()
    }

    /// The orders waiting, once there is one.
    pub(crate) async fn take(self: Arc<Self>) -> Vec<LaunchOrder> {
        loop {
            let ordered = self.ordered.notified();
            let waiting: Vec<LaunchOrder> = self.waiting.lock_recover().drain(..).collect();
            if !waiting.is_empty() {
                return waiting;
            }
            ordered.await;
        }
    }
}

/// What a launch starts, as the daemon recorded it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Package,
    Host(HostKind),
    /// One of the system image's own apps, which its shell runs as a surface of its own.
    Session,
}

/// Where a recorded launch's process stands.
enum Process {
    /// Decided, its process not started yet.
    Ordered,
    /// Started by this daemon.
    Here,
    /// A shell's run that shows nothing, which the device's tilolang host runs
    /// ([`LaunchKind::Hosted`]): running once decided, and spent by the one connection it vouches
    /// for.
    Hosted,
    /// Started by the seat's shell as the pid it named, pinned by the pidfd it handed over.
    Seat {
        pid: u32,
        #[cfg_attr(
            not(target_os = "linux"),
            expect(dead_code, reason = "held: it pins the process while the launch runs")
        )]
        pinned: Arc<runtime_portal::descriptors::Owned>,
    },
}

/// One launch the daemon decided.
struct Ticketed {
    app: String,
    workspace: String,
    window: Option<u64>,
    windowless: bool,
    visitor: bool,
    member: Option<String>,
    kind: Kind,
    process: Process,
    /// What the shell that started it said became of it.
    seen: Seen,
}

impl Ticketed {
    /// A launch of the person's own Browser window, as decided by the daemon.
    /// A private page may still be opened in it. This alone never selects a profile.
    fn browser_window(&self) -> Option<u64> {
        self.window.filter(|&id| {
            id != 0
                && self.kind == Kind::Package
                && self.app == tilo_app_id::apps::BROWSER
                && !self.workspace.is_empty()
                && !self.windowless
                && !self.visitor
                && self.member.is_none()
        })
    }
}

/// What the shell that started a launch reported of it ([`LaunchEvent`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    /// Each phase of its start, with how long after it was asked for it was reached.
    pub(crate) phases: Vec<(String, u64)>,
    /// The processes its windows came from.
    pub(crate) windows: Vec<u32>,
    /// The memory tier it runs in.
    pub(crate) tier: Option<MemoryTier>,
}

/// The launches this daemon decided, by ticket.
#[derive(Default)]
pub(crate) struct Tickets {
    next: std::sync::atomic::AtomicU64,
    decided: Mutex<HashMap<u64, Ticketed>>,
}

impl Tickets {
    /// Record a launch of `app` in `workspace`, decided now, and answer its ticket.
    pub(crate) fn decide(
        &self,
        app: &str,
        workspace: &str,
        (window, windowless, member, visitor): (Option<u64>, bool, Option<String>, bool),
        kind: Kind,
    ) -> u64 {
        let ticket = self
            .next
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .wrapping_add(1);
        self.decided.lock_recover().insert(
            ticket,
            Ticketed {
                app: app.to_owned(),
                workspace: workspace.to_owned(),
                window,
                windowless,
                visitor,
                member,
                kind,
                process: Process::Ordered,
                seen: Seen::default(),
            },
        );
        ticket
    }

    /// How many launches are recorded now: a refused adopt leaves none behind.
    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.decided.lock_recover().len()
    }

    /// The launch the seat's shell started as `pid` for `app` in `workspace` and `window`, while
    /// it runs: what a process the shell adopts again keeps.
    fn seat_launch_of(
        &self,
        pid: u32,
        app: &str,
        workspace: &str,
        window: Option<u64>,
    ) -> Option<u64> {
        self.decided
            .lock_recover()
            .iter()
            .find(|(_, launch)| {
                matches!(launch.process, Process::Seat { pid: at, .. } if at == pid)
                    && launch.app == app
                    && launch.workspace == workspace
                    && launch.window == window
            })
            .map(|(ticket, _)| *ticket)
    }

    /// Keep `event` on the launch `ticket` a shell started, and answer how it ended when it did:
    /// its app, its end, and whether a process ever ran it.
    ///
    /// # Errors
    /// No launch with that ticket runs.
    fn seen(
        &self,
        ticket: u64,
        event: LaunchEvent,
    ) -> Result<Option<(String, LaunchEnd, bool)>, String> {
        let mut decided = self.decided.lock_recover();
        let launch = decided
            .get_mut(&ticket)
            .ok_or_else(|| format!("no launch {ticket} runs"))?;
        // An order the shell never started ends all the same; nothing else is seen of it.
        if matches!(launch.process, Process::Ordered) && !matches!(event, LaunchEvent::Ended(_)) {
            return Err(format!("launch {ticket} has not started"));
        }
        match event {
            LaunchEvent::Phase { phase, after_ms } => launch.seen.phases.push((phase, after_ms)),
            LaunchEvent::Window { pid } => {
                if !launch.seen.windows.contains(&pid) {
                    launch.seen.windows.push(pid);
                }
            }
            LaunchEvent::Tier(tier) => launch.seen.tier = Some(tier),
            LaunchEvent::Ended(end) => {
                let app = launch.app.clone();
                let ran = !matches!(launch.process, Process::Ordered);
                decided.remove(&ticket);
                drop(decided);
                return Ok(Some((app, end, ran)));
            }
        }
        drop(decided);
        Ok(None)
    }

    /// What the shell reported of the launch `ticket`.
    #[cfg(test)]
    pub(crate) fn seen_of(&self, ticket: u64) -> Option<Seen> {
        self.decided
            .lock_recover()
            .get(&ticket)
            .map(|launch| launch.seen.clone())
    }

    /// The launch `ticket` runs here, as the process [`super::Launched`] recorded for it.
    pub(crate) fn here(&self, ticket: u64) {
        if let Some(decided) = self.decided.lock_recover().get_mut(&ticket) {
            decided.process = Process::Here;
        }
    }

    /// The launch `ticket` is a shell's run that shows nothing, which the device's tilolang
    /// host runs: no process is started for it, and it admits its one connection.
    fn hosted(&self, ticket: u64) {
        if let Some(decided) = self.decided.lock_recover().get_mut(&ticket) {
            decided.process = Process::Hosted;
        }
    }

    /// The app and workspace of the ordered launch `ticket` when it shows a window but was decided
    /// before its tab existed: what is checked again before an open binds its window to it.
    fn decided_ahead(&self, ticket: u64) -> Option<(String, String)> {
        self.decided
            .lock_recover()
            .get(&ticket)
            .filter(|launch| {
                matches!(launch.process, Process::Ordered)
                    && launch.window.is_none()
                    && !launch.windowless
            })
            .map(|launch| (launch.app.clone(), launch.workspace.clone()))
    }

    /// The seat's shell started the ordered launch `ticket` as `pid`, pinned by `pinned`, showing
    /// `window` when it names one: a launch decided before its tab existed takes that window.
    ///
    /// # Errors
    /// No ordered launch with that ticket waits for its process, or it is another window's.
    fn seat_started(
        &self,
        ticket: u64,
        (pid, window): (u32, Option<u64>),
        pinned: Arc<runtime_portal::descriptors::Owned>,
    ) -> Result<(), String> {
        let mut decided = self.decided.lock_recover();
        let launch = decided
            .get_mut(&ticket)
            .ok_or_else(|| format!("no launch {ticket} was ordered of this shell"))?;
        if !matches!(launch.process, Process::Ordered) {
            return Err(format!("launch {ticket} has started already"));
        }
        match (window, launch.window) {
            (None, _) => {}
            (Some(window), Some(decided)) if window == decided => {}
            (Some(window), None) if !launch.windowless => launch.window = Some(window),
            (Some(window), _) => {
                return Err(format!("launch {ticket} shows no window {window}"));
            }
        }
        launch.process = Process::Seat { pid, pinned };
        drop(decided);
        Ok(())
    }

    /// Forget the launch `ticket`: its process ended, or never started.
    pub(crate) fn forget(&self, ticket: u64) {
        self.decided.lock_recover().remove(&ticket);
    }

    /// Forget each launch of `tickets` whose process was never reported: the shell that would
    /// have started it is gone.
    fn forget_unstarted(&self, tickets: &[u64]) {
        self.decided.lock_recover().retain(|ticket, launch| {
            !(tickets.contains(ticket) && matches!(launch.process, Process::Ordered))
        });
    }

    /// What the launch `ticket` was recorded as, once its process runs. A hosted run's
    /// ticket admits one connection, and is spent by it.
    pub(crate) fn admitted(&self, ticket: u64) -> Option<AdmittedLaunch> {
        let mut decided = self.decided.lock_recover();
        let launch = decided.get(&ticket)?;
        let spent = match launch.process {
            Process::Ordered => return None,
            Process::Hosted => true,
            Process::Here | Process::Seat { .. } => false,
        };
        let admitted = AdmittedLaunch {
            app: launch.app.clone(),
            workspace: launch.workspace.clone(),
            window: launch.window,
            windowless: launch.windowless,
            member: launch.member.clone(),
        };
        if spent {
            decided.remove(&ticket);
        }
        drop(decided);
        Some(admitted)
    }

    /// What the launch `ticket` starts.
    #[cfg(test)]
    pub(crate) fn kind(&self, ticket: u64) -> Option<Kind> {
        self.decided
            .lock_recover()
            .get(&ticket)
            .map(|launch| launch.kind)
    }
}

impl super::Apps {
    /// Does the exact window the shell started for this ticket still own the
    /// connection? A native part, a task, a descendant or a replacement process
    /// gets no page access from sharing the Browser package's name.
    pub(crate) fn has_browser_window(&self, ticket: u64, workspace: &str, pid: u32) -> bool {
        if ticket == 0 || pid == 0 || !self.launches_into(workspace) {
            return false;
        }
        let admitted = self.tickets.decided.lock_recover().get(&ticket).is_some_and(|launch| {
            launch.browser_window().is_some()
                && launch.workspace == workspace
                && matches!(launch.process, Process::Seat { pid: started, .. } if started == pid)
        });
        // The end watcher may still hold an earlier ticket for the same process.
        // Only the current launch record can vouch for the connection.
        admitted
            && self
                .launched
                .0
                .lock_recover()
                .get(&pid)
                .is_some_and(|record| {
                    record.ticket == ticket
                        && record.app == tilo_app_id::apps::BROWSER
                        && record.workspace == workspace
                        && !record.no_window
                        && !record.connection
                        && record.process.is(pid)
                })
    }

    /// Decide `ask`, the person's launch: refused before any process exists unless the app is
    /// installed, the workspace is served here and the launch's kind may start; recorded
    /// otherwise, and its ticket answered.
    ///
    /// # Errors
    /// Why the launch is refused.
    pub(crate) fn decide(&self, ask: &LaunchAsk) -> Result<u64, String> {
        self.decide_resolved(ask).map(|(ticket, _)| ticket)
    }

    /// [`Self::decide`], with the installed package it checked for a package launch: the order
    /// made right after needs it, and reading the device's catalogue again for it is work an open
    /// would pay twice.
    fn decide_resolved(&self, ask: &LaunchAsk) -> Result<(u64, Option<InstalledApp>), String> {
        let (kind, package) = match &ask.kind {
            LaunchKind::Package => {
                if !self.launches_into(&ask.workspace) {
                    return Err(self.not_launched_into(&ask.workspace));
                }
                let app = if ask.windowless {
                    self.installed_app(&ask.app)?
                } else {
                    self.launchable(&ask.app)?
                };
                (Kind::Package, Some(app))
            }
            LaunchKind::Host { kind, entry } => {
                host_may_launch(self, ask, entry)?;
                (Kind::Host(*kind), None)
            }
            LaunchKind::Session => {
                session_may_launch(&ask.app)?;
                (Kind::Session, None)
            }
            // It runs the app's own code in the device's tilolang host, where the
            // daemon's own calls that show nothing run it: only an installed tilolang app's, in a
            // workspace served here, and never with a window.
            LaunchKind::Hosted => {
                if !self.launches_into(&ask.workspace) {
                    return Err(self.not_launched_into(&ask.workspace));
                }
                let app = self.installed_app(&ask.app)?;
                if !ask.windowless || !crate::device::package_runs::runs_in_process(&ask.app) {
                    return Err(format!(
                        "{} has no run that shows nothing in this device's tilolang host",
                        ask.app
                    ));
                }
                (Kind::Package, Some(app))
            }
        };
        let ticket = self.tickets.decide(
            &ask.app,
            &ask.workspace,
            (ask.window, ask.windowless, ask.member.clone(), ask.visitor),
            kind,
        );
        Ok((ticket, package))
    }

    /// Decide `ask`, the person's own launch, and answer the order their shell starts it by: the
    /// shell runs as the person and holds their display, so it starts what it asks for itself in
    /// either shape of daemon, and only what the daemon decided.
    ///
    /// # Errors
    /// Why the launch is refused.
    pub(crate) fn order_for_shell(&self, ask: &LaunchAsk) -> Result<LaunchOrder, String> {
        let (ticket, package) = self.decide_resolved(ask)?;
        let order = self
            .order(ticket, ask, package.as_ref())
            .inspect_err(|_| self.tickets.forget(ticket))?;
        // A hosted run has no process for the shell to start: it runs once handed to the
        // device's tilolang host, and its connection reaches the daemon as the shell makes it.
        if matches!(ask.kind, LaunchKind::Hosted) {
            self.tickets.hosted(ticket);
        }
        Ok(order)
    }

    /// Decide `ask`, a launch the daemon makes for another caller (an app's, an agent's), and
    /// have its process started: here, or by the seat's shell for a host app, and for a launch
    /// that shows a window on a daemon that runs as the device's own account. The launch's
    /// ticket.
    ///
    /// # Errors
    /// The launch is refused, or its process could not be started here.
    pub(crate) fn launch_asked(&self, ask: &LaunchAsk) -> Result<u64, String> {
        // A hosted run is a shell's: the daemon runs its own calls that show nothing in its
        // tilolang host directly.
        if matches!(ask.kind, LaunchKind::Hosted) {
            return Err(format!(
                "{} is a run a shell hands to the device's tilolang host",
                ask.app
            ));
        }
        let (ticket, package) = self.decide_resolved(ask)?;
        // A daemon of the device's own account starts no window: the seat's shell holds the
        // person's display and their grants.
        let ordered = matches!(ask.kind, LaunchKind::Host { .. })
            || (!ask.windowless && self.executor == Executor::Seat);
        let executed = if ordered {
            self.order(ticket, ask, package.as_ref())
                .map(|order| self.orders.order(order))
        } else {
            let shows = if ask.windowless {
                super::Shows::Nothing
            } else {
                super::Shows::Window
            };
            self.start_ticketed(
                ticket,
                &ask.app,
                &ask.workspace,
                (shows, ask.open.as_deref(), ask.window),
            )
        };
        if let Err(error) = executed {
            self.tickets.forget(ticket);
            return Err(error);
        }
        Ok(ticket)
    }

    /// The order the seat's shell starts the decided launch `ticket` by: a package's command
    /// built here from its signed manifest, a host app's entry for the shell to resolve.
    fn order(
        &self,
        ticket: u64,
        ask: &LaunchAsk,
        package: Option<&InstalledApp>,
    ) -> Result<LaunchOrder, String> {
        let (command, title) = match &ask.kind {
            LaunchKind::Package => (
                OrderCommand::Package(self.package_command(ask, package)?),
                package.map_or_else(
                    || self.display_name(&ask.app),
                    |package| package.display_name.clone(),
                ),
            ),
            LaunchKind::Host { kind, entry } => (
                OrderCommand::Host {
                    kind: *kind,
                    entry: entry.clone(),
                },
                ask.app.clone(),
            ),
            // A session's own surface is a process its shell already holds: it is adopted, never
            // ordered as one the daemon starts.
            LaunchKind::Session => {
                return Err(format!(
                    "{} is a surface of its own session, which only its shell starts",
                    ask.app
                ));
            }
            LaunchKind::Hosted => (
                OrderCommand::Hosted,
                package.map_or_else(
                    || self.display_name(&ask.app),
                    |package| package.display_name.clone(),
                ),
            ),
        };
        Ok(LaunchOrder {
            ticket,
            app: ask.app.clone(),
            title,
            workspace: ask.workspace.clone(),
            window: ask.window,
            windowless: ask.windowless,
            command,
        })
    }

    /// The launcher's command for the package `ask` names, from the package this device installed
    /// and its signed manifest, with the grants the person gave it in the workspace. `package` is
    /// the copy [`Self::decide_resolved`] checked: the same package, never a second read of what
    /// is installed.
    #[cfg(target_os = "linux")]
    fn package_command(
        &self,
        ask: &LaunchAsk,
        package: Option<&InstalledApp>,
    ) -> Result<runtime_collab::wire::shell::PackageCommand, String> {
        let app = match package {
            Some(package) => package.clone(),
            None => self.launchable(&ask.app)?,
        };
        let original = self.original_launch(&app, &ask.workspace)?;
        self.run_with_signed_surface(&app);
        Ok(runtime_collab::wire::shell::PackageCommand {
            manifest: app.manifest_path,
            payload_root: app.payload_root,
            package_hash: original.package_hash,
            open: ask.open.clone(),
            visitor: ask.visitor,
        })
    }

    /// No seat orders a package here: only a Linux daemon runs as the device's own account.
    #[cfg(not(target_os = "linux"))]
    #[expect(
        clippy::unused_self,
        reason = "the same call keeps its receiver on every platform"
    )]
    fn package_command(
        &self,
        ask: &LaunchAsk,
        _package: Option<&InstalledApp>,
    ) -> Result<runtime_collab::wire::shell::PackageCommand, String> {
        Err(format!(
            "refusing to launch {}: no seat starts packages on this platform",
            ask.app
        ))
    }

    /// The seat's shell started the ordered launch `ticket` as `pid`, pinned by `process`, showing
    /// `window` when it names one: bind it to the launch, and forget the launch once the process
    /// ends.
    ///
    /// A launch decided ahead of the open that took it (before its tab existed, so the open waits
    /// for no decision) is checked again as it is bound: the app must still be installed and its
    /// workspace still served here, so a decision kept since starts nothing the daemon would
    /// refuse now.
    ///
    /// # Errors
    /// No ordered launch with that ticket waits for its process, or it may no longer start.
    pub(crate) fn seat_started(
        &self,
        ticket: u64,
        (pid, window): (u32, Option<u64>),
        process: runtime_portal::descriptors::Owned,
    ) -> Result<(), String> {
        if window.is_some()
            && let Some((app, workspace)) = self.tickets.decided_ahead(ticket)
        {
            // Its publisher is judged again too: a revocation since the decision starts nothing.
            let refused = if self.launches_into(&workspace) {
                self.installed_app(&app)
                    .and_then(|package| self.original_launch(&package, &workspace))
                    .err()
            } else {
                Some(self.not_launched_into(&workspace))
            };
            if let Some(why) = refused {
                self.tickets.forget(ticket);
                return Err(why);
            }
        }
        let pinned = Arc::new(process);
        self.tickets
            .seat_started(ticket, (pid, window), Arc::clone(&pinned))?;
        tracing::info!(ticket, pid, "the seat's shell started a launch");
        // The launch is the daemon's on every endpoint it serves, not only by the ticket its
        // shell vouches it with: a connection the process makes to the device itself is
        // admitted as the app it runs, as one the daemon started here is.
        let started = self.tickets.admitted(ticket).and_then(|launch| {
            let shows = if launch.windowless {
                super::Shows::Nothing
            } else {
                super::Shows::Window
            };
            self.launched
                .record_showing(
                    pid,
                    (&launch.app, &launch.workspace, shows, None),
                    ticket,
                    crate::seats::ActsFor::App,
                )
                .then(|| self.launched.recorded_start(pid))
                .flatten()
        });
        if started.is_none() {
            tracing::warn!(
                ticket,
                pid,
                "a launch the seat started is not the app's on the device's own endpoint: its \
                 process start time cannot be read"
            );
        }
        forget_when_ended(
            Arc::clone(&self.tickets),
            Arc::clone(&self.launched),
            ticket,
            pid,
            started,
            pinned,
        );
        Ok(())
    }

    /// Keep `event`, what the seat's shell saw become of the launch `ticket` it started: an end
    /// is said as the end of a launch this daemon started is, and forgets the launch.
    ///
    /// # Errors
    /// No launch with that ticket runs.
    pub(crate) fn launch_event(&self, ticket: u64, event: LaunchEvent) -> Result<(), String> {
        if let LaunchEvent::Phase { phase, after_ms } = &event {
            tracing::debug!(ticket, phase, after_ms, "a launch's start went on");
        }
        if let Some((app, end, ran)) = self.tickets.seen(ticket, event)? {
            said_ended(&app, ticket, &end, ran);
        }
        Ok(())
    }

    /// Decide `adopt`, a launch whose process the seat's shell holds already (`pid`, pinned by
    /// `process`), and bind the process to it: its ticket. A process already bound to a launch of
    /// the same app, workspace and window keeps that launch.
    ///
    /// # Errors
    /// The launch is refused.
    pub(crate) fn adopt(
        &self,
        adopt: &Adopt,
        process: runtime_portal::descriptors::Owned,
    ) -> Result<u64, String> {
        if matches!(adopt.kind, LaunchKind::Hosted) {
            return Err(format!(
                "{} runs in the device's tilolang host, which no shell's process is",
                adopt.app
            ));
        }
        if let Some(ticket) =
            self.tickets
                .seat_launch_of(adopt.pid, &adopt.app, &adopt.workspace, adopt.window)
        {
            return Ok(ticket);
        }
        let ask = LaunchAsk {
            app: adopt.app.clone(),
            workspace: adopt.workspace.clone(),
            kind: adopt.kind.clone(),
            open: None,
            visitor: false,
            window: adopt.window,
            windowless: adopt.windowless,
            member: None,
        };
        let ticket = self.decide(&ask)?;
        // A session's own surface runs the program the image installed for its app, by the path
        // and the hash its signed package carries, never a process the session chose under the
        // app's name.
        if matches!(adopt.kind, LaunchKind::Session) {
            let checked = self
                .installed_package(&adopt.app)
                .and_then(|installed| {
                    installed.ok_or_else(|| {
                        format!(
                            "{} is no installed app whose program a surface runs",
                            adopt.app
                        )
                    })
                })
                .and_then(|installed| {
                    crate::device::program_matches(adopt.pid, &installed)
                        .map_err(|mismatch| mismatch.to_string())
                });
            if let Err(why) = checked {
                self.tickets.forget(ticket);
                return Err(why);
            }
        }
        if let Err(error) = self.seat_started(ticket, (adopt.pid, None), process) {
            self.tickets.forget(ticket);
            return Err(error);
        }
        Ok(ticket)
    }
}

/// Say how the launch `ticket` of `app` ended, as the shell that started it saw it: an end the
/// person asked for or a clean exit is news to nobody; any other is what a person asking why the
/// app stopped reads first. An order no process ever ran (`ran` false) stopped nothing: the shell
/// says why it started none, a window or process of the app answering it already being the usual.
fn said_ended(app: &str, ticket: u64, end: &LaunchEnd, ran: bool) {
    let said = end.stderr.join(" | ");
    if !ran {
        tracing::info!(
            app,
            ticket,
            said,
            "a launch ordered of the shell started no process"
        );
    } else if end.asked_to_end || end.code == Some(0) {
        tracing::info!(app, ticket, ?end.code, said, "an app ended");
    } else if let Some(memory) = end.memory {
        tracing::warn!(app, ticket, ?memory, said, "an app was ended for memory");
    } else {
        tracing::error!(app, ticket, ?end.code, ?end.signal, said, "an app ended as it ran");
    }
}

/// Whether the host app `entry` may start as `ask` asks: only for the person themselves (an
/// agent starts no unconfined program), never for a Tilo package (which starts only in its
/// sandbox, from its signed manifest), and only into no workspace or one served here.
fn host_may_launch(apps: &super::Apps, ask: &LaunchAsk, entry: &HostEntry) -> Result<(), String> {
    if ask.member.is_some() {
        return Err(format!(
            "{} runs unconfined as the person, so only they start it",
            ask.app
        ));
    }
    if ask.app != entry.id() {
        return Err(format!(
            "a launch of {} names the host entry {}",
            ask.app,
            entry.id()
        ));
    }
    if apps.installed_app(&ask.app).is_ok() {
        return Err(format!(
            "{} is a Tilo package, which starts only in its sandbox",
            ask.app
        ));
    }
    if let HostEntry::Program { path } = entry
        && !path.is_absolute()
    {
        return Err(format!("{} is no program's path", path.display()));
    }
    if !ask.workspace.is_empty() && !apps.launches_into(&ask.workspace) {
        return Err(apps.not_launched_into(&ask.workspace));
    }
    Ok(())
}

/// Whether `app` is one the system image's shell runs as a surface of its own (a part's program),
/// as the daemon checks it itself against the record compiled from that image. Any other app,
/// one the image ships included, is launched as itself, never adopted as the session's own.
fn session_may_launch(app: &str) -> Result<(), String> {
    if tilo_app_host::shell::SURFACE_APPS.contains(&app) {
        Ok(())
    } else {
        Err(format!("{app} is no surface the system image's shell runs"))
    }
}

/// Forget the launch `ticket` once the process `pinned` pins ends, and the record `started`, the
/// start time the daemon recorded for it, makes of its pid.
#[cfg(target_os = "linux")]
fn forget_when_ended(
    tickets: Arc<Tickets>,
    launched: Arc<super::Launched>,
    ticket: u64,
    pid: u32,
    started: Option<u64>,
    pinned: Arc<runtime_portal::descriptors::Owned>,
) {
    let watched = std::thread::Builder::new()
        .name("tilo-seat-launch".into())
        .spawn(move || {
            use std::os::fd::AsFd as _;
            let fd = pinned.as_fd();
            let mut ended = [rustix::event::PollFd::new(
                &fd,
                rustix::event::PollFlags::IN,
            )];
            // A pidfd reads once its process ended; an interrupted wait looks again.
            while !matches!(rustix::event::poll(&mut ended, None), Ok(1..)) {}
            tickets.forget(ticket);
            if let Some(started) = started {
                launched.forget_at(pid, started);
            }
        });
    if let Err(error) = watched {
        tracing::error!(%error, ticket, "a launch's end cannot be watched");
    }
}

#[cfg(not(target_os = "linux"))]
fn forget_when_ended(
    _: Arc<Tickets>,
    _: Arc<super::Launched>,
    _: u64,
    _: u32,
    _: Option<u64>,
    _: Arc<runtime_portal::descriptors::Owned>,
) {
}

/// The device's launcher as a person's shell reaches it.
pub(crate) struct DeviceLauncher(pub(crate) Arc<super::Apps>);

impl tilo_app_host::shell::ShellLauncher for DeviceLauncher {
    fn launch(&self, ask: LaunchAsk) -> Result<LaunchOrder, String> {
        // A test holding the decisions holds this, as a daemon too busy to decide would.
        #[cfg(feature = "test-support")]
        drop(self.0.held_decisions.blocking_read());
        self.0.order_for_shell(&ask)
    }

    fn orders(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<LaunchOrder>> + Send>> {
        Box::pin(Arc::clone(&self.0.orders).take())
    }

    fn started(
        &self,
        ticket: u64,
        pid: u32,
        window: Option<u64>,
        process: runtime_portal::descriptors::Owned,
    ) -> Result<(), String> {
        self.0.seat_started(ticket, (pid, window), process)
    }

    fn admitted(&self, ticket: u64) -> Option<AdmittedLaunch> {
        self.0.tickets.admitted(ticket)
    }

    #[cfg(target_os = "linux")]
    fn page_launch(&self, ticket: u64) -> Result<tilo_app_host::shell::PageLaunch, &'static str> {
        use tilo_app_id::apps::BROWSER;

        const ENDED: &str = "Browser's original launcher is no longer active";
        const WRONG_KIND: &str = "the launch was not an ordinary Browser window";
        const NOT_INSTALLED: &str = "the installed Browser package could not be verified";
        const NO_START: &str = "the daemon could not verify the Browser launcher's start time";
        let apps = &self.0;
        let (workspace, window, pid, pidfd) = {
            let decided = apps.tickets.decided.lock_recover();
            let launch = decided.get(&ticket).ok_or(ENDED)?;
            let Process::Seat { pid, pinned } = &launch.process else {
                return Err(WRONG_KIND);
            };
            let held = (
                launch.workspace.clone(),
                launch.browser_window().ok_or(WRONG_KIND)?,
                *pid,
                Arc::clone(pinned),
            );
            drop(decided);
            held
        };
        let process = pidfd
            .try_clone()
            .and_then(tilo_socket::peer::Pinned::from_pidfd)
            .map_err(|_| ENDED)?;
        if process.pid() != pid || !apps.has_browser_window(ticket, &workspace, pid) {
            return Err(WRONG_KIND);
        }
        if !apps.launches_into(&workspace) {
            return Err("Browser's workspace is unavailable on this device");
        }
        if !apps.window_is_interpreted(BROWSER) || !apps.declares(BROWSER, "webview") {
            return Err("Browser's window lacks its page capability");
        }
        // A new daemon may not yet have opened Browser. Require the same
        // signed surface the store will use to decide changes to its pages.
        let package = apps.launchable(BROWSER).map_err(|_| NOT_INSTALLED)?;
        let original = apps
            .original_launch(&package, &workspace)
            .map_err(|_| NOT_INSTALLED)?;
        let surface = package_store::integrity::signed_surface(&original.installed)
            .ok_or("Browser's surface could not be verified")?;
        if apps.installed_surface(BROWSER).as_deref() != Some(surface.as_slice()) {
            return Err("Browser's installed surface changed");
        }
        // No ancestry lookup: the exact launcher's own record and pidfd
        // must agree even when the OS has recycled a process number.
        let started = {
            let running = apps.launched.0.lock_recover();
            let record = running.get(&pid).ok_or(NO_START)?;
            if record.ticket != ticket
                || record.app != BROWSER
                || record.workspace != workspace
                || record.no_window
                || record.connection
            {
                return Err("Browser's launcher belongs to another launch");
            }
            let started = record.process.start_time().ok_or(NO_START)?;
            drop(running);
            started
        };
        if !process.is(pid, started) || !apps.has_browser_window(ticket, &workspace, pid) {
            return Err(ENDED);
        }
        Ok(tilo_app_host::shell::PageLaunch {
            workspace,
            window,
            process,
            started,
        })
    }

    fn link_ended(&self, tickets: &[u64]) {
        self.0.tickets.forget_unstarted(tickets);
    }

    fn event(&self, ticket: u64, event: LaunchEvent) -> Result<(), String> {
        self.0.launch_event(ticket, event)
    }

    fn adopt(
        &self,
        adopt: Adopt,
        process: runtime_portal::descriptors::Owned,
    ) -> Result<u64, String> {
        self.0.adopt(&adopt, process)
    }
}
