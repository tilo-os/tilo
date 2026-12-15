//! The apps this session started: what a connection to the session's services
//! is admitted by.
//!
//! An app reaches its session's socket with the launcher's handoff, which
//! names the app and the workspace it was launched into. The handoff alone grants
//! nothing: the broker admits the connection only for a launch its host
//! recorded ([`LauncherServices`]), and the record is here — made when the
//! session started the app, keyed by the process it started. The process's
//! start time is part of the record, so a later process that happened to
//! reuse the pid is not taken for the launch.
//!
//! An app's later window opens in the process the session started for the
//! first, and the session makes that window's connections itself. Those
//! connections are recorded apart from the launch they belong to: a window's
//! own is attested as that window, spent by the one connection naming it,
//! and only while the launch it belongs to runs.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::mpsc::SyncSender;
use std::time::Duration;

use runtime_collab::wire::shell::{LaunchAsk, LaunchKind, LaunchOrder};
use tilo_app_launch::links::ancestry;
use tilo_broker_core::services::{
    AuthenticatedApplicationLaunch, LaunchPlace, LaunchableApplication, LauncherServices,
};
use tilo_desktop_model::Workspace;
use tilo_lock::MutexRecover as _;

mod tickets;
use tickets::{Admission, Decisions, Original};

const LINK_ENDED: &str = "the service that decided this launch disconnected";
type Answer = Result<LaunchOrder, String>;

/// How long a service, an app or an agent waits for the session's loop to answer a launch it asked
/// for.
const LAUNCH_ANSWER_WAIT: Duration = Duration::from_secs(10);
/// How long a launch waits for the device's daemon to decide it before it is said not to open.
const DECISION_WAIT: Duration = Duration::from_secs(120);
/// How long the session waits before it follows the daemon's launch orders again, once its link
/// failed: the link is made again meanwhile.
const ORDERS_AGAIN: Duration = Duration::from_secs(1);
/// The most launches one pass may find waiting: more than any person's apps ask for at once, and
/// enough to keep a runaway asker from growing the queue without bound.
const MAX_WAITING_LAUNCHES: usize = 64;

/// One launch the session made: which app it started, in which workspace,
/// the process that runs it, and whether it runs in the launcher's own sandbox.
#[derive(Clone)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "four independent facts of a launch: its sandbox, that the session runs it as its \
              own, that it shows no window, and that it serves every workspace"
)]
struct Launch {
    app: String,
    workspace: String,
    /// The process's start time, in clock ticks since boot.
    start: u64,
    /// The launch runs in the launcher's own sandbox, as a package does: the files the person
    /// chose for it are answered with references its launcher binds, and no host path reaches it.
    sandboxed: bool,
    /// The launch is a surface the session runs itself ([`Launches::started_surface`]): its
    /// reads are the session's own. Every other launch, a host app or an endpoint included, is
    /// an app.
    own: bool,
    /// The launch runs with no window: it takes the app's actions on its records and is never
    /// handed an `open`. An app the session started so shows a window once the shell asks its
    /// process for one ([`Launches::window`]).
    windowless: bool,
    /// The launch serves every workspace its connections name: an endpoint of the app's records
    /// the login runs beside the session ([`Launches::endpoint`]).
    every_workspace: bool,
    /// The tab the shell held for the launch's window ([`Launches::held_for`]).
    tab: Option<u64>,
    /// The person's original package window, if its launch was unambiguous. Its process
    /// identity survives the link that admitted it, while its ticket does not.
    original: Option<Original>,
}

/// Why a launch the daemon decided ahead of an open is let go: the apps the person can open moved
/// before an open took it, and it is decided again.
const STALE_AHEAD: &str = "it was decided ahead of an open that never came, and the apps the \
                           person can open changed since: it is decided again";

/// Why an order the session answered without starting its process is let go.
pub(crate) const ANSWERED_WITHOUT_PROCESS: &str = "the session started no process for it: what of the app already runs here answered it, or \
     the window it opens is decided again as it is placed";

/// One instance of a running app the session is connecting: a window's own, or one that shows no
/// window, and the launch whose process it opens in.
struct Window {
    /// A connection already in flight when the shell link ended cannot spend a fresh ticket.
    generation: Option<u64>,
    app: String,
    workspace: String,
    instance: u64,
    /// The process of the launch it belongs to, while that runs.
    launch: Option<u32>,
    /// The call shows nothing: the app's code runs for it and no view is handed to it.
    no_view: bool,
    /// The session's id of a call with no window and no process of this session's.
    ticket: Option<u64>,
}

/// A launch a service, an app or an agent asked this session for, waiting for the pass that starts
/// it: only the loop starts processes, so whoever asks hands the launch over here and is told how
/// it went.
pub(crate) struct LaunchRequest {
    /// An order of the device belongs to the link it came on.
    generation: Option<u64>,
    /// What to start: a package or a host application, at the place it is shown and with what it
    /// opens.
    pub launch: tilo_app_launch::Launch,
    /// The workspace it belongs to, as the asker named it; empty for a launch into no workspace.
    pub workspace: String,
    /// Where the window this launch starts stands, when it starts one: beside the view the asker
    /// works in, or beside the person's without taking their focus. An app the shell already shows
    /// has its window raised instead, whatever place the asker named.
    pub place: LaunchPlace,
    /// What a tool was asked to show, for the tool the launch opens (`TILO_TOOL_CONTEXT`): a
    /// terminal at a folder, a settings route.
    pub context: Option<String>,
    /// The app is to run with no window, for an action that shows nothing
    /// ([`LauncherServices::windowless`]).
    pub windowless: bool,
    /// Told once the launch was made, or why it was not.
    reply: Box<dyn FnOnce(Result<(), String>) + Send>,
}

impl LaunchRequest {
    /// Tell the asker how the launch went.
    pub(crate) fn answer(self, result: Result<(), String>) {
        (self.reply)(result);
    }
}

/// The launches this session made, and the window connections it is making for them.
#[derive(Default)]
pub struct Launches {
    /// What each window this session runs shows, read from the broker every pass: a window's
    /// instance is its tab's id, which the session tells the app when it starts it
    /// ([`crate::continuations`]).
    notes: std::sync::Arc<crate::continuations::Continuations>,
    started: Mutex<BTreeMap<u32, Launch>>,
    windows: Mutex<Vec<Window>>,
    /// Each connection spends its own assignment. The order in which
    /// windows open and the order in which they answer can differ.
    shell_ui: Mutex<BTreeMap<uuid::Uuid, (String, u32, u64)>>,
    /// This device's apps, as the session's lists last read them: what a service asking the
    /// launcher is told of every app it could open.
    applications: Mutex<Option<crate::lists::Lists>>,
    /// The launches asked for since the last pass of the session's loop: the one path everything
    /// that is not the shell itself starts apps through.
    waiting: Mutex<Vec<LaunchRequest>>,
    /// What wakes that loop when a launch is waiting for it.
    wake: Mutex<Option<tilo_service::Wake>>,
    /// The link to the device's daemon, which decides every launch this session starts.
    shell: std::sync::OnceLock<runtime_collab::ShellClient>,
    /// Launches, orders and decisions made ahead on the authenticated shell link.
    decisions: Mutex<Decisions>,
    /// The workspace in front, as the last pass saw it: the one whose apps are decided ahead.
    front: Mutex<String>,
    /// The id of the last decision this session asked the daemon for.
    deciding: std::sync::atomic::AtomicU64,
    /// The daemon's answers to the decisions it was asked for, by id, for the loop to take.
    decided: crate::off_loop::Pending<u64, (u64, Answer)>,
    /// Wakes whoever waits for the app lists to be read again: an install, an update or a
    /// removal can grant an app a reading it was refused, and a refused follow waits for that
    /// grant here rather than asking on a timer.
    grants_moved: std::sync::Arc<tokio::sync::Notify>,
}

/// The launches the device's daemon decided ahead of the person's opens: one per app they can open
/// in the workspace in front, so an open takes a decision already made instead of waiting on the
/// daemon for one. The daemon recorded each as a launch showing a window whose tab is not known
/// yet; the open that takes one names its tab as the process is reported ([`Launches::started_as`]),
/// and the daemon checks again then that the app may still start there.
#[derive(Default)]
struct Ahead {
    /// The package each app the person can open ran from when the decisions were made
    /// ([`crate::lists::AppLists::packages`]). Only the decisions of an app whose package an
    /// install or an update changed, or that was removed, are let go, and made again: reading
    /// the same packages again, or another app changing, keeps them.
    packages: BTreeMap<String, Option<u64>>,
    /// Each app's decision by app and workspace: `None` while it is asked for, or once it was
    /// refused, so it is not asked again until its package changes.
    decided: BTreeMap<(String, String), Option<runtime_collab::wire::shell::LaunchOrder>>,
    /// A decision is being asked for: one at a time, off every open's path.
    asking: bool,
}

impl Ahead {
    /// The app of `apps` to have decided next in `workspace`, if none is being asked for, and
    /// the decisions let go since their app's package changed. Each app comes with its package
    /// as one number, when it has one.
    fn next<'a>(
        &mut self,
        workspace: &str,
        apps: impl IntoIterator<Item = (&'a str, Option<u64>)>,
    ) -> (
        Vec<runtime_collab::wire::shell::LaunchOrder>,
        Option<String>,
    ) {
        let apps: Vec<(&str, Option<u64>)> = apps.into_iter().collect();
        let mut stale = Vec::new();
        let now: BTreeMap<String, Option<u64>> = apps
            .iter()
            .map(|(app, package)| ((*app).to_owned(), *package))
            .collect();
        if now != self.packages {
            let before = std::mem::replace(&mut self.packages, now);
            let now = &self.packages;
            // A decision outlives a move of the lists that left its app's package as it was: only
            // an install, an update or a removal of the app itself lets it go.
            self.decided.retain(|(app, _), order| {
                let same = before
                    .get(app)
                    .is_some_and(|package| now.get(app) == Some(package));
                if !same && let Some(order) = order.take() {
                    stale.push(order);
                }
                same
            });
        }
        if self.asking {
            return (stale, None);
        }
        let next = apps
            .into_iter()
            .find(|(app, _)| {
                !self
                    .decided
                    .contains_key(&((*app).to_owned(), workspace.to_owned()))
            })
            .map(|(app, _)| (*app).to_owned());
        if let Some(app) = &next {
            self.decided
                .insert((app.clone(), workspace.to_owned()), None);
            self.asking = true;
        }
        (stale, next)
    }

    /// Keep `order`, the daemon's decision of `app` in `workspace`; answered back when the app's
    /// package changed while it was asked for, to be let go.
    fn answered(
        &mut self,
        key: &(String, String),
        order: runtime_collab::wire::shell::LaunchOrder,
    ) -> Option<runtime_collab::wire::shell::LaunchOrder> {
        self.asking = false;
        match self.decided.get_mut(key) {
            Some(slot @ None) => {
                *slot = Some(order);
                None
            }
            _ => Some(order),
        }
    }

    /// The decision kept for `ask`, an open of a package's window that names nothing else: taken,
    /// for the window `ask` names. The next pass has the app decided again.
    fn take(
        &mut self,
        ask: &runtime_collab::wire::shell::LaunchAsk,
    ) -> Option<runtime_collab::wire::shell::LaunchOrder> {
        let window = ask.window?;
        if !matches!(ask.kind, runtime_collab::wire::shell::LaunchKind::Package)
            || ask.open.is_some()
            || ask.visitor
            || ask.windowless
            || ask.member.is_some()
        {
            return None;
        }
        let key = (ask.app.clone(), ask.workspace.clone());
        let mut order = self.decided.get(&key)?.clone()?;
        self.decided.remove(&key);
        order.window = Some(window);
        Some(order)
    }
}

/// What the device's daemon made of a launch this session asked it to decide.
pub(crate) enum Decision {
    /// The order the session starts the launch by, decided already.
    Ordered(runtime_collab::wire::shell::LaunchOrder),
    /// The daemon is deciding: its answer comes under this id ([`Launches::decided`]).
    Deciding(u64),
}

impl Launches {
    /// What the windows this session runs show, kept with its launches: one store for the shell, the
    /// layout record and the layout.
    pub(crate) fn notes(&self) -> std::sync::Arc<crate::continuations::Continuations> {
        std::sync::Arc::clone(&self.notes)
    }

    /// Ask the device's daemon over `shell` for every launch from now on: it decides each, and
    /// this session starts what it orders.
    pub(crate) fn link(&self, shell: runtime_collab::ShellClient) {
        let _ = self.shell.set(shell);
    }

    pub(crate) fn link_runtime(&self) -> Option<tokio::runtime::Handle> {
        self.shell.get().map(runtime_collab::ShellClient::runtime)
    }

    /// Whether the device's daemon decides this session's launches: a session with no link to it
    /// (a test of the desktop alone) plans them itself.
    pub(crate) fn decided_by_the_daemon(&self) -> bool {
        self.shell.get().is_some()
    }

    /// Ask the device's daemon to decide `ask`, without waiting for its answer
    /// ([`Self::decided`]). A launch the daemon already ordered of this session for the same app
    /// and workspace is that order.
    ///
    /// # Errors
    /// The session has no link to the daemon.
    pub(crate) fn order(self: &std::sync::Arc<Self>, ask: LaunchAsk) -> Result<Decision, String> {
        let generation = self.linked_generation().ok_or(LINK_ENDED)?;
        {
            let mut decisions = self.decisions_on(generation).ok_or(LINK_ENDED)?;
            // An order of the daemon's keeps its caller. An ordinary launch decided ahead
            // for the person must never stand in for it.
            if ask.kind != LaunchKind::Hosted
                && let Some(at) = decisions
                    .ordered
                    .iter()
                    .position(|order| order.app == ask.app && order.workspace == ask.workspace)
            {
                return Ok(Decision::Ordered(decisions.ordered.remove(at)));
            }
            if let Some(order) = decisions.ahead.take(&ask) {
                return Ok(Decision::Ordered(decisions.keep(order, Some(&ask), true)));
            }
        }
        let shell = self
            .shell
            .get()
            .and_then(|shell| shell.for_generation(generation))
            .ok_or(LINK_ENDED)?;
        let id = self
            .deciding
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .wrapping_add(1);
        let launches = std::sync::Arc::downgrade(self);
        let asking = launches.clone();
        // The ask and the daemon's answer run on the runtime the shell link is carried on, apart
        // from the session's own work: an open must never wait its turn behind a store read or a
        // listing for the launch it needs decided.
        let runtime = shell.runtime();
        self.decided.ask_on(
            &runtime,
            id,
            async move {
                let answer =
                    match tokio::time::timeout(DECISION_WAIT, shell.launch(ask.clone())).await {
                        Ok(Ok(order)) => asking
                            .upgrade()
                            .and_then(|launches| {
                                launches
                                    .decisions_on(generation)
                                    .map(|mut decisions| decisions.keep(order, Some(&ask), false))
                            })
                            .ok_or_else(|| LINK_ENDED.to_owned()),
                        Ok(Err(error)) => Err(error.to_string()),
                        Err(_) => Err("the device's daemon did not decide the launch".to_owned()),
                    };
                // The open's phases split the daemon's answer reaching the session from the
                // session's loop taking it up.
                tilo_startup_metrics::launch_phase(&ask.app, "decided");
                (generation, answer)
            },
            std::sync::Arc::new(move || {
                if let Some(launches) = launches.upgrade() {
                    launches.wake_loop();
                }
            }),
        );
        Ok(Decision::Deciding(id))
    }

    /// An answer waiting for the loop when its link ended can no longer start a process.
    pub(crate) fn take_decided(&self) -> Vec<(u64, Answer)> {
        self.decided
            .take()
            .into_iter()
            .map(|(id, (generation, answer))| {
                let answer = if self.linked_generation() == Some(generation) {
                    answer
                } else {
                    Err(LINK_ENDED.to_owned())
                };
                (id, answer)
            })
            .collect()
    }

    /// Have the device's daemon decide ahead, one at a time, a launch of each app the person can
    /// open in `workspace`, the one in front: an open there takes it and waits for no decision.
    /// Called every pass; each answer asks for the next on the runtime the link is carried on.
    pub(crate) fn decide_ahead(self: &std::sync::Arc<Self>, workspace: &str) {
        workspace.clone_into(&mut self.front.lock_recover());
        self.decide_next_ahead();
    }

    /// Ask for the decision of the next app [`Self::decide_ahead`] has none of, here, on the
    /// runtime the link is carried on: an open must never wait for a decision that is only for
    /// a later one, and a pass of the loop drawn for it would hold an open's ask behind its
    /// frame. The answer asks for the one after, so the chain needs no pass of its own.
    fn decide_next_ahead(self: &std::sync::Arc<Self>) {
        let Some(generation) = self.linked_generation() else {
            return;
        };
        let Some(lists) = self
            .applications
            .lock_recover()
            .as_ref()
            .map(crate::lists::Lists::latest)
        else {
            return;
        };
        let workspace = self.front.lock_recover().clone();
        // A package opens in a workspace: with none in front there is neither an open to decide
        // ahead of nor a launch into nothing that would run.
        if workspace.is_empty() {
            return;
        }
        let Some(mut decisions) = self.decisions_on(generation) else {
            return;
        };
        let (stale, next) = decisions.ahead.next(
            &workspace,
            lists
                .launchable
                .iter()
                .filter(|app| !app.unconfined)
                .map(|app| {
                    (
                        app.package_id.as_str(),
                        lists.packages.get(&app.package_id).copied(),
                    )
                }),
        );
        drop(decisions);
        for order in stale {
            self.forget_ahead(generation, order);
        }
        let Some(app) = next else {
            return;
        };
        let Some(shell) = self
            .shell
            .get()
            .and_then(|shell| shell.for_generation(generation))
        else {
            return;
        };
        // Asked on the runtime that carries the link, as an open's own decision is.
        let runtime = shell.runtime();
        let (launches, key) = (
            std::sync::Arc::downgrade(self),
            (app.clone(), workspace.clone()),
        );
        let ask = runtime_collab::wire::shell::LaunchAsk::package(app, workspace);
        runtime.spawn(async move {
            let answer = shell.launch(ask).await;
            let Some(launches) = launches.upgrade() else {
                return;
            };
            let Some(mut decisions) = launches.decisions_on(generation) else {
                return;
            };
            let stale = match answer {
                Ok(order) => {
                    tracing::debug!(app = %key.0, ticket = order.ticket, "a launch was decided ahead");
                    decisions.ahead.answered(&key, order)
                }
                Err(error) => {
                    tilo_failure::ignored!(
                        "an app refused ahead (one with no window) is decided when it is opened, \
                         and asked for again once the packages change",
                        tracing::debug!(app = %key.0, %error, "no launch was decided ahead")
                    );
                    decisions.ahead.asking = false;
                    None
                }
            };
            drop(decisions);
            if let Some(order) = stale {
                launches.forget_ahead(generation, order);
            }
            launches.decide_next_ahead();
        });
    }

    fn forget_ahead(&self, generation: u64, order: LaunchOrder) {
        let Some(mut decisions) = self.decisions_on(generation) else {
            return;
        };
        let id = decisions.keep(order, None, false).ticket;
        drop(decisions);
        self.let_go(id, STALE_AHEAD);
    }

    /// The launch `ticket` the device's daemon ordered runs as `pid`, started now: a connection
    /// from the process is vouched for with the ticket from now on, and the daemon is told,
    /// without this session waiting for its answer. It binds the process to the launch it
    /// recorded, which only its bookkeeping waits on, never the start.
    ///
    /// A process the daemon did not record is ended: nothing would vouch for its connections,
    /// so it could never open, and its end is what its tab says.
    pub(crate) fn started_as(&self, ticket: u64, pid: u32) {
        let Some(link) = self.shell.get() else {
            // No daemon gave this ticket: nothing vouches for the process, which this session
            // did not start for one.
            tracing::error!(
                ticket,
                pid,
                "a launch ticket came to a session no daemon links"
            );
            return;
        };
        let generation = link.generation();
        let (answered, waiting) = tokio::sync::watch::channel(None);
        let registration = || {
            let shell = link.for_generation(generation)?;
            let mut decisions = self.decisions_on(generation)?;
            let issued = decisions.issued.get_mut(&ticket)?;
            if !matches!(issued.admission, Admission::Ordered) {
                return None;
            }
            // A spare is already bound to this launch. Keep the original window only for
            // the person's own package, and only while its acknowledgement is positive.
            if let Some(ordinary) = issued.ordinary.take()
                && let Some(launch) = self.started.lock_recover().get_mut(&pid)
            {
                ordinary.bind(launch, generation, waiting.clone());
            }
            issued.admission = Admission::Recording(waiting);
            let registered = (shell, issued.number, issued.window);
            decisions.processes.insert(pid, ticket);
            drop(decisions);
            Some(registered)
        };
        let Some((shell, number, window)) = registration() else {
            tracing::error!(ticket, pid, "the launch has no current decision");
            end_unrecorded(tilo_app_launch::kept::pidfd(pid).as_ref());
            return;
        };
        let (Some(pinned), ending) = (
            tilo_app_launch::kept::pidfd(pid),
            tilo_app_launch::kept::pidfd(pid),
        ) else {
            tracing::error!(ticket, pid, "the process ended before it could be pinned");
            let _ = answered.send(Some(false));
            return;
        };
        let source = link.clone();
        shell.runtime().spawn(async move {
            let recorded = match shell.started(number, pid, window, pinned).await {
                Ok(()) => source.generation() == generation
                    && source.link_status() == runtime_collab::ShellLink::Linked,
                Err(error) => {
                    tracing::error!(ticket, pid, %error, "the daemon did not record a launch's process");
                    end_unrecorded(ending.as_ref());
                    false
                }
            };
            let _ = answered.send(Some(recorded));
        });
    }

    /// Start what the device's daemon orders of this session from now on: each order is a launch
    /// it decided for a caller of its own, which this session's loop starts as it starts the
    /// person's, in the place the person is looking.
    pub(crate) fn follow_orders(self: &std::sync::Arc<Self>) {
        let Some(shell) = self.shell.get().cloned() else {
            return;
        };
        // The orders are the link's: followed on the runtime that carries it, as the link's calls
        // are, so none of them waits on the app's own work.
        let runtime = shell.runtime();
        let launches = std::sync::Arc::downgrade(self);
        runtime.spawn(async move {
            let mut waiting = false;
            loop {
                let generation = shell.generation();
                let Some(link) = shell.for_generation(generation) else {
                    tokio::time::sleep(ORDERS_AGAIN).await;
                    continue;
                };
                let orders = match link.orders().await {
                    Ok(orders) => orders,
                    Err(runtime_portal::NotAvailable::Refused(why)) => {
                        // A daemon that launches nothing orders nothing.
                        tracing::warn!(%why, "the daemon orders this session no launches");
                        return;
                    }
                    Err(error) => {
                        // The link is being made again: the orders wait on the daemon meanwhile.
                        if !waiting {
                            tracing::warn!(%error, "the daemon's launch orders wait for the link");
                        }
                        waiting = true;
                        tokio::time::sleep(ORDERS_AGAIN).await;
                        continue;
                    }
                };
                waiting = false;
                let Some(launches) = launches.upgrade() else {
                    return;
                };
                for order in orders {
                    launches.take_order(generation, order);
                }
            }
        });
    }

    /// Hand `order` to the session's loop: it starts the launch the daemon decided, and the
    /// daemon hears of an order it never started.
    fn take_order(self: &std::sync::Arc<Self>, generation: u64, order: LaunchOrder) {
        use runtime_collab::wire::shell::{HostEntry, OrderCommand};
        let Some(mut decisions) = self.decisions_on(generation) else {
            return;
        };
        let order = decisions.keep(order, None, false);
        drop(decisions);
        let opened = |open: &str| {
            if std::path::Path::new(open).is_absolute() {
                tilo_app_launch::Open::File(std::path::PathBuf::from(open))
            } else {
                tilo_app_launch::Open::Uri(open.to_owned())
            }
        };
        let launch = match &order.command {
            OrderCommand::Package(command) => tilo_app_launch::Launch::Package {
                app: order.app.clone(),
                open: command.open.as_deref().map(opened),
            },
            OrderCommand::Host {
                entry:
                    HostEntry::Desktop {
                        id, files, urls, ..
                    },
                ..
            } => tilo_app_launch::Launch::Host {
                desktop_id: id.clone(),
                open: files
                    .first()
                    .or_else(|| urls.first())
                    .map(|open| opened(open)),
            },
            OrderCommand::Host {
                entry: HostEntry::Program { path },
                ..
            } => {
                self.never_started(
                    order.ticket,
                    format!("{} is no launch this session starts", path.display()),
                );
                return;
            }
            OrderCommand::Hosted => {
                self.never_started(
                    order.ticket,
                    format!(
                        "{} runs in the device's tilolang host, not this session",
                        order.app
                    ),
                );
                return;
            }
        };
        let (ticket, launches) = (order.ticket, std::sync::Arc::downgrade(self));
        let request = LaunchRequest {
            generation: Some(generation),
            launch,
            workspace: order.workspace.clone(),
            place: LaunchPlace::Focus,
            context: None,
            windowless: order.windowless,
            reply: Box::new(move |result| {
                // An order no process took (the app's window already showed, the launch failed) is
                // over: the daemon forgets it.
                if let Some(launches) = launches.upgrade()
                    && launches.left_unstarted(ticket)
                {
                    match result {
                        Err(why) => launches.never_started(ticket, why),
                        Ok(()) => launches.let_go(ticket, ANSWERED_WITHOUT_PROCESS),
                    }
                }
            }),
        };
        let Some(mut decisions) = self.decisions_on(generation) else {
            return;
        };
        decisions.ordered.push(order);
        drop(decisions);
        if let Err(error) = self.hand_over(request) {
            self.left_unstarted(ticket);
            self.never_started(ticket, error);
        }
    }

    /// Whether the order `ticket` was never taken by a launch, taking it out.
    fn left_unstarted(&self, ticket: u64) -> bool {
        let mut decisions = self.decisions.lock_recover();
        let before = decisions.ordered.len();
        decisions.ordered.retain(|order| order.ticket != ticket);
        decisions.ordered.len() != before
    }

    /// Tell the device's daemon its order `ticket` started no process because starting it
    /// failed, and why.
    pub(crate) fn never_started(&self, ticket: u64, why: String) {
        tracing::warn!(ticket, %why, "a launch the daemon ordered did not start");
        self.tell_unstarted(ticket, why);
    }

    /// Tell the device's daemon its order `ticket` is let go with no process started, as nothing
    /// went wrong: `why` says what took its place.
    pub(crate) fn let_go(&self, ticket: u64, why: &str) {
        tracing::debug!(
            ticket,
            why,
            "a launch the daemon ordered is let go unstarted"
        );
        self.tell_unstarted(ticket, why.to_owned());
    }

    /// Tell the device's daemon its order `ticket` ended with no process, for `why`.
    fn tell_unstarted(&self, ticket: u64, why: String) {
        self.tell(
            ticket,
            runtime_collab::wire::shell::LaunchEvent::Ended(
                runtime_collab::wire::shell::LaunchEnd {
                    code: None,
                    signal: None,
                    memory: None,
                    stderr: vec![why],
                    asked_to_end: false,
                },
            ),
        );
    }

    /// Tell the device's daemon what became of the launch `ticket` this session started, without
    /// waiting for its answer: what it keeps on the launch's record is no step of this session's.
    /// An end forgets the launch here too.
    pub(crate) fn tell(&self, ticket: u64, event: runtime_collab::wire::shell::LaunchEvent) {
        let Some(shell) = self
            .shell
            .get()
            .and_then(|shell| shell.for_generation(shell.generation()))
        else {
            return;
        };
        let Some(mut decisions) = self.decisions_on(shell.generation()) else {
            return;
        };
        let Some(number) = decisions.issued.get(&ticket).map(|entry| entry.number) else {
            return;
        };
        if matches!(event, runtime_collab::wire::shell::LaunchEvent::Ended(_)) {
            decisions.forget(ticket);
        }
        drop(decisions);
        let runtime = shell.runtime();
        runtime.spawn(async move {
            if let Err(error) = shell.launch_event(number, event).await {
                tracing::warn!(ticket, %error, "the daemon did not keep a launch's event");
            }
        });
    }

    /// A window of the launch whose process is `launch` showed, from the process `window`: the
    /// daemon keeps it on the launch's record, and a connection from that process is vouched for
    /// as the launch's.
    pub(crate) fn window_shown(&self, launch: u32, window: u32, after: Duration) {
        let Some(ticket) = self.ticket_of(launch) else {
            return;
        };
        // The session's own process is no launch's, whatever window it draws: every process it
        // started descends from it.
        if window != std::process::id() {
            let mut decisions = self.decisions.lock_recover();
            if decisions.issued.contains_key(&ticket) {
                decisions.processes.insert(window, ticket);
            }
        }
        self.tell(
            ticket,
            runtime_collab::wire::shell::LaunchEvent::Window { pid: window },
        );
        self.tell(
            ticket,
            runtime_collab::wire::shell::LaunchEvent::Phase {
                phase: "window".to_owned(),
                after_ms: u64::try_from(after.as_millis()).unwrap_or(u64::MAX),
            },
        );
    }

    /// Have the device's daemon decide the launch `adopt` describes, which the process `pid` this
    /// session holds already runs (a kept app it took back after a restart in place), and bind
    /// the process to it: once the daemon answers, a connection from the process is vouched for
    /// with the launch's ticket. The session's loop never waits for that answer.
    pub(crate) fn adopt(
        self: &std::sync::Arc<Self>,
        adopt: runtime_collab::wire::shell::Adopt,
        pid: u32,
    ) {
        self.adopt_holding(adopt, pid, None);
    }

    /// [`Self::adopt`] for a process the session started and still holds: `hold` is released only
    /// once the daemon bound the process to its launch, and a refusal ends it. A surface that
    /// would reach no session never draws as one, so the session's own view stands in its place.
    pub(crate) fn adopt_holding(
        self: &std::sync::Arc<Self>,
        mut adopt: runtime_collab::wire::shell::Adopt,
        pid: u32,
        hold: Option<launcher::launch_hold::LaunchHold>,
    ) {
        let Some(shell) = self.shell.get() else {
            release_held(hold);
            return;
        };
        let Some(shell) = shell.for_generation(shell.generation()) else {
            tracing::warn!(pid, app = %adopt.app, "a launch cannot be adopted while the link is down");
            if hold.is_some() {
                end_unrecorded(tilo_app_launch::kept::pidfd(pid).as_ref());
            }
            return;
        };
        // The adoption is one of the link's calls: it runs on the runtime that carries the link.
        let runtime = shell.runtime();
        let Some(pinned) = tilo_app_launch::kept::pidfd(pid) else {
            tracing::warn!(pid, app = %adopt.app, "a process to adopt cannot be pinned");
            release_held(hold);
            return;
        };
        adopt.pid = pid;
        let launches = std::sync::Arc::downgrade(self);
        runtime.spawn(async move {
            let app = adopt.app.clone();
            let answer = shell
                .adopt(adopt, pinned)
                .await
                .map_err(|error| error.to_string())
                .and_then(|ticket| {
                    let launches = launches.upgrade().ok_or(LINK_ENDED)?;
                    launches
                        .decisions_on(shell.generation())
                        .ok_or(LINK_ENDED)?
                        .adopted(pid, ticket);
                    Ok(())
                });
            match answer {
                Ok(()) => release_held(hold),
                Err(error) => {
                    tracing::warn!(pid, %app, %error, "the daemon did not adopt a launch");
                    if hold.is_some() {
                        // The app the session held reaches no session: it ends, rather than
                        // drawing a surface that can never take what the person does on it.
                        end_unrecorded(tilo_app_launch::kept::pidfd(pid).as_ref());
                    }
                }
            }
        });
    }

    /// The session's launch id of the nearest process at or above `pid` that the daemon decided.
    /// Only [`Self::recorded_ticket`] resolves it to a ticket for a connection.
    pub(crate) fn ticket_of(&self, pid: u32) -> Option<u64> {
        let lineage = ancestry(pid);
        let decisions = self.decisions_on(self.linked_generation()?)?;
        lineage
            .into_iter()
            .find_map(|process| decisions.processes.get(&process).copied())
    }

    /// Wake the session's loop with `wake` when a launch is waiting for it: the loop is the only
    /// thread that starts a process.
    pub fn waking(&self, wake: tilo_service::Wake) {
        *self.wake.lock_recover() = Some(wake);
    }

    /// The launches a decision was kept for, ahead of the opens that take them: what a test
    /// counts to see the daemon's decisions land without a pass of the loop.
    #[cfg(test)]
    pub(crate) fn decided_ahead(&self) -> usize {
        self.decisions
            .lock_recover()
            .ahead
            .decided
            .values()
            .flatten()
            .count()
    }

    /// Ask the session's loop to make `launch` in `workspace` at `place`,
    /// opening the tool `context` names when the launch opens one, and wait
    /// for it: the answer is the same one the shell's own launches get. The
    /// place says where the window this launch starts stands; a launch of an
    /// app the shell already shows brings that window forward instead of
    /// starting one, and the place has nothing to say about it.
    ///
    /// # Errors
    /// The loop did not answer in time, more launches are waiting than a
    /// person's apps ask for, or the launch did not start.
    pub fn ask(
        &self,
        launch: tilo_app_launch::Launch,
        workspace: &str,
        place: LaunchPlace,
        context: Option<String>,
    ) -> Result<(), String> {
        let (reply, answered): (SyncSender<Result<(), String>>, _) =
            std::sync::mpsc::sync_channel(1);
        self.hand_over(LaunchRequest {
            generation: None,
            launch,
            workspace: workspace.to_owned(),
            place,
            context,
            windowless: false,
            reply: Box::new(move |result| {
                let _ = reply.send(result);
            }),
        })?;
        match answered.recv_timeout(LAUNCH_ANSWER_WAIT) {
            Ok(result) => result,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                Err("the session did not answer the launch in time".into())
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                Err("the session gave the launch up".into())
            }
        }
    }

    /// Start `launch` in `workspace` at `place` on the loop's next pass, and tell `reply` how it
    /// went then: for the loop itself, which hands the launch over and never waits for it.
    ///
    /// # Errors
    /// More launches are waiting than a person's apps ask for.
    pub(crate) fn launch_soon(
        &self,
        launch: tilo_app_launch::Launch,
        workspace: &str,
        place: LaunchPlace,
        reply: impl FnOnce(Result<(), String>) + Send + 'static,
    ) -> Result<(), String> {
        self.hand_over(LaunchRequest {
            generation: None,
            launch,
            workspace: workspace.to_owned(),
            place,
            context: None,
            windowless: false,
            reply: Box::new(reply),
        })
    }

    /// Hand `request` to the session's loop, the only thread that starts a process, and wake it.
    ///
    /// # Errors
    /// More launches are waiting than a person's apps ask for.
    fn hand_over(&self, request: LaunchRequest) -> Result<(), String> {
        {
            let mut waiting = self.waiting.lock_recover();
            if waiting.len() >= MAX_WAITING_LAUNCHES {
                return Err("too many launches are waiting for this session".into());
            }
            waiting.push(request);
        }
        self.wake_loop();
        Ok(())
    }

    /// Wake the session's loop: something waits for its next pass.
    fn wake_loop(&self) {
        let wake = self.wake.lock_recover().clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    /// The launches waiting for this pass, oldest first: taken once, by the loop that starts them.
    pub(crate) fn take_waiting(&self) -> Vec<LaunchRequest> {
        let mut waiting = std::mem::take(&mut *self.waiting.lock_recover());
        let current = self.linked_generation();
        waiting.retain(|request| request.generation.is_none() || request.generation == current);
        waiting
    }

    /// Whether a launch waits for the loop: what a pass that starts nothing else still has to
    /// settle.
    pub(crate) fn waiting(&self) -> bool {
        !self.waiting.lock_recover().is_empty() || self.decided.waiting()
    }

    /// The apps this device has, as `lists` last read them: what a service
    /// asking the launcher is told of every app it could open — its name,
    /// what it offers while it is not running, and the capabilities its
    /// signed manifest declares, which decide the reach the device's
    /// settings app has. Nothing is offered until a session lends them. A change of the lists
    /// lets go the decisions made ahead for the apps it changed and decides them again at once:
    /// a session with nothing to draw has no pass that would.
    pub fn watching(self: &std::sync::Arc<Self>, lists: crate::lists::Lists) {
        let launches = std::sync::Arc::downgrade(self);
        let moved = std::sync::Arc::clone(&self.grants_moved);
        lists.on_change(move || {
            moved.notify_waiters();
            if let Some(launches) = launches.upgrade() {
                launches.decide_next_ahead();
            }
        });
        *self.applications.lock_recover() = Some(lists);
    }

    /// Wait until the app lists are read again and the packages they hold moved since `after`:
    /// what a follow refused for an app's missing grant waits on, so it asks again once a grant
    /// can have changed and never on a timer.
    pub async fn wait_for_grants(&self, after: u64) {
        loop {
            let moved = self.grants_moved.notified();
            tokio::pin!(moved);
            moved.as_mut().enable();
            if self.grants() != after {
                return;
            }
            moved.await;
        }
    }

    /// Whether the signed manifest of the app `app` declares `files.open`: the ceiling the tools
    /// service checks before it opens a file for an app that is not Files. An app this device did
    /// not install, or whose manifest does not declare it, opens none.
    #[must_use]
    pub fn declares_files_open(&self, app: &str) -> bool {
        self.applications
            .lock_recover()
            .as_ref()
            .is_some_and(|lists| lists.latest().files_open(app))
    }

    /// A number that moves on an install, an update or a removal, which may change what an app
    /// declares it reads ([`crate::lists::AppLists::packages_mark`]); reading the same packages
    /// again moves nothing. A reading refused at one number is decided again at the next. Zero
    /// before any lists are read.
    #[must_use]
    pub fn grants(&self) -> u64 {
        self.applications
            .lock_recover()
            .as_ref()
            .map_or(0, |lists| lists.latest().packages_mark())
    }

    /// Whether the signed manifest of the app `app` declares the resource kind `kind`
    /// (`[resources] kinds`): what a package reads of the person's own state beyond its records,
    /// as the device's list of installed apps. An app this device did not install declares none.
    #[must_use]
    pub fn declares_kind(&self, app: &str, kind: &str) -> bool {
        self.applications
            .lock_recover()
            .as_ref()
            .is_some_and(|lists| {
                lists
                    .latest()
                    .resource_kinds
                    .get(app)
                    .is_some_and(|kinds| kinds.iter().any(|declared| declared == kind))
            })
    }

    /// Record that `pid` runs `app` in `workspace` , as this session started it: the app's
    /// connection is admitted from here. A pid whose process cannot be read is recorded by nothing
    /// and starts an app that reaches no service.
    /// `sandboxed` is whether the launch runs in the launcher's own sandbox, which only a
    /// package's is.
    pub fn started(&self, pid: u32, app: &str, workspace: &str, sandboxed: bool) {
        self.record(pid, app, workspace, sandboxed, false, false);
    }

    /// [`Self::started`] for a surface the session runs itself: the only launch that is the
    /// session's own program ([`Self::own_program`]).
    pub fn started_surface(&self, pid: u32, app: &str, workspace: &str) {
        self.record(pid, app, workspace, false, false, true);
    }

    /// [`Self::started`] for a package launch with no window
    /// ([`LauncherServices::windowless`]): its connection takes the app's actions on its records
    /// and is never handed an `open`, until the shell asks its process for a window.
    pub fn started_windowless(&self, pid: u32, app: &str, workspace: &str) {
        self.record(pid, app, workspace, true, true, false);
    }

    fn record(
        &self,
        pid: u32,
        app: &str,
        workspace: &str,
        sandboxed: bool,
        windowless: bool,
        own: bool,
    ) {
        let Some(start) = start_time(pid) else {
            tracing::warn!(
                pid,
                %app,
                "a started app's process could not be read: its connection reaches no service"
            );
            return;
        };
        self.started.lock_recover().insert(
            pid,
            Launch {
                app: app.to_owned(),
                workspace: workspace.to_owned(),
                start,
                sandboxed,
                own,
                windowless,
                every_workspace: false,
                tab: None,
                original: None,
            },
        );
    }

    /// Record that `pid`, a process this session did not start, runs `app` with no window: an
    /// endpoint of the app's records the login runs beside this session, such as the Files
    /// daemon. Its connections are admitted as the app's and take its actions on its records, for
    /// every workspace it names, since the endpoint serves them all; it has no workspace of its
    /// own, and an `open` is never handed to it. A pid whose process cannot be read is recorded by
    /// nothing.
    pub fn endpoint(&self, pid: u32, app: &str) {
        self.record(pid, app, "", false, true, false);
        if let Some(launch) = self.started.lock_recover().get_mut(&pid) {
            launch.every_workspace = true;
        }
    }

    /// Record that the session is about to connect window `instance` of `app` in `workspace` , a
    /// window of the launch whose process is `launch` while it runs. A window has one record:
    /// recording it again replaces the one it had. Only the session records windows, and only the
    /// connection naming the instance spends the record.
    pub fn window(&self, app: &str, workspace: &str, instance: u64, launch: Option<u32>) {
        // A launch that ran with no window shows one from here on.
        if let Some(pid) = launch
            && let Some(launched) = self.started.lock_recover().get_mut(&pid)
        {
            launched.windowless = false;
        }
        let mut windows = self.windows.lock_recover();
        windows.retain(|window| !window.is(app, workspace, instance));
        windows.push(Window {
            generation: self.linked_generation(),
            app: app.to_owned(),
            workspace: workspace.to_owned(),
            instance,
            launch,
            no_view: false,
            ticket: None,
        });
    }

    /// Record that the session is about to connect the call `call` of `app` in `workspace`, which
    /// shows nothing: an agent's step or the workspace starts the app's code without a view. The
    /// broker admits the connection as that call, and hands it no view to open. `ticket` is the
    /// session's id of the decision that vouches for this connection.
    pub fn record_no_view(&self, app: &str, workspace: &str, call: u64, ticket: Option<u64>) {
        let mut windows = self.windows.lock_recover();
        windows.retain(|window| !window.is(app, workspace, call));
        windows.push(Window {
            generation: self.linked_generation(),
            app: app.to_owned(),
            workspace: workspace.to_owned(),
            instance: call,
            launch: None,
            no_view: true,
            ticket,
        });
    }

    /// The session gave the connection it recorded up before the broker could attest it: its record
    /// ends.
    pub fn window_withdrawn(&self, app: &str, workspace: &str, instance: u64) {
        self.windows
            .lock_recover()
            .retain(|window| !window.is(app, workspace, instance));
    }

    /// Record that the session is about to connect the shell-ui socket for window `instance` of
    /// `app`, which the launch in `launcher` runs: the shell-ui service reads it for a connection
    /// from the session's own process.
    #[must_use]
    pub fn window_shell_ui(&self, app: &str, launcher: u32, instance: u64) -> uuid::Uuid {
        let assignment = uuid::Uuid::new_v4();
        self.shell_ui
            .lock_recover()
            .insert(assignment, (app.to_owned(), launcher, instance));
        assignment
    }

    /// The launch a connection from the session's own process for a window of `app` belongs to,
    /// and the tab that window takes: the one it recorded while making the connection.
    pub fn take_window_shell_ui(&self, app: &str, assignment: uuid::Uuid) -> Option<(u32, u64)> {
        let mut pending = self.shell_ui.lock_recover();
        if pending.get(&assignment)?.0 != app {
            return None;
        }
        let (_, launcher, instance) = pending.remove(&assignment)?;
        drop(pending);
        Some((launcher, instance))
    }

    /// The apps this session started in the launcher's sandbox, and that still run: the ones a
    /// portal answer can name a reference for.
    #[must_use]
    pub fn sandboxed_apps(&self) -> Vec<String> {
        let mut apps: Vec<String> = self
            .started
            .lock_recover()
            .iter()
            .filter(|(pid, launch)| launch.sandboxed && start_time(**pid) == Some(launch.start))
            .map(|(_, launch)| launch.app.clone())
            .collect();
        apps.sort();
        apps.dedup();
        apps
    }

    /// The apps this session started that still run, one entry per app: what an application-opened
    /// trigger follows, so an app the person starts again after closing it shows up again.
    #[must_use]
    pub fn running_apps(&self) -> std::collections::BTreeSet<String> {
        self.started
            .lock_recover()
            .iter()
            .filter(|(pid, launch)| !launch.windowless && start_time(**pid) == Some(launch.start))
            .map(|(_, launch)| launch.app.clone())
            .collect()
    }

    /// The workspace of the launch that `pid` is or was started by, when it runs `app` : the app a
    /// connection came from, as the window it names.
    pub fn workspace_of(&self, pid: u32, app: &str) -> Option<String> {
        self.ancestor(pid, |launch| launch.app == app && !launch.every_workspace)
            .map(|(_, launch)| launch.workspace)
    }

    /// The launch `pid` started is the one the shell held tab `tab` for: its window takes that tab,
    /// whatever the window calls its app.
    pub fn held_for(&self, pid: u32, tab: u64) {
        if let Some(launch) = self.started.lock_recover().get_mut(&pid) {
            launch.tab = Some(tab);
        }
    }

    /// The tab the shell held for the launch `pid` is or descends from, while that launch lives:
    /// the window of `pid` belongs to that launch however it names its app (a program whose
    /// window says `glxgears` started from the desktop entry `kg-glxgears`).
    #[must_use]
    pub fn held_tab_of(&self, pid: u32) -> Option<u64> {
        self.ancestor(pid, |launch| launch.tab.is_some())
            .and_then(|(_, launch)| launch.tab)
    }

    /// The app and workspace of the sandboxed launch `pid` is or descends from, while it runs.
    #[must_use]
    pub fn sandboxed_launch_of(&self, pid: u32) -> Option<(String, String)> {
        self.ancestor(pid, |launch| launch.sandboxed)
            .map(|(_, launch)| (launch.app, launch.workspace))
    }

    /// The launch `pid` is or descends from, while that launch still runs: the app window a process
    /// belongs to, so two windows of one app are told apart rather than the app being asked about
    /// as a whole.
    #[must_use]
    pub fn launch_of(&self, pid: u32) -> Option<u32> {
        self.ancestor(pid, |_| true).map(|(launched, _)| launched)
    }

    /// The app this session launched that `pid` descends from, while that launch still runs: the
    /// app a program of the login is running in, such as the terminal that started it. `None` when
    /// no launch is an ancestor of `pid` .
    #[must_use]
    pub fn app_of_descendant(&self, pid: u32) -> Option<String> {
        self.ancestor(pid, |_| true).map(|(_, launch)| launch.app)
    }

    /// Whether `app` is a program this session runs itself, as its surfaces are, rather than a
    /// package the launcher sandboxes: the session's own code reads the person's own state, and a
    /// package's reads what it declares.
    ///
    /// Only a surface that still runs counts. Any other live launch under the same id, a package,
    /// a host app or an endpoint, makes it no: an app cannot be taken for the session's own by
    /// naming a surface's id, or the id of a program that ran or runs beside it.
    #[must_use]
    pub fn own_program(&self, app: &str) -> bool {
        let live: Vec<bool> = self
            .started
            .lock_recover()
            .iter()
            .filter(|(pid, launch)| launch.app == app && start_time(**pid) == Some(launch.start))
            .map(|(_, launch)| launch.own)
            .collect();
        !live.is_empty() && live.iter().all(|own| *own)
    }

    /// The first launch `pid` is or descends from that `wanted` takes, while it still runs.
    fn ancestor(&self, pid: u32, wanted: impl Fn(&Launch) -> bool) -> Option<(u32, Launch)> {
        let lineage = ancestry(pid);
        // Process ids have no relationship to ancestry. Start at the
        // process that connected and walk towards its parents in order.
        let started = self.started.lock_recover();
        let (launched, launch) = lineage.into_iter().find_map(|candidate| {
            let launch = started.get(&candidate)?;
            wanted(launch).then(|| (candidate, launch.clone()))
        })?;
        drop(started);
        (start_time(launched) == Some(launch.start)).then_some((launched, launch))
    }

    /// The start time of the process `pid` started and whether that launch runs with no window,
    /// when that process is the launch of `app` and still runs: in `workspace` for a window, and
    /// for whichever workspace its connection names when it is the app's windowless endpoint,
    /// which serves every workspace the session holds.
    fn live_launch(&self, pid: u32, app: &str, workspace: &str) -> Option<(u64, bool)> {
        let (start, windowless) = match self.started.lock_recover().get(&pid) {
            Some(launch)
                if launch.app == app
                    && (launch.every_workspace || launch.workspace == workspace) =>
            {
                (launch.start, launch.windowless)
            }
            _ => return None,
        };
        (start_time(pid) == Some(start)).then_some((start, windowless))
    }

    /// The start time of the process `pid` this session started, when that process is the launch
    /// of `app` in `workspace` and is still alive: what a service admits a launcher's connection by.
    pub fn started_at(&self, pid: u32, app: &str, workspace: &str) -> Option<u64> {
        self.live(pid, app, workspace)
    }

    /// The start time of the process `pid` started, when that process is the launch of `app` in
    /// `workspace` and still runs.
    fn live(&self, pid: u32, app: &str, workspace: &str) -> Option<u64> {
        self.live_launch(pid, app, workspace)
            .map(|(start, _)| start)
    }

    /// The window record a connection from the session's own process naming `app` in `workspace`
    /// and `instance` spends, while the launch it belongs to runs. Nothing else spends it, and it
    /// is spent once.
    fn take_window(
        &self,
        pid: u32,
        app: &str,
        workspace: &str,
        instance: Option<u64>,
    ) -> Option<AuthenticatedApplicationLaunch> {
        if pid != std::process::id() {
            return None;
        }
        let instance = instance.filter(|instance| *instance != 0)?;
        let record = {
            let mut windows = self.windows.lock_recover();
            let index = windows
                .iter()
                .position(|window| window.is(app, workspace, instance))?;
            windows.remove(index)
        };
        if record.generation != self.linked_generation() {
            return None;
        }
        if let Some(launch) = record.launch
            && self.live(launch, app, workspace).is_none()
        {
            // The window's launch is over: its windows went with it.
            return None;
        }
        Some(AuthenticatedApplicationLaunch {
            continuation_instance: Some(instance),
            launch_ticket: record
                .ticket
                .or_else(|| record.launch.and_then(|launch| self.ticket_of(launch))),
            windowless: record.no_view,
            opened_for: None,
            opened_with: None,
        })
    }
}

impl Window {
    fn is(&self, app: &str, workspace: &str, instance: u64) -> bool {
        self.app == app && self.workspace == workspace && self.instance == instance
    }
}

impl Launches {
    /// Start `app` in the workspace `workspace` names at `place`, opening `record` of it when one
    /// is named: [`LauncherServices::launch`], for a caller that names the workspace by its id (the
    /// device's daemon, for the apps it admits).
    ///
    /// # Errors
    /// `app` names nothing this session starts, or the launch did not start.
    pub(crate) fn launch_in(
        &self,
        app: &str,
        workspace: &str,
        record: Option<&str>,
        place: &LaunchPlace,
    ) -> Result<(), String> {
        let launch = if let Some(record) = record {
            tilo_app_launch::Launch::Record {
                app: app.to_owned(),
                record: record.to_owned(),
                visitor: false,
            }
        } else {
            match tilo_app_launch::Launch::parse(app) {
                Some(launch) => launch,
                None => return Err(format!("{app} is not an application")),
            }
        };
        if matches!(
            launch,
            tilo_app_launch::Launch::Window { .. } | tilo_app_launch::Launch::Crashed { .. }
        ) {
            return Err(format!("{app} starts no process"));
        }
        self.ask(launch, workspace, place.clone(), None)
    }
}

impl LauncherServices for Launches {
    /// This device's apps, as its lists last read them: what an app or a service asking the action
    /// API may open here, and what each app declared it may do.
    fn applications(&self) -> Vec<LaunchableApplication> {
        self.applications
            .lock_recover()
            .as_ref()
            .map(|lists| lists.latest().launchable.clone())
            .unwrap_or_default()
    }

    /// Start `app` in `workspace` at `place`, opening `record` of it when the
    /// broker named one: the launch is made by the session's loop, on the
    /// same path the shell's own launches take, and the answer here is that
    /// pass's.
    ///
    /// # Errors
    /// `app` names nothing this session starts, or the launch did not start.
    fn launch(
        &self,
        app: &str,
        workspace: &Workspace,
        record: Option<&str>,
        place: &LaunchPlace,
    ) -> Result<(), String> {
        self.launch_in(app, &workspace.id().to_string(), record, place)
    }

    fn attest_process(&self, pid: u32, app: &str, workspace: &str) -> bool {
        self.live(pid, app, workspace).is_some()
    }

    /// Have package `app` run with no window in `workspace`, for a call that shows nothing: the
    /// session's loop starts it unless its process runs there already, and the start's answer is
    /// the one returned. An app whose code runs in a tilolang process is started the same way,
    /// which runs it with no view; one that is no package has no such start.
    ///
    /// # Errors
    /// More launches are waiting than a person's apps ask for.
    fn windowless(
        &self,
        app: &str,
        workspace: &str,
        record: Option<&str>,
        _caller: Option<&tilo_actions::remote::Caller>,
    ) -> Result<Option<tilo_broker_core::services::WindowlessStart>, String> {
        let launch = match (record, tilo_app_launch::Launch::parse(app)) {
            // A record the invocation names: the app opens or founds it, as a window launched on
            // it does.
            (Some(record), _) => tilo_app_launch::Launch::Record {
                app: app.to_owned(),
                record: record.to_owned(),
                visitor: false,
            },
            (None, Some(launch @ tilo_app_launch::Launch::Package { open: None, .. })) => launch,
            // A tilolang app's call starts its code with no view, whether or not its launch
            // parses as a package: nothing of it opens a window.
            (None, _) if tilo_runtime::device::package_runs::runs_in_process(app) => {
                tilo_app_launch::Launch::Package {
                    app: app.to_owned(),
                    open: None,
                }
            }
            (None, _) => return Ok(None),
        };
        let (reply, started) = tokio::sync::oneshot::channel();
        self.hand_over(LaunchRequest {
            generation: None,
            launch,
            workspace: workspace.to_owned(),
            place: LaunchPlace::Aside,
            context: None,
            windowless: true,
            reply: Box::new(move |result| {
                let _ = reply.send(result);
            }),
        })?;
        Ok(Some(started))
    }

    /// The connection proved the process the session started is the one holding it (the kernel's
    /// credentials and the challenge answered on them): the launch stands only while both name it.
    fn attest_executing_process(
        &self,
        launcher_pid: u32,
        peer: &runtime_portal::process_binding::ExecutingPeer,
        app: &str,
        workspace: &str,
    ) -> bool {
        self.live(launcher_pid, app, workspace)
            .is_some_and(|start| peer.belongs_to(launcher_pid, start))
    }

    /// A launched app's record stays for its whole life; the session's own
    /// record for a window of it is spent by the one connection naming the
    /// window's instance.
    fn authenticated_launch(
        &self,
        pid: u32,
        app: &str,
        workspace: &str,
        window_instance: Option<u64>,
    ) -> Result<Option<AuthenticatedApplicationLaunch>, String> {
        if let Some((_, windowless)) = self.live_launch(pid, app, workspace) {
            return Ok(Some(AuthenticatedApplicationLaunch {
                continuation_instance: None,
                // The socket resolves this launch id on the link that admitted it.
                launch_ticket: self.ticket_of(pid),
                windowless,
                opened_for: None,
                opened_with: None,
            }));
        }
        Ok(self.take_window(pid, app, workspace, window_instance))
    }
}

/// A process's start time, in clock ticks since boot, read from `/proc/<pid>/stat` : what tells a
/// process from a later one that reused its pid.
fn start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // comm is parenthesised and may hold spaces or parentheses: index from the last ')'. Field 3
    // (state) comes first, so starttime is field 19.
    let rest = stat.rsplit_once(") ")?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    tilo_failure::ignored!(
        "a stat field that is no number names no process start",
        fields.get(19)?.parse().ok()
    )
}

/// Let a program the session held go on, once the launch it runs is recorded.
fn release_held(hold: Option<launcher::launch_hold::LaunchHold>) {
    let Some(hold) = hold else {
        return;
    };
    if let Err(error) = hold.release() {
        tracing::warn!(%error, "a held program was not released to its session");
    }
}

/// End the process `pinned` pins, a launch the daemon did not record: the launch ends as one that
/// ended before its window could open, and says so in its tab.
fn end_unrecorded(pinned: Option<&std::os::fd::OwnedFd>) {
    if let Some(pinned) = pinned
        && let Err(error) =
            rustix::process::pidfd_send_signal(pinned, rustix::process::Signal::TERM)
        && error != rustix::io::Errno::SRCH
    {
        tracing::error!(%error, "a launch the daemon did not record could not be ended");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use tilo_test_env::SpawnUnderEnvLock as _;

    tilo_test_env::scenario! {
        #[cfg(target_os = "linux")]
        fn a_connection_is_admitted_as_the_launch_or_window_it_names_while_that_runs;

        phase a_window_connection_is_spent_once_by_the_window_it_names;
        // A window's own connection is spent by the one connection naming its app, workspace and
        // instance, and only the session's own process makes one: nothing else is admitted by it, and
        // nothing is left for a second.
        {
            let launches = Launches::default();
            let app = "so.tilo.code.window";
            let workspace = "workspace-window";
            let session = std::process::id();
            launches.window(app, workspace, 42, None);

            assert!(
                launches
                    .authenticated_launch(session, app, "other-workspace", Some(42))
                    .unwrap()
                    .is_none(),
                "a window of another workspace"
            );
            assert!(
                launches
                    .authenticated_launch(session, app, workspace, Some(41))
                    .unwrap()
                    .is_none(),
                "another window"
            );
            assert!(
                launches
                    .authenticated_launch(u32::MAX, app, workspace, Some(42))
                    .unwrap()
                    .is_none(),
                "only the session connects a window"
            );

            let bound = launches
                .authenticated_launch(session, app, workspace, Some(42))
                .unwrap()
                .expect("the window's own connection");
            assert_eq!(bound.continuation_instance, Some(42));
            assert!(
                launches
                    .authenticated_launch(session, app, workspace, Some(42))
                    .unwrap()
                    .is_none(),
                "spent by its connection"
            );
        }

        phase a_windowless_launch_is_admitted_as_one_until_it_shows_a_window;
        // An app started with no window is admitted as such in its own workspace alone, is no app
        // the person opened, and shows a window once the shell asks its process for one.
        {
            let launches = Launches::default();
            let (app, workspace) = ("so.tilo.chat", "workspace-windowless");
            let process = std::process::id();
            launches.started_windowless(process, app, workspace);

            let admitted = |workspace| launches.authenticated_launch(process, app, workspace, None);
            assert!(admitted(workspace).unwrap().expect("its launch").windowless);
            assert!(admitted("another-workspace").unwrap().is_none());
            assert!(
                launches.running_apps().is_empty(),
                "no app the person opened"
            );

            launches.window(app, workspace, 7, Some(process));
            assert!(!admitted(workspace).unwrap().expect("its launch").windowless);
            assert!(launches.running_apps().contains(app));
        }

        phase a_launch_is_vouched_for_with_the_ticket_the_daemon_answered;
        // The process the session started for a launch the daemon decided presents the daemon's
        // ticket, and no other: it is what the app's connection is vouched for with, and a
        // process bound to a launch the daemon heard nothing of reaches no workspace.
        {
            let launches = Launches::default();
            let (app, workspace) = ("so.tilo.mail", "workspace-mail");
            let process = std::process::id();
            launches.started(process, app, workspace, true);
            assert!(
                launches
                    .authenticated_launch(process, app, workspace, None)
                    .unwrap()
                    .expect("the live launch")
                    .launch_ticket
                    .is_none(),
                "a launch the daemon did not decide presents no ticket"
            );
            launches.started_as(41, process);
            assert!(
                tilo_rt::block_on(launches.recorded_ticket(0, 41)).unwrap().is_none(),
                "a launch no daemon recorded is vouched for by nothing"
            );
        }

        phase a_withdrawn_window_connection_admits_nothing;
        // The session gave the connection up before the broker saw it: the record ends with it, and
        // nothing is admitted for that window.
        {
            let launches = Launches::default();
            let app = "so.tilo.code.withdrawn";
            let workspace = "workspace-withdrawn";
            let session = std::process::id();
            launches.window(app, workspace, 9, None);
            launches.window_withdrawn(app, workspace, 9);
            assert!(
                launches
                    .authenticated_launch(session, app, workspace, Some(9))
                    .unwrap()
                    .is_none()
            );
        }

        phase a_window_of_an_ended_launch_is_not_admitted;
        // A window of a launch runs in that launch's process: once the process is over its windows are
        // too, and their connections are nobody's.
        {
            let launches = Launches::default();
            let app = "so.tilo.code.ended";
            let workspace = "workspace-ended";
            let mut child = std::process::Command::new("sleep")
                .arg("30")
                .spawn_locked()
                .expect("a process to launch");
            launches.started(child.id(), app, workspace, true);
            launches.window(app, workspace, 7, Some(child.id()));
            child.kill().ok();
            child.wait().ok();

            assert!(
                launches
                    .authenticated_launch(std::process::id(), app, workspace, Some(7))
                    .unwrap()
                    .is_none(),
                "the launch that made the window is over"
            );
        }

        phase a_windowless_endpoint_is_admitted_as_its_app_and_says_so;
        // An endpoint the login runs with no window is admitted as its app in its workspace, and says
        // so: the broker hands it the app's actions on its records and never an `open`. It is neither
        // another app's, another workspace's, nor a later process that reused its pid.
        {
            let launches = Launches::default();
            let app = "so.tilo.file-explorer";
            let workspace = "workspace-files";
            let mut child = std::process::Command::new("sleep")
                .arg("30")
                .spawn_locked()
                .expect("a process to launch");
            launches.endpoint(child.id(), app);

            assert!(
                launches
                    .authenticated_launch(std::process::id(), app, workspace, None)
                    .unwrap()
                    .is_none(),
                "another process is not the endpoint"
            );
            assert!(
                launches
                    .authenticated_launch(child.id(), "so.tilo.notes", workspace, None)
                    .unwrap()
                    .is_none(),
                "another app"
            );
            assert!(
                launches
                    .authenticated_launch(child.id(), app, "another-workspace", None)
                    .unwrap()
                    .is_some(),
                "the endpoint serves every workspace the session holds"
            );
            let admitted = launches
                .authenticated_launch(child.id(), app, workspace, None)
                .unwrap()
                .expect("the endpoint's connection");
            assert!(admitted.windowless, "it takes actions and never an open");
            assert!(
                launches
                    .authenticated_launch(child.id(), app, workspace, None)
                    .unwrap()
                    .is_some(),
                "an endpoint's record stays for its whole life, as a launch's does"
            );

            child.kill().ok();
            child.wait().ok();
            assert!(
                launches
                    .authenticated_launch(child.id(), app, workspace, None)
                    .unwrap()
                    .is_none(),
                "the endpoint is over"
            );
        }
    }

    tilo_test_env::scenario! {
        #[cfg(target_os = "linux")]
        fn an_app_is_known_by_the_launch_that_still_runs;

        phase a_sandboxed_app_is_one_whose_sandboxed_launch_runs;
        // Only a launch that bound the store into its app, and still runs,
        // makes that app one whose files are answered with store paths: an app
        // the launch bound no store into has none, and neither has one whose
        // sandbox is over.
        {
            let launches = Launches::default();
            let mut child = std::process::Command::new("sleep")
                .arg("30")
                .spawn_locked()
                .expect("a process to launch");
            launches.started(child.id(), "so.tilo.sandboxed", "workspace-sandboxed", true);
            launches.started(
                std::process::id(),
                "so.tilo.host",
                "workspace-sandboxed",
                false,
            );

            assert_eq!(launches.sandboxed_apps(), ["so.tilo.sandboxed".to_owned()]);

            child.kill().ok();
            child.wait().ok();
            assert!(
                launches.sandboxed_apps().is_empty(),
                "the sandbox that was bound is over"
            );
        }

        phase a_process_is_named_by_the_sandboxed_launch_it_runs_in;
        // A sandboxed launch names every process in it, while it runs; a program an unsandboxed
        // launch started (a terminal's) is named by none.
        {
            let launches = Launches::default();
            let mut child = std::process::Command::new("sleep")
                .arg("30")
                .spawn_locked()
                .expect("a process to launch");
            launches.started(
                std::process::id(),
                "so.tilo.terminal",
                "workspace-shell",
                false,
            );
            assert_eq!(launches.sandboxed_launch_of(child.id()), None);
            launches.started(child.id(), "so.tilo.meet", "workspace-call", true);
            assert_eq!(
                launches.sandboxed_launch_of(child.id()),
                Some(("so.tilo.meet".to_owned(), "workspace-call".to_owned()))
            );
            assert_eq!(
                launches.sandboxed_launch_of(std::process::id()),
                None,
                "a process outside the sandbox"
            );
            child.kill().ok();
            child.wait().ok();
            assert_eq!(launches.sandboxed_launch_of(child.id()), None, "the sandbox is over");
        }

        phase a_program_s_app_is_the_launch_it_descends_from;
        // A program's app is the launch it descends from, while that launch runs: the terminal that
        // started it, not any other launch of the session.
        {
            let launches = Launches::default();
            let mut child = std::process::Command::new("sleep")
                .arg("30")
                .spawn_locked()
                .expect("a process to launch");
            assert_eq!(launches.app_of_descendant(child.id()), None, "no launch");

            launches.started(
                std::process::id(),
                "so.tilo.terminal",
                "workspace-shell",
                false,
            );
            assert_eq!(
                launches.app_of_descendant(std::process::id()).as_deref(),
                Some("so.tilo.terminal"),
                "the app of a process the session started"
            );
            assert_eq!(
                launches.app_of_descendant(child.id()).as_deref(),
                Some("so.tilo.terminal"),
                "the app of a program running under it"
            );
            launches.started(child.id(), "so.tilo.browser", "workspace-page", true);
            assert_eq!(launches.launch_of(child.id()), Some(child.id()));
            assert_eq!(
                launches.app_of_descendant(child.id()).as_deref(),
                Some("so.tilo.browser")
            );

            child.kill().ok();
            child.wait().ok();
            assert_eq!(
                launches.app_of_descendant(std::process::id()).as_deref(),
                Some("so.tilo.terminal"),
                "the launch still runs"
            );
        }
    }

    /// The shell-ui service learns which launch a window connection from the session's own process
    /// belongs to, once for each window it connects.
    #[test]
    fn a_window_s_shell_ui_connection_names_its_launch_once() {
        let launches = Launches::default();
        let first = launches.window_shell_ui("so.tilo.notes", 1234, 99);
        let second = launches.window_shell_ui("so.tilo.notes", 1235, 101);
        assert_eq!(launches.take_window_shell_ui("so.tilo.code", second), None);
        assert_eq!(
            launches.take_window_shell_ui("so.tilo.notes", second),
            Some((1235, 101))
        );
        assert_eq!(
            launches.take_window_shell_ui("so.tilo.notes", first),
            Some((1234, 99))
        );
        assert_eq!(
            launches.take_window_shell_ui("so.tilo.notes", first),
            None,
            "spent by its connection"
        );
        assert_eq!(launches.take_window_shell_ui("so.tilo.notes", second), None);
    }

    fn order(ticket: u64, app: &str) -> runtime_collab::wire::shell::LaunchOrder {
        runtime_collab::wire::shell::LaunchOrder {
            ticket,
            app: app.to_owned(),
            title: app.to_owned(),
            workspace: "w".to_owned(),
            window: None,
            windowless: false,
            command: runtime_collab::wire::shell::OrderCommand::Hosted,
        }
    }

    fn key(app: &str) -> (String, String) {
        (app.to_owned(), "w".to_owned())
    }

    /// An open of an app takes the launch the daemon decided ahead for it, for the open's own tab,
    /// and nothing else does: an open naming a record, an agent's or one that shows nothing asks
    /// the daemon itself.
    #[test]
    fn an_open_takes_the_launch_decided_ahead_for_its_app() {
        use runtime_collab::wire::shell::LaunchAsk;
        let mut ahead = Ahead::default();
        let (notes, chat) = (1, 1);
        let apps = [("so.tilo.notes", Some(notes)), ("so.tilo.chat", Some(chat))];
        assert_eq!(ahead.next("w", apps).1.as_deref(), Some("so.tilo.notes"));
        assert_eq!(
            ahead.next("w", apps).1,
            None,
            "one decision is asked at a time"
        );
        assert_eq!(
            ahead.answered(&key("so.tilo.notes"), order(5, "so.tilo.notes")),
            None
        );
        assert_eq!(ahead.next("w", apps).1.as_deref(), Some("so.tilo.chat"));
        assert_eq!(
            ahead.answered(&key("so.tilo.chat"), order(6, "so.tilo.chat")),
            None
        );
        assert_eq!(ahead.next("w", apps).1, None, "every app is decided");

        let mut open = LaunchAsk::package("so.tilo.notes", "w");
        open.window = Some(42);
        let mut record = open.clone();
        record.open = Some("tilo://record".to_owned());
        assert_eq!(
            ahead.take(&record),
            None,
            "an open of a record asks the daemon"
        );
        let mut as_agent = open.clone();
        as_agent.member = Some("agent".to_owned());
        assert_eq!(
            ahead.take(&as_agent),
            None,
            "an agent's open asks the daemon"
        );
        let taken = ahead.take(&open).expect("the open takes the decision");
        assert_eq!((taken.ticket, taken.window), (5, Some(42)));
        let mut decisions = Decisions::default();
        let issued = decisions.keep(taken, Some(&open), true);
        assert_eq!(
            decisions.issued.get(&issued.ticket).unwrap().window,
            Some(42),
            "its tab is named as it starts"
        );
        assert_eq!(ahead.take(&open), None, "a decision is taken once");
        assert_eq!(
            ahead.next("w", apps).1.as_deref(),
            Some("so.tilo.notes"),
            "the next pass has the app decided again"
        );
    }

    /// The lists moving lets go only the decisions of an app installed again or removed, to be
    /// made again: a move that left an app's package as it was keeps its decision.
    #[test]
    fn a_move_of_the_lists_lets_go_only_the_decisions_of_an_app_that_changed() {
        let mut ahead = Ahead::default();
        let (notes, chat) = (1, 1);
        let apps = [("so.tilo.chat", Some(chat)), ("so.tilo.notes", Some(notes))];
        assert_eq!(ahead.next("w", apps).1.as_deref(), Some("so.tilo.chat"));
        assert_eq!(
            ahead.answered(&key("so.tilo.chat"), order(6, "so.tilo.chat")),
            None
        );
        assert_eq!(ahead.next("w", apps).1.as_deref(), Some("so.tilo.notes"));

        // The lists are read again with every app's package as it was, as they are while another
        // device joins: Chat's decision is kept, and Notes's is still asked for.
        let (stale, next) = ahead.next("w", apps);
        assert!(
            stale.is_empty(),
            "a move that changed no app's package lets no decision go: {stale:?}"
        );
        assert_eq!(next, None, "while one is asked for, no other is");

        // Notes is updated while its decision is asked for, and another app is installed: the
        // answer is let go and Notes decided again; Chat's decision stays.
        let updated = [
            ("so.tilo.notes", Some(2)),
            ("so.tilo.chat", Some(chat)),
            ("so.tilo.passwords", Some(1)),
        ];
        assert!(ahead.next("w", updated).0.is_empty());
        assert_eq!(
            ahead
                .answered(&key("so.tilo.notes"), order(7, "so.tilo.notes"))
                .map(|order| order.ticket),
            Some(7),
            "a decision asked for before its app was updated is let go"
        );
        assert_eq!(
            ahead.next("w", updated).1.as_deref(),
            Some("so.tilo.notes"),
            "the updated app is decided again"
        );
        assert_eq!(
            ahead.answered(&key("so.tilo.notes"), order(8, "so.tilo.notes")),
            None
        );

        // Chat is removed: its decision goes, and Notes's stays.
        let (stale, _) = ahead.next(
            "w",
            [("so.tilo.notes", Some(2)), ("so.tilo.passwords", Some(1))],
        );
        assert_eq!(
            stale.iter().map(|order| order.ticket).collect::<Vec<_>>(),
            vec![6],
            "only the removed app's decision is let go"
        );
        assert_eq!(
            ahead.decided.values().flatten().count(),
            1,
            "Notes's decision stays"
        );
    }
}
