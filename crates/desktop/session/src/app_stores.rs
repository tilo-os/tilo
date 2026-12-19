//! The resources of the apps the session's services run over, kept in the workspace the person
//! is in once the device's daemon holds it: the store the app's windows open, so the services,
//! the windows, an agent's programs and the person's other devices read and change one copy.

use tilo_lock::MutexRecover as _;
use tilo_session_client::daemon_documents::DID_NOT_ANSWER;

/// Whether this turn may yield the workspace move to a window's first frame.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoreMoveTurn {
    MayYield,
    MustPoll,
}

impl crate::Shared {
    /// Keep the apps' resources the services run over in the workspace the person is in, once the
    /// session holds it: the store the app's windows open, so the service, the windows, an agent's
    /// programs and the person's other devices read and change one copy.
    pub(crate) fn keep_app_stores(
        &self,
        runtime: &tokio::runtime::Handle,
        dispatch: Option<&dyn crate::app_wire::WorkspaceActions>,
    ) {
        if *self.app_stores.borrow() == AppStores::Kept {
            return;
        }
        let waits = |on: &'static str| *self.app_stores.borrow_mut() = AppStores::Waiting(on);
        // A move the last pass left waiting for the workspace's answers goes on only where this
        // pass asks it again; however else this pass ends (the move done, refused or failed, the
        // workspace gone or another one shown) the move ends, and what it was answered goes.
        let under_way = self.moving.borrow_mut().take();
        let Some(workspace) = self.handle.read(|tree| {
            tree.active_workspace()
                .map(tilo_desktop_model::Workspace::id)
        }) else {
            return waits("the session shows no workspace");
        };
        // A workspace the daemon does not hold yet (one still being founded) would refuse every
        // record moved there.
        let Some(standing) = self
            .view
            .as_ref()
            .and_then(|view| view.holds(workspace).then(|| view.revision()))
        else {
            return waits("the device's daemon does not hold the workspace the session shows yet");
        };
        // A move the workspace refused waits for how the workspace stands to move on, rather
        // than being asked again on every pass.
        if matches!(&*self.app_stores.borrow(), AppStores::Refused(held, _) if *held == standing) {
            return;
        }
        let workspace = workspace.to_string();
        // An app's records are the workspace's only once it runs the app: each it runs no version
        // of yet is installed first, as opening the app there installs it, so every device
        // holding the workspace decides the app's writes by the surface it installed.
        match self.install_apps(&workspace, standing, dispatch) {
            Installed::All => {}
            Installed::Waits(on) => return waits(on),
            // A person the workspace does not let install apps (an Editor) keeps the apps'
            // records where the services started them, on this device, and works in them there:
            // nothing is dropped, and the install is asked again only once how the workspace stands
            // here moves on (an owner added the app, or gave the person the right to).
            Installed::Refused(why) => {
                tracing::warn!(%why, "the apps the session runs were not installed in the workspace: their records stay on this device");
                *self.app_stores.borrow_mut() = AppStores::Refused(standing, why);
                return;
            }
        }
        let Some(store) = (self.held_stores)(workspace.clone(), runtime) else {
            return waits("this device's workspace service holds no store of the workspace");
        };
        // The move reads what the workspace has of each app before writing there. On the
        // session's loop each command is asked without waiting for it, and the answer is read on
        // the pass the store wakes the loop for ([`patience`]): an answer still on its way is the
        // move asked again then, never a workspace refusal, which would leave the records where
        // they are for good. A thread off the loop waits for the device's answers instead.
        //
        // Each pass asks the move again from its start, and reads what the passes before it were
        // answered ([`Replayed`]): the same move, the same writes, until it is whole.
        let step = match under_way {
            Some((into, step)) if into == workspace => step,
            _ => Replayed::new(),
        };
        let moved = {
            let _pass = step.pass();
            self.services.borrow_mut().keep_in_workspace(&store)
        };
        let kept = match moved {
            Ok(_) => AppStores::Kept,
            Err(error) if tilolang_tilo::runtime::store::not_answered(&error) => {
                *self.moving.borrow_mut() = Some((workspace, step));
                return waits("the device's store has not answered the move yet");
            }
            Err(error) => {
                tracing::warn!(%error, "the apps' resources are not kept in the workspace");
                AppStores::Refused(standing, error)
            }
        };
        if kept == AppStores::Kept {
            // What the apps' code calls of other apps goes over a connection the daemon vouches
            // for as that app, decided as their windows' calls are.
            if let Some(apps) = self.launch.clone() {
                let runtime = runtime.clone();
                let calls_in = workspace.clone();
                let connect: tilo_service::ConnectApp =
                    std::rc::Rc::new(move |from: &tilo_service::CallsFrom| {
                        let calls = std::rc::Rc::new(DecidedCalls::default());
                        let (opened, from, runtime) =
                            (std::rc::Rc::clone(&calls), from.clone(), runtime.clone());
                        let app = from.app.clone();
                        apps.connection_as(
                            &app,
                            &calls_in,
                            Box::new(move |connection| {
                                opened.settle(connection.and_then(|connection| {
                                    AppConnection::over(connection, &from, &runtime)
                                }));
                            }),
                        );
                        Ok(calls as std::rc::Rc<dyn tilo_service::AppCalls>)
                    });
                self.services
                    .borrow_mut()
                    .reach_workspace(&connect, &workspace, &self.wake_handle);
            } else {
                tracing::warn!("the apps' calls of other apps reach no workspace");
            }
        }
        *self.app_stores.borrow_mut() = kept;
    }
}

impl crate::Shared {
    /// Install, through the workspace's own `install` as an open does
    /// ([`tilo_app_host::install_request`]), each app the session's services run that `workspace`
    /// runs no version of: whether all of them run there now, the move waits, or the workspace
    /// refused one.
    fn install_apps(
        &self,
        workspace: &str,
        standing: u64,
        dispatch: Option<&dyn crate::app_wire::WorkspaceActions>,
    ) -> Installed {
        if let AppStores::Installing(asked) = &*self.app_stores.borrow() {
            let answers = asked.answers.lock_recover();
            if let Some(Err(why)) = answers.iter().find(|answer| answer.is_err()) {
                return Installed::Refused(why.clone());
            }
            if answers.len() < asked.count {
                return Installed::Waits("the workspace installs the apps the session runs");
            }
        }
        let Some(policy) = self
            .view
            .as_ref()
            .and_then(|view| view.policy(workspace).ok())
        else {
            return Installed::Waits("the workspace's policy has not reached this device yet");
        };
        let releases: Vec<_> = self
            .services
            .borrow()
            .apps()
            .iter()
            .filter_map(|app| tilo_app_host::release_to_install(&policy, app))
            .collect();
        if releases.is_empty() {
            return Installed::All;
        }
        // Installed, and the workspace's policy is yet to say so here: its grants arrive with
        // the next standing of the workspace.
        if matches!(&*self.app_stores.borrow(), AppStores::Installing(asked) if asked.standing == standing)
        {
            return Installed::Waits("the workspace's policy has not shown the apps installed yet");
        }
        let Some(dispatch) = dispatch else {
            return Installed::Waits("the session has no dispatch to install the apps with");
        };
        let asked = InstallsAsked {
            standing,
            count: releases.len(),
            answers: std::sync::Arc::default(),
        };
        for release in &releases {
            let answers = std::sync::Arc::clone(&asked.answers);
            let app = release.app.clone();
            dispatch
                .follow(
                    workspace.to_owned(),
                    None,
                    tilo_app_host::install_request(workspace, release),
                )
                .then(move |answer| {
                    let answer = answer
                        .map_or_else(
                            || Err("the device's dispatch never answered".to_owned()),
                            |answer| answer.map_err(|failure| failure.message),
                        )
                        .map(drop)
                        .map_err(|why| format!("{app} was not installed: {why}"));
                    answers.lock_recover().push(answer);
                });
        }
        *self.app_stores.borrow_mut() = AppStores::Installing(asked);
        Installed::Waits("the workspace installs the apps the session runs")
    }
}

/// Whether the apps the session runs run in the workspace it moves their records to.
enum Installed {
    /// Every one of them runs there.
    All,
    /// The move waits on this.
    Waits(&'static str),
    /// The workspace refused to install one, saying why.
    Refused(String),
}

/// The installs a session asked of a workspace before moving its apps' records there, and their
/// answers as they come.
#[derive(Clone, Debug)]
pub(crate) struct InstallsAsked {
    /// How the workspace stood on the device's daemon when they were asked.
    standing: u64,
    /// How many were asked.
    count: usize,
    /// Each one's answer, as it ended.
    answers: std::sync::Arc<std::sync::Mutex<Vec<Result<(), String>>>>,
}

impl PartialEq for InstallsAsked {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.answers, &other.answers)
    }
}

impl Eq for InstallsAsked {}

/// Where moving the apps' resources into the workspace the person is in stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppStores {
    /// Not moved yet, and what the move waits on.
    Waiting(&'static str),
    /// Waiting for the workspace to install the apps the session runs, as asked.
    Installing(InstallsAsked),
    /// The workspace refused them, saying why, while it stood here on the device's daemon.
    Refused(u64, String),
    /// Every app's resources are kept there.
    Kept,
}

impl Default for AppStores {
    fn default() -> Self {
        Self::Waiting("the session has not yet offered them")
    }
}

impl std::fmt::Display for AppStores {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Waiting(on) => write!(f, "waiting: {on}"),
            Self::Installing(_) => {
                f.write_str("waiting: the workspace installs the apps the session runs")
            }
            Self::Refused(_, why) => write!(f, "refused: {why}"),
            Self::Kept => f.write_str("kept"),
        }
    }
}

/// The store of a workspace the device's daemon keeps, none while the session reaches no daemon.
pub(crate) type HeldStores = std::rc::Rc<
    dyn Fn(
        String,
        &tokio::runtime::Handle,
    ) -> Option<std::rc::Rc<dyn tilo_service::WorkspaceStore>>,
>;

/// The stores of the workspaces the daemon `daemon` keeps, asked on the session's link to it,
/// each deciding what runs into it by the person's access as `view` reads the workspace's policy.
/// None without a view: a session that reads no workspace's policy runs nothing into one. `wake`
/// wakes the session's loop, and the apps whose store answered a pass that went on are told on
/// `answers`, so the views that waited for an answer run again.
pub(crate) fn held_stores(
    daemon: tilo_session_client::daemon_documents::DaemonShell,
    view: Option<std::sync::Arc<tilo_session_client::workspace_view::WorkspaceView>>,
    wake: tilo_service::Wake,
    answers: StoreAnswers,
) -> HeldStores {
    // One store for each workspace, for as long as the session runs: the answer to a command a
    // pass went on without is kept there, and the pass that wakes for it reads it. A store made
    // on every ask would drop the answer with the pass that gave up on it, and the command asked
    // again forever.
    type Stores =
        std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, std::rc::Rc<HeldStore>>>>;
    let held: Stores = std::rc::Rc::default();
    std::rc::Rc::new(move |workspace, _runtime| {
        daemon.link().ok()?;
        let held_view = std::sync::Arc::clone(view.as_ref()?);
        if let Some(store) = held.borrow().get(&workspace).cloned() {
            return Some(store as std::rc::Rc<dyn tilo_service::WorkspaceStore>);
        }
        let told = std::sync::Arc::new(Told {
            held: std::sync::Mutex::default(),
            answers: answers.clone(),
            wake: std::sync::Arc::clone(&wake),
        });
        let store = std::rc::Rc::new(HeldStore {
            daemon: daemon.clone(),
            view: held_view,
            workspace: workspace.clone(),
            asked: std::sync::Mutex::new(Asked {
                pending: std::collections::HashMap::new(),
                telling: Some(std::sync::Arc::clone(&told)),
            }),
            told,
            landing: Landing::default(),
        });
        held.borrow_mut()
            .insert(workspace, std::rc::Rc::clone(&store));
        Some(store as std::rc::Rc<dyn tilo_service::WorkspaceStore>)
    })
}

/// The apps whose store answered a command a pass had given up waiting for, since the session
/// last took them: what the views that waited for it run again on.
#[derive(Clone, Default)]
pub(crate) struct StoreAnswers(std::sync::Arc<std::sync::Mutex<Answered>>);

/// The apps whose store answered, for each that reads them: the shell's views, and the session's
/// own services, which publish what they read of the same store.
#[derive(Default)]
struct Answered {
    shell: std::collections::BTreeSet<String>,
    services: std::collections::BTreeSet<String>,
}

impl StoreAnswers {
    /// Say `app`'s store answered a command a pass waited on: its views run again.
    fn answered(&self, app: &str) {
        let mut answered = self.lock();
        answered.shell.insert(app.to_owned());
        answered.services.insert(app.to_owned());
    }

    /// The apps whose store answered since the shell last asked.
    pub(crate) fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().shell).into_iter().collect()
    }

    /// The apps whose store answered since the session's services were last told.
    pub(crate) fn take_for_services(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().services)
            .into_iter()
            .collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Answered> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The store of one workspace the device's daemon keeps, as the apps the session runs itself
/// write and read their resources in it: each command runs at the daemon, as the device's person.
struct HeldStore {
    daemon: tilo_session_client::daemon_documents::DaemonShell,
    /// The workspaces as this device holds them: the workspace's policy, which decides every
    /// action the session's apps run into it.
    view: std::sync::Arc<tilo_session_client::workspace_view::WorkspaceView>,
    workspace: String,
    /// The commands the daemon is answering now, by app and command: each is asked for on a
    /// thread of its own, and the service that asked reads the answer when it asks again, so the
    /// session's loop never waits on its device.
    asked: std::sync::Mutex<Asked>,
    /// What a pass that gave up on an answer is told when it comes ([`Told`]).
    told: std::sync::Arc<Told>,
    /// The last write asked of the daemon, closed once it is answered ([`Landing`]).
    landing: Landing,
}

/// The writes a store asks of the daemon, in the order they were asked. Each command is asked on
/// a task of its own, and the daemon answers its calls side by side: a write a pass went on
/// without could otherwise land after the change that writes into what it made, which the
/// workspace refuses. So a write is asked only once every write asked before it is answered.
/// Reads never wait for one: what a write on its way made is read from what was sent, and a read
/// held behind every write a retried step makes would keep that step waiting for good.
#[derive(Default)]
struct Landing(std::sync::Mutex<Option<tokio::sync::watch::Receiver<()>>>);

/// A write being asked: closed when dropped, which lets the commands asked after it go.
type Landed = tokio::sync::watch::Sender<()>;

impl Landing {
    /// Ask a command (a write when `writes`): for a write, the writes before it to wait for and
    /// what to drop once it is answered; a read waits for none.
    fn after(&self, writes: bool) -> (Option<tokio::sync::watch::Receiver<()>>, Option<Landed>) {
        if !writes {
            return (None, None);
        }
        let (landed, landing) = tokio::sync::watch::channel(());
        let before = self.0.lock_recover().replace(landing);
        (before, Some(landed))
    }

    /// Wait for the writes `before` names to be answered.
    async fn landed(before: Option<tokio::sync::watch::Receiver<()>>) {
        if let Some(mut before) = before {
            // Nothing is ever sent: the wait ends when the write's sender is dropped.
            while before.changed().await.is_ok() {}
        }
    }
}

/// How long a command waits for the daemon before the loop goes on without it: a device that
/// answers at once answers within this, and one that does not costs the pass no more.
const COMMAND_WAIT: std::time::Duration = std::time::Duration::from_millis(10);

std::thread_local! {
    /// How many steps on this thread wait for the device's answers rather than a pass's
    /// patience: the apps' records moving into the workspace, and the shell opening the record it
    /// draws, each add one while they run.
    static WAITS_FOR_ANSWERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The pass of a [`Replayed`] step running on this thread, while one runs.
    static REPLAYING: std::cell::RefCell<Option<ReplayPass>> = const { std::cell::RefCell::new(None) };
}

/// A step the session asks again from its start on every pass until it is whole: the move of the
/// apps' resources into the workspace. A pass that meets a command the device has not answered
/// ends there; the next asks the same commands, and reads what the device answered them, so each
/// pass is the one before it and one command more. What it reads must not move under it: a read
/// it asked before its own write answers the same on every pass, as it did the first time, and the
/// writes it makes are the same writes. Its answers are kept for it alone, by where they stand in
/// the pass, and let go when it ends: whole, or dropped unfinished (the workspace it moved into is
/// no longer the person's, or the session ends).
pub(crate) struct Replayed {
    /// Tells this step's answers from another's.
    id: u64,
    /// The stores its passes asked, which keep its answers until it ends.
    stores: std::cell::RefCell<Vec<std::sync::Arc<Told>>>,
}

/// One pass of a [`Replayed`] step, as the commands it asks are kept.
struct ReplayPass {
    id: u64,
    /// How many commands the pass asked: where the next stands in it.
    asked: usize,
    /// A command of it met an answer still on its way: what it asks after is not asked.
    ended: bool,
    stores: Vec<std::sync::Arc<Told>>,
}

/// Where a command stands in the pass of a [`Replayed`] step running on this thread.
enum InPass {
    /// No step is replayed: the command is asked as any.
    Not,
    /// The pass ended on an answer still on its way: nothing after it is asked.
    Ended,
    /// The step's pass `id`, the command at `at` in it.
    At { id: u64, at: usize },
}

impl Replayed {
    pub(crate) fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            stores: std::cell::RefCell::default(),
        }
    }

    /// Run a pass of the step on this thread until the value it answers is dropped: its commands
    /// wait for the device as a step that must not go on without its answers does
    /// ([`waits_for_answers`]), and are kept for it until the step is dropped.
    pub(crate) fn pass(&self) -> impl Drop + '_ {
        REPLAYING.with_borrow_mut(|pass| {
            *pass = Some(ReplayPass {
                id: self.id,
                asked: 0,
                ended: false,
                stores: Vec::new(),
            });
        });
        PassOf {
            step: self,
            _waits: WaitsForAnswers::now(),
        }
    }

    /// Let go of every answer the step's passes were given.
    fn let_go(&self) {
        for told in self.stores.borrow_mut().drain(..) {
            told.let_go(self.id);
        }
    }
}

impl Drop for Replayed {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// A pass of a [`Replayed`] step running.
struct PassOf<'a> {
    step: &'a Replayed,
    _waits: WaitsForAnswers,
}

impl Drop for PassOf<'_> {
    fn drop(&mut self) {
        let Some(pass) = REPLAYING.with_borrow_mut(Option::take) else {
            return;
        };
        let mut stores = self.step.stores.borrow_mut();
        for told in pass.stores {
            if !stores
                .iter()
                .any(|held| std::sync::Arc::ptr_eq(held, &told))
            {
                stores.push(told);
            }
        }
    }
}

/// Where the next command `told` keeps stands in the pass replayed on this thread.
fn in_pass(told: &std::sync::Arc<Told>) -> InPass {
    REPLAYING.with_borrow_mut(|pass| match pass {
        None => InPass::Not,
        Some(pass) if pass.ended => InPass::Ended,
        Some(pass) => {
            pass.asked = pass.asked.saturating_add(1);
            if !pass
                .stores
                .iter()
                .any(|held| std::sync::Arc::ptr_eq(held, told))
            {
                pass.stores.push(std::sync::Arc::clone(told));
            }
            InPass::At {
                id: pass.id,
                at: pass.asked,
            }
        }
    })
}

/// The pass replayed on this thread met an answer still on its way: it asks nothing after it.
fn pass_ends() {
    REPLAYING.with_borrow_mut(|pass| {
        if let Some(pass) = pass {
            pass.ended = true;
        }
    });
}

/// Commands on this thread wait for the device's answers until this is dropped.
struct WaitsForAnswers;

impl WaitsForAnswers {
    fn now() -> Self {
        WAITS_FOR_ANSWERS.set(WAITS_FOR_ANSWERS.get().saturating_add(1));
        Self
    }
}

impl Drop for WaitsForAnswers {
    fn drop(&mut self) {
        WAITS_FOR_ANSWERS.set(WAITS_FOR_ANSWERS.get().saturating_sub(1));
    }
}

/// Commands this thread makes until the given value is dropped wait for the device's answers,
/// however slow it is: what a step says that must not go on without one — a root left unmade, or
/// a record refused on an answer still on its way, is one the session never makes again. The
/// session's loop is no such thread: a pass asks, goes on, and finishes on the pass the store
/// wakes it for ([`patience`]), so the control socket and the frame answer however slow the
/// device is.
pub(crate) fn waits_for_answers() -> impl Drop {
    WaitsForAnswers::now()
}

/// How long a command on this thread waits for the device now.
///
/// A pass waits a command's patience and no longer, however much the step that asks says it must:
/// a device slow to answer — a busy disk, a daemon still holding another write — costs the pass
/// that patience per command, never the desktop, and the step that must not go on without the
/// answer finishes on the pass the store wakes it for ([`Told`], which keeps the answer, and the
/// store, for the session). A thread off the loop waits for the answers its step needs.
fn patience() -> std::time::Duration {
    if WAITS_FOR_ANSWERS.get() > 0 && !tilo_session_client::daemon_documents::on_the_loop() {
        std::time::Duration::MAX
    } else {
        COMMAND_WAIT
    }
}

/// Why a command's answer is not here: it is on its way, and the read that asked it waits for
/// the pass that reads it. A device that answers at once answers within a pass's patience.
const ON_ITS_WAY: &str = "the device's answer is on its way";
/// Why a command's answer is not here and never will be: the thread that asked it was dropped
/// before it answered.
const DROPPED: &str = "the device's answer was dropped";

/// The answers the daemon is giving, by app and command: each asked once, read by the pass that
/// asks again.
#[derive(Default)]
struct Asked {
    pending: std::collections::HashMap<String, std::sync::mpsc::Receiver<Result<Vec<u8>, String>>>,
    /// What an answer a pass gave up on tells ([`Told`]): set by the store, and none for a
    /// command asked with nothing to wake.
    telling: Option<std::sync::Arc<Told>>,
}

/// The answers the daemon gave a pass that had gone on without them, and the apps that pass read
/// again: one place, so a pass that gives up on an answer and the thread that answers it decide
/// between them, under one lock, whether the pass is to be woken or the answer kept.
struct Told {
    held: std::sync::Mutex<GaveUp>,
    /// The apps whose store answered, taken by the session's pass.
    answers: StoreAnswers,
    /// What wakes the session's loop for them.
    wake: tilo_service::Wake,
}

#[derive(Default)]
struct GaveUp {
    /// The commands a pass gave up waiting for: their answer, when it comes, is kept for the
    /// read that asks again, and the views that waited are woken for it.
    waited: std::collections::BTreeSet<String>,
    /// What the daemon answered a command a pass gave up waiting for, until the workspace
    /// moves on.
    answers: std::collections::HashMap<String, Result<Vec<u8>, String>>,
    /// The reads on their way when this device wrote what they read: each answer wakes the pass
    /// that waits for it, and is not kept, so that pass asks again and reads what the write left.
    outdated: std::collections::BTreeSet<String>,
    /// What the daemon answered the commands of a step asked again pass after pass
    /// ([`Replayed`]), by where they stand in its pass: kept, whatever this device writes or the
    /// workspace does, until the step lets them go.
    replayed: std::collections::HashMap<String, Result<Vec<u8>, String>>,
    /// The [`Replayed`] steps still asking: an answer that comes for one that ended is not kept.
    replaying: std::collections::BTreeSet<u64>,
}

impl Told {
    /// How many answers a store keeps for passes that went on: what a session's views wait on at
    /// once, with room; past it the oldest are let go, and the read that wanted one asks again.
    const KEPT: usize = 256;

    /// The daemon answered `key`: keep it for the passes that ask again, until the workspace
    /// moves, and wake the pass that had given up on it.
    fn answered(&self, key: &str, answer: &Result<Vec<u8>, String>) {
        let waited = {
            let mut held = self.lock();
            if let Some(id) = replay_of(key) {
                if held.replaying.contains(&id) {
                    held.replayed.insert(key.to_owned(), answer.clone());
                }
            } else {
                // Past the bound reads go first: a write's answer is what keeps it from being
                // sent again.
                if held.answers.len() >= Self::KEPT {
                    held.answers.retain(|key, _| writes(key));
                    if held.answers.len() >= Self::KEPT {
                        held.answers.clear();
                    }
                }
                if !held.outdated.remove(key) {
                    held.answers.insert(key.to_owned(), answer.clone());
                }
            }
            held.waited.remove(key)
        };
        if waited {
            self.answers.answered(app_of(key));
            (self.wake)();
        }
    }

    /// A pass gave up waiting for `key`: the answer that came as it did, which the pass reads now,
    /// or none, kept for the pass that asks again.
    fn gave_up(&self, key: &str) -> Option<Result<Vec<u8>, String>> {
        let mut held = self.lock();
        if let Some(answer) = held.answers.get(key).or_else(|| held.replayed.get(key)) {
            return Some(answer.clone());
        }
        held.waited.insert(key.to_owned());
        None
    }

    /// Where `key` stands: the answer the daemon gave, still kept for the step that asks again — a
    /// move of the apps' records is asked again from its start on every pass, and reads what it
    /// read already — a pass waiting for it, or neither: the command is asked now.
    fn kept(&self, key: &str) -> Kept {
        let held = self.lock();
        if let Some(answer) = held.answers.get(key).or_else(|| held.replayed.get(key)) {
            return Kept::Answer(answer.clone());
        }
        if held.waited.contains(key) {
            Kept::Coming
        } else {
            Kept::Ask
        }
    }

    /// This device writes `app`'s resources: what the daemon answered that app's reads before
    /// the write is not what it holds after it. Those answers are let go, so the read that asks
    /// again asks the daemon, and a read still on its way wakes the pass waiting for it without
    /// being kept. What a write answered stays: a write asked again unchanged is answered once.
    fn wrote(&self, app: &str) {
        let mut held = self.lock();
        let read_of_app =
            |key: &str| app_of(key) == app && replay_of(key).is_none() && !writes(key);
        held.answers.retain(|key, _| !read_of_app(key));
        let coming: Vec<String> = held
            .waited
            .iter()
            .filter(|key| read_of_app(key))
            .cloned()
            .collect();
        held.outdated.extend(coming);
    }

    /// The workspace's resources moved on: what the store kept of its reads is read again. A read
    /// still on its way answers what stood before the move: its answer wakes the pass waiting for
    /// it, which asks again, and is not kept. Forgotten with the rest, that answer would wake
    /// nothing, and a view that drew its waiting state for it (the shell's layout right after
    /// its own write moved the record) would wait for good. A write is not let go: one on its way
    /// is never asked again, and what one answered answers the same write asked again. A step
    /// asked again pass after pass keeps what it was answered, and what it waits for, until it
    /// ends.
    fn forget(&self) {
        let mut held = self.lock();
        held.answers.retain(|key, _| writes(key));
        let coming: Vec<String> = held
            .waited
            .iter()
            .filter(|key| replay_of(key).is_none() && !writes(key))
            .cloned()
            .collect();
        held.outdated.extend(coming);
    }

    /// The step replayed as `id` ended: what its passes were answered goes.
    fn let_go(&self, id: u64) {
        let mut held = self.lock();
        held.replaying.remove(&id);
        held.replayed.retain(|key, _| replay_of(key) != Some(id));
        held.waited.retain(|key| replay_of(key) != Some(id));
    }

    /// The step replayed as `id` asks of this store: what it is answered is kept for it.
    fn replays(&self, id: u64) {
        self.lock().replaying.insert(id);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, GaveUp> {
        self.held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Where a command stands in the store ([`Told::kept`]).
enum Kept {
    /// The daemon answered it: what it said.
    Answer(Result<Vec<u8>, String>),
    /// A pass is waiting for its answer: the read waits, and that pass is woken when it comes.
    Coming,
    /// Nothing is waiting for it: it is asked now.
    Ask,
}

/// The app a command's key names ([`HeldStore::command`]): the part before the first separator.
fn app_of(key: &str) -> &str {
    key.split('\u{0}').next().unwrap_or(key)
}

/// Whether the command a key names ([`HeldStore::command`]) writes.
fn writes(key: &str) -> bool {
    command_writes(key.split_once('\u{0}').map_or(key, |(_, command)| command))
}

/// Whether `command` writes. One that does not parse is taken as a write, whose answer is kept.
fn command_writes(command: &str) -> bool {
    serde_json::from_str::<collab_types::store::wire::Command>(command)
        .map_or(true, |command| command.writes())
}

/// What marks the key of a command a [`Replayed`] step asked: no command's text starts with it.
const REPLAYED: char = '\u{1}';

/// The key of `command` of `app`, asked `at` in a pass of the step replayed as `id`. A pass asks
/// what the one before it asked, in the same order, so where a command stands names it; a read
/// is named by its text too. A write is not: what it carries of when and by which run it was
/// made is new on every pass, and what it writes follows from the reads before it.
fn replay_key(id: u64, at: usize, app: &str, command: &str) -> String {
    let shape = if command_writes(command) { "" } else { command };
    format!("{app}\u{0}{REPLAYED}{id}{REPLAYED}{at}{REPLAYED}{shape}")
}

/// The [`Replayed`] step whose command `key` names, if a step's.
fn replay_of(key: &str) -> Option<u64> {
    let (_, command) = key.split_once('\u{0}')?;
    let id = command.strip_prefix(REPLAYED)?.split(REPLAYED).next()?;
    tilo_failure::ignored!(
        "only replay_key starts a command with REPLAYED, so a step that is no number is no step's",
        id.parse::<u64>()
    )
    .ok()
}

/// What the store answers a read whose answer is on its way: the read waits for it, and the view
/// that read draws its waiting state, never a failure.
fn pending() -> Result<Vec<u8>, String> {
    serde_json::to_vec(&collab_types::store::wire::Reply::Pending)
        .map_err(|error| format!("an answer on its way does not encode: {error}"))
}

/// The answer `ask` brings, if it comes within a pass's patience; else the ask is left running as
/// a task on `runtime`, and the pass that asks for the same `key` again reads it there. The
/// session's loop never waits on its device: a daemon slow to answer costs a pass, never the
/// desktop.
fn answered_within(
    runtime: &tokio::runtime::Handle,
    asked: &std::sync::Mutex<Asked>,
    key: String,
    ask: impl std::future::Future<Output = Result<Vec<u8>, String>> + Send + 'static,
) -> Result<Vec<u8>, String> {
    let mut held = asked
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(pending) = held.pending.remove(&key) {
        match pending.recv_timeout(patience()) {
            Ok(answer) => return answer,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // The pass goes on: the answer is kept for the pass that asks again, and that
                // pass is woken for it unless it came as this one gave up. A store that keeps it
                // keeps the ask too, so the ask that brought it is not kept here as well.
                if let Some(telling) = &held.telling {
                    if let Some(answer) = telling.gave_up(&key) {
                        return answer;
                    }
                    return Err(ON_ITS_WAY.to_owned());
                }
                held.pending.insert(key, pending);
                return Err(ON_ITS_WAY.to_owned());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                held.pending.remove(&key);
                return Err(DROPPED.to_owned());
            }
        }
    }
    let telling = held.telling.clone();
    drop(held);
    let waking = telling.clone();
    let (done, answer) = std::sync::mpsc::channel();
    let asked_key = key.clone();
    runtime.spawn(async move {
        // A caller that went on without it finds the answer kept for it, and the session woken:
        // the read that waited runs again and reads what the device answered.
        let answered = ask.await;
        if let Some(telling) = waking {
            telling.answered(&asked_key, &answered);
        }
        let _ = done.send(answered);
    });
    if let Ok(answer) = answer.recv_timeout(patience()) {
        return answer;
    }
    // The pass goes on: the answer is kept for the pass that asks again, and that pass is woken
    // for it unless it came as this one gave up. A store that keeps it keeps the ask too, so the
    // ask that brought it is not kept here as well.
    if let Some(telling) = &telling {
        if let Some(answer) = telling.gave_up(&key) {
            return answer;
        }
        return Err(ON_ITS_WAY.to_owned());
    }
    asked
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .pending
        .insert(key, answer);
    Err(ON_ITS_WAY.to_owned())
}

/// `command` of `app`, as a store that keeps the daemon's answers in `told` answers it: from what
/// the daemon answered already, as on its way while a pass waits for it, or asked of the daemon
/// through `ask` on `runtime`.
fn asked_of(
    told: &std::sync::Arc<Told>,
    asked: &std::sync::Mutex<Asked>,
    landing: &Landing,
    runtime: &tokio::runtime::Handle,
    app: &str,
    command: &str,
    ask: impl std::future::Future<Output = Result<Vec<u8>, String>> + Send + 'static,
) -> Result<Vec<u8>, String> {
    let writes = command_writes(command);
    let key = match in_pass(told) {
        InPass::Not => format!("{app}\u{0}{command}"),
        // A replayed step's pass that met an answer on its way asks nothing after it: the pass
        // that reads that answer asks what follows, from what it read. So each pass is the one
        // before it and more, never another.
        InPass::Ended => return pending(),
        InPass::At { id, at } => {
            told.replays(id);
            replay_key(id, at, app, command)
        }
    };
    // What the daemon answered a pass that gave up on it is read here, without asking again;
    // one a pass still waits for is asked nowhere else, so the read waits for that answer. A
    // write asked again unchanged, as a step asked again from its start asks it, is answered
    // here too, and moves nothing its first asking did not.
    match told.kept(&key) {
        Kept::Answer(answer) => return answer,
        Kept::Coming => {
            pass_ends();
            return pending();
        }
        Kept::Ask => {}
    }
    // A write asked now moves what the app's reads read: none of their answers is read again
    // after it.
    if writes {
        told.wrote(app);
    }
    // A write is asked once every write asked before it is answered, so the daemon takes the
    // writes in the order they were asked.
    let (before, landed) = landing.after(writes);
    let ask = async move {
        Landing::landed(before).await;
        let _landed = landed;
        ask.await
    };
    match answered_within(runtime, asked, key, ask) {
        // The answer that came within the pass is read here, and kept with the rest: a step
        // asked again from its start reads what it read already.
        Ok(answer) => Ok(answer),
        // The answer is on its way: the read waits, and the views that waited run again when
        // the store answered, woken there.
        Err(why) if why == ON_ITS_WAY => {
            pass_ends();
            pending()
        }
        Err(why) => Err(why),
    }
}

impl tilo_service::WorkspaceStore for HeldStore {
    fn command(&self, app: &str, command: &[u8]) -> Result<Vec<u8>, String> {
        use runtime_collab::wire::shell::{ShellCall, ShellReply};
        let command = std::str::from_utf8(command)
            .map_err(|_| "a resource command is not text".to_owned())?
            .to_owned();
        let daemon = self.daemon.clone();
        let runtime = daemon.runtime().clone();
        let deadline = daemon.deadline();
        let call = ShellCall::Resources {
            workspace: self.workspace.clone(),
            app: app.to_owned(),
            command: command.clone(),
        };
        asked_of(
            &self.told,
            &self.asked,
            &self.landing,
            &runtime,
            app,
            &command,
            async move {
                match tokio::time::timeout(deadline, daemon.ask(call)).await {
                    Ok(Ok(ShellReply::Resources(reply))) => reply.map(String::into_bytes),
                    Ok(Ok(other)) => Err(format!(
                        "the daemon answered a resource command with {other:?}"
                    )),
                    Ok(Err(error)) => Err(error),
                    // A daemon that never answers fails the command as it did when the wait was a
                    // thread's: the view that read it says so and reads again.
                    Err(_) => Err(format!(
                        "{}: {DID_NOT_ANSWER} it in {} s",
                        tilolang_tilo::runtime::store::UNANSWERED,
                        deadline.as_secs()
                    )),
                }
            },
        )
    }

    fn access(&self) -> Option<tilo_actions::policy::MemberAccess> {
        let policy = self.view.policy(&self.workspace).ok()?;
        Some(tilo_actions::policy::MemberAccess::person(
            policy,
            hex::encode(self.view.person()),
        ))
    }

    fn moved(&self) {
        self.told.forget();
    }
}

/// One app's connection to its workspace, which the device's daemon vouches for as that app: its
/// calls are sent and followed on `runtime`, off the session's loop.
struct AppConnection {
    /// The app's record its calls are decided on, on the connection.
    record: runtime_collab::RecordHandle,
    runtime: tokio::runtime::Handle,
    /// Set once the connection ended: a call is then sent over a new one.
    ended: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// An app's calls while the device's daemon decides the connection they go over
/// ([`crate::apps::Apps::connection_as`]): each waits for it, and goes over it once it is made,
/// or ends refused with why it was not.
#[derive(Default)]
struct DecidedCalls(std::cell::RefCell<Decided>);

/// Where [`DecidedCalls`] stand.
enum Decided {
    /// The daemon decides: the calls sent meanwhile, each with what is told how it ended.
    Deciding(Vec<(tilo_actions::remote::InvokeRequest, Ended)>),
    Open(AppConnection),
    /// No connection was made, for this reason: a later call goes over a new one.
    Refused(String),
}

impl Default for Decided {
    fn default() -> Self {
        Self::Deciding(Vec::new())
    }
}

/// What is told how a call ended.
type Ended = Box<dyn FnOnce(tilo_actions::remote::ReceiptStatus) + Send>;

/// A call that was never sent, for `reason`.
fn unsent(ended: Ended, reason: String) {
    ended(tilo_actions::remote::ReceiptStatus::Rejected {
        error: tilo_actions::remote::ActionCallError::Unavailable { reason },
    });
}

impl DecidedCalls {
    /// The connection the daemon decided, or why there is none: the calls that waited go over
    /// it, or end refused.
    fn settle(&self, connection: Result<AppConnection, String>) {
        let settled = match &connection {
            Ok(_) => Decided::Deciding(Vec::new()),
            Err(why) => Decided::Refused(why.clone()),
        };
        // The daemon decides a connection once: only calls that waited for it are left.
        let waited = match std::mem::replace(&mut *self.0.borrow_mut(), settled) {
            Decided::Deciding(waited) => waited,
            Decided::Open(_) | Decided::Refused(_) => Vec::new(),
        };
        match connection {
            Ok(open) => {
                for (request, ended) in waited {
                    open.send_or_tell(request, ended);
                }
                *self.0.borrow_mut() = Decided::Open(open);
            }
            Err(why) => {
                tracing::warn!(%why, "an app's calls reach no workspace");
                for (_, ended) in waited {
                    unsent(ended, why.clone());
                }
            }
        }
    }
}

impl tilo_service::AppCalls for DecidedCalls {
    fn send(
        &self,
        request: tilo_actions::remote::InvokeRequest,
        ended: Ended,
    ) -> Result<(), String> {
        match &mut *self.0.borrow_mut() {
            Decided::Deciding(waiting) => {
                waiting.push((request, ended));
                Ok(())
            }
            Decided::Open(open) => open.send(request, ended),
            Decided::Refused(why) => Err(why.clone()),
        }
    }
}

/// How long one follow of a call waits for it to move before it is asked again.
const FOLLOW_MS: u32 = 60_000;

impl AppConnection {
    fn over(
        connection: std::os::fd::OwnedFd,
        from: &tilo_service::CallsFrom,
        runtime: &tokio::runtime::Handle,
    ) -> Result<Self, String> {
        let _entered = runtime.enter();
        let (client, end) = runtime_collab::CollabClient::from_connected_fd(connection)
            .map_err(|error| format!("the app's connection to its workspace: {error}"))?;
        let ended = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let marks = std::sync::Arc::clone(&ended);
        runtime.spawn(async move {
            end.await;
            marks.store(true, std::sync::atomic::Ordering::Release);
        });
        Ok(Self {
            record: client.record(&from.record, &from.kind),
            runtime: runtime.clone(),
            ended,
        })
    }
}

impl AppConnection {
    /// Send `request`, a call that waited for this connection: where the connection is already
    /// gone, `ended` is told so.
    fn send_or_tell(&self, request: tilo_actions::remote::InvokeRequest, ended: Ended) {
        if self.ended.load(std::sync::atomic::Ordering::Acquire) {
            return unsent(
                ended,
                "the app's connection to its workspace ended".to_owned(),
            );
        }
        let record = self.record.clone();
        self.runtime.spawn(async move {
            ended(followed(&record, request).await);
        });
    }
}

impl tilo_service::AppCalls for AppConnection {
    fn send(
        &self,
        request: tilo_actions::remote::InvokeRequest,
        ended: Box<dyn FnOnce(tilo_actions::remote::ReceiptStatus) + Send>,
    ) -> Result<(), String> {
        if self.ended.load(std::sync::atomic::Ordering::Acquire) {
            return Err("the app's connection to its workspace ended".to_owned());
        }
        self.send_or_tell(request, ended);
        Ok(())
    }
}

/// How the call `request` ended, sent on the app's `record` and followed while it runs or waits for the
/// person's answer.
async fn followed(
    record: &runtime_collab::RecordHandle,
    request: tilo_actions::remote::InvokeRequest,
) -> tilo_actions::remote::ReceiptStatus {
    use tilo_actions::InvocationUpdate;
    use tilo_actions::remote::{
        ActionCallError, ReceiptStatus, RemoteActionFrame, RemoteActionMessage, UpdateMark,
    };
    let unavailable = |reason: String| ReceiptStatus::Rejected {
        error: ActionCallError::Unavailable { reason },
    };
    let invocation = request.invocation;
    let ask = |message: RemoteActionMessage| async move {
        let frame = RemoteActionFrame::new(message)
            .encode()
            .map_err(|error| error.to_string())?;
        let answer = record
            .remote_action(&frame)
            .await
            .map_err(|error| error.to_string())?;
        RemoteActionFrame::decode(&answer)
            .map(|frame| frame.message)
            .map_err(|error| error.to_string())
    };
    let mut update = match ask(RemoteActionMessage::Invoke(request)).await {
        Ok(RemoteActionMessage::Receipt(receipt)) => match receipt.status {
            ReceiptStatus::Accepted => InvocationUpdate::Accepted { invocation },
            status => return status,
        },
        Ok(other) => return unavailable(format!("the workspace answered a call with {other:?}")),
        Err(error) => return unavailable(error),
    };
    loop {
        match update {
            InvocationUpdate::Succeeded { output, .. } => {
                return ReceiptStatus::Completed { output };
            }
            InvocationUpdate::Failed { error, .. } => return ReceiptStatus::Failed { error },
            InvocationUpdate::Cancelled { message, .. } => {
                return ReceiptStatus::Cancelled { message };
            }
            InvocationUpdate::Accepted { .. }
            | InvocationUpdate::Progress { .. }
            | InvocationUpdate::Item { .. } => {}
        }
        let observe = RemoteActionMessage::Observe {
            correlation: 0,
            invocation,
            wait_ms: Some(FOLLOW_MS),
            seen: Some(UpdateMark::of(&update)),
        };
        update = match ask(observe).await {
            Ok(RemoteActionMessage::Update {
                state: Some(state), ..
            }) => state.update,
            Ok(RemoteActionMessage::Update { state: None, .. }) => {
                return unavailable("the workspace lost the call".to_owned());
            }
            Ok(other) => {
                return unavailable(format!("the workspace answered a follow with {other:?}"));
            }
            Err(error) => return unavailable(error),
        };
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "test fixtures: a failed step is the assertion"
    )]

    use super::{
        Asked, Landing, Replayed, StoreAnswers, Told, WaitsForAnswers, answered_within, asked_of,
    };
    use collab_types::store::wire::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A store keeping its daemon's answers, waking `woken` each time an answer a pass gave up
    /// on comes; and the daemon's record, a number each write moves on, which a read answers.
    fn kept_store(
        woken: std::sync::mpsc::Sender<()>,
    ) -> (Arc<Told>, std::sync::Mutex<Asked>, Arc<AtomicU64>) {
        let woken = std::sync::Mutex::new(woken);
        let told = Arc::new(Told {
            held: std::sync::Mutex::default(),
            answers: StoreAnswers::default(),
            wake: Arc::new(move || {
                let _ = woken.lock().unwrap().send(());
            }),
        });
        let asked = std::sync::Mutex::new(Asked {
            pending: std::collections::HashMap::new(),
            telling: Some(Arc::clone(&told)),
        });
        (told, asked, Arc::new(AtomicU64::new(0)))
    }

    /// What the daemon answers a command.
    type Daemon =
        std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<u8>, String>> + Send>>;

    /// What the daemon answers a read of its record: the number it holds.
    fn read_of(record: &Arc<AtomicU64>) -> Daemon {
        let record = Arc::clone(record);
        Box::pin(async move { Ok(record.load(Ordering::SeqCst).to_string().into_bytes()) })
    }

    /// What the daemon answers a write of its record: it moves the number on.
    fn write_of(record: &Arc<AtomicU64>) -> Daemon {
        let record = Arc::clone(record);
        Box::pin(async move {
            record.fetch_add(1, Ordering::SeqCst);
            Ok(b"taken".to_vec())
        })
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap()
    }

    fn commands() -> (String, String) {
        let read = Command::Get {
            kind: "tl.app.Layout".to_owned(),
            id: "root-layout".to_owned(),
        };
        (
            serde_json::to_string(&read).unwrap(),
            serde_json::to_string(&Command::Batch(Vec::new())).unwrap(),
        )
    }

    /// A read asked again after this device wrote what it reads is asked of the device: what it
    /// answered before the write is the record as it stood then. Read again from the store, a
    /// view would draw the record without its own write: the shell's windows gone from the screen
    /// while its layout holds them.
    #[test]
    fn a_read_after_this_devices_write_reads_what_the_write_left() {
        let runtime = runtime();
        let (woken, _wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let landing = Landing::default();
        let (read, write) = commands();
        let _waits = WaitsForAnswers::now();
        let ask = |command: &str, daemon: Daemon| {
            asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                command,
                daemon,
            )
        };
        assert_eq!(ask(&read, read_of(&record)).unwrap(), b"0");
        assert_eq!(ask(&write, write_of(&record)).unwrap(), b"taken");
        assert_eq!(
            ask(&read, read_of(&record)).unwrap(),
            b"1",
            "the read after the write reads what the write left"
        );
    }

    /// A step asked again from its start asks its writes again unchanged: those are answered from
    /// what the daemon said, and leave the step's reads standing. A step whose own retried writes
    /// let its reads go would ask them again on every pass and never finish: the apps' records
    /// would never move into the workspace.
    #[test]
    fn a_write_asked_again_unchanged_leaves_the_reads_after_it_standing() {
        let runtime = runtime();
        let (woken, _wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let landing = Landing::default();
        let (read, write) = commands();
        let _waits = WaitsForAnswers::now();
        let ask = |command: &str, daemon: Daemon| {
            asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                command,
                daemon,
            )
        };
        // The step: a read, its write, and the read after it.
        assert_eq!(ask(&read, read_of(&record)).unwrap(), b"0");
        assert_eq!(ask(&write, write_of(&record)).unwrap(), b"taken");
        assert_eq!(ask(&read, read_of(&record)).unwrap(), b"1");
        // Asked again from its start: the write is the one answered, and the read stands.
        let unasked = || -> Daemon { Box::pin(async { panic!("the daemon is not asked again") }) };
        assert_eq!(ask(&write, unasked()).unwrap(), b"taken");
        assert_eq!(
            ask(&read, unasked()).unwrap(),
            b"1",
            "the read after a write asked again is the one the daemon answered"
        );
        assert_eq!(record.load(Ordering::SeqCst), 1, "the write was taken once");
    }

    /// A read the pass gave up on, whose answer comes after this device wrote what it reads, wakes
    /// the pass and is asked again: the answer it brings is the record before the write.
    #[test]
    fn a_read_answered_after_this_devices_write_is_asked_again() {
        let runtime = runtime();
        let (woken, wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let landing = Landing::default();
        let (read, write) = commands();
        // The device answers the read only once the test lets it, as it stood before the write.
        let (answer, answering) = tokio::sync::oneshot::channel::<()>();
        let first = asked_of(
            &told,
            &asked,
            &landing,
            runtime.handle(),
            "app",
            &read,
            async move {
                let _ = answering.await;
                Ok(b"0".to_vec())
            },
        );
        assert!(
            first.is_ok_and(|reply| reply == super::pending().unwrap()),
            "the read is on its way"
        );
        let waits = WaitsForAnswers::now();
        let ask = |command: &str, daemon: Daemon| {
            asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                command,
                daemon,
            )
        };
        assert_eq!(ask(&write, write_of(&record)).unwrap(), b"taken");
        answer.send(()).unwrap();
        wakes.recv().unwrap();
        assert_eq!(
            ask(&read, read_of(&record)).unwrap(),
            b"1",
            "the woken pass reads what the write left"
        );
        drop(waits);
    }

    /// A write as a step makes it: what it carries of when and by which run it was made is new
    /// each time the step is asked, as a run's stamp is.
    fn stamped_write(run: u64) -> String {
        serde_json::to_string(&Command::Batch(vec![Command::Get {
            kind: "tl.app.Layout".to_owned(),
            id: format!("run-{run}"),
        }]))
        .unwrap()
    }

    /// A step asked again from its start reads what its first pass read, and its writes are made
    /// once, whatever happened to the store's other answers between its passes: this device wrote
    /// the app's records, the workspace moved on, and more reads were answered than the store
    /// keeps. Read again from the device, the step would read the record as its own write left
    /// it, take another way, and make writes of its own that no pass made before.
    #[test]
    fn a_replayed_step_reads_what_its_first_pass_read() {
        let runtime = runtime();
        let (woken, _wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let (read, _) = commands();
        let landing = Landing::default();
        let ask = |command: &str, daemon: Daemon| {
            asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                command,
                daemon,
            )
        };
        let step = Replayed::new();
        {
            let _pass = step.pass();
            assert_eq!(ask(&read, read_of(&record)).unwrap(), b"0");
            assert_eq!(ask(&stamped_write(1), write_of(&record)).unwrap(), b"taken");
            assert_eq!(ask(&read, read_of(&record)).unwrap(), b"1");
        }
        // Between the passes: a write of the app's records, the workspace moving on, and more
        // reads answered than the store keeps.
        assert_eq!(ask(&stamped_write(0), write_of(&record)).unwrap(), b"taken");
        told.forget();
        for other in 0..=Told::KEPT {
            let other = serde_json::to_string(&Command::Get {
                kind: "tl.app.Layout".to_owned(),
                id: format!("other-{other}"),
            })
            .unwrap();
            ask(&other, read_of(&record)).unwrap();
        }
        assert_eq!(record.load(Ordering::SeqCst), 2);
        let _pass = step.pass();
        assert_eq!(
            ask(&read, read_of(&record)).unwrap(),
            b"0",
            "the step reads what its first pass read"
        );
        assert_eq!(ask(&stamped_write(2), write_of(&record)).unwrap(), b"taken");
        assert_eq!(
            ask(&read, read_of(&record)).unwrap(),
            b"1",
            "the read after its write reads what that write left"
        );
        assert_eq!(
            record.load(Ordering::SeqCst),
            2,
            "the step's write was made once"
        );
    }

    /// A pass of a step asked again from its start asks nothing after an answer still on its way:
    /// what it would ask follows from that answer. The pass that reads it asks what follows, so
    /// each pass is the one before it and more. Asked on, the pass would write what no answer
    /// decided, and the next pass, reading the answer, would write something else.
    #[test]
    fn a_replayed_pass_asks_nothing_after_an_answer_on_its_way() {
        let runtime = runtime();
        let (woken, wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let (read, _) = commands();
        let landing = Landing::default();
        let ask = |command: &str, daemon: Daemon| {
            asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                command,
                daemon,
            )
        };
        let step = Replayed::new();
        // The device answers the first read only once the test lets it.
        let (answer, answering) = tokio::sync::oneshot::channel::<()>();
        {
            let _pass = step.pass();
            let _on_the_loop = tilo_session_client::daemon_documents::OnTheLoop::mark();
            let slow = Box::pin(async move {
                let _ = answering.await;
                Ok(b"0".to_vec())
            });
            assert_eq!(ask(&read, slow).unwrap(), super::pending().unwrap());
            assert_eq!(
                ask(&stamped_write(1), write_of(&record)).unwrap(),
                super::pending().unwrap(),
                "the write waits for the read before it"
            );
            assert_eq!(record.load(Ordering::SeqCst), 0, "nothing was written");
        }
        answer.send(()).unwrap();
        wakes.recv().unwrap();
        let _pass = step.pass();
        assert_eq!(ask(&read, read_of(&record)).unwrap(), b"0");
        assert_eq!(ask(&stamped_write(2), write_of(&record)).unwrap(), b"taken");
        assert_eq!(record.load(Ordering::SeqCst), 1, "the write was made once");
    }

    /// A refusal that comes after the loop moved on belongs to the original write, even
    /// when the next pass has to read through earlier answers to reach it.
    #[test]
    fn a_replayed_pass_delivers_a_late_refusal_once() {
        let runtime = runtime();
        let (woken, wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let (read, _) = commands();
        let landing = Landing::default();
        let ask = |command: &str, daemon: Daemon| {
            asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                command,
                daemon,
            )
        };
        let step = Replayed::new();
        {
            let _pass = step.pass();
            assert_eq!(ask(&read, read_of(&record)).unwrap(), b"0");
        }
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let _on_loop = tilo_session_client::daemon_documents::OnTheLoop::mark();
        let replay = |run, answer: Daemon| {
            let _pass = step.pass();
            assert_eq!(ask(&read, asked_again()).unwrap(), b"0");
            ask(&stamped_write(run), answer)
        };
        let refused = Box::pin(async move {
            held.await.unwrap();
            Err("workspace refused the write".to_owned())
        });
        assert_eq!(replay(1, refused).unwrap(), super::pending().unwrap());
        assert_eq!(replay(2, asked_again()).unwrap(), super::pending().unwrap());
        release.send(()).unwrap();
        wakes.recv().unwrap();
        assert_eq!(
            replay(3, asked_again()).unwrap_err(),
            "workspace refused the write"
        );
        drop(step);
        assert!(wakes.try_recv().is_err());
        assert_eq!(record.load(Ordering::SeqCst), 0);
    }

    /// A step that never finishes (the workspace it moved into is no longer the person's, the
    /// session ends) lets what it was answered go when it is dropped, and what comes for it after
    /// is not kept: nothing it asked outlives it.
    #[test]
    fn a_dropped_step_lets_its_answers_go() {
        let runtime = runtime();
        let (woken, _wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let (read, _) = commands();
        let landing = Landing::default();
        let ask = |command: &str, daemon: Daemon| {
            asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                command,
                daemon,
            )
        };
        let step = Replayed::new();
        let id = step.id;
        {
            let _pass = step.pass();
            assert_eq!(ask(&read, read_of(&record)).unwrap(), b"0");
            // The device never answers the write: the step waits for it until it is dropped.
            let _on_the_loop = tilo_session_client::daemon_documents::OnTheLoop::mark();
            let never = Box::pin(async {
                std::future::pending::<()>().await;
                Ok(b"taken".to_vec())
            });
            assert_eq!(
                ask(&stamped_write(1), never).unwrap(),
                super::pending().unwrap()
            );
        }
        // Asked again while its write is on its way, the step sends that write no second time,
        // though its stamp is new: it waits for the first.
        {
            let _pass = step.pass();
            assert_eq!(ask(&read, read_of(&record)).unwrap(), b"0");
            let again: Daemon =
                Box::pin(async { panic!("the write on its way is not sent again") });
            assert_eq!(
                ask(&stamped_write(2), again).unwrap(),
                super::pending().unwrap()
            );
        }
        let (kept, waited) = {
            let held = told.lock();
            (held.replayed.len(), held.waited.len())
        };
        assert_eq!(kept, 1, "the step keeps its answers");
        assert_eq!(waited, 1, "the step waits for its write");
        drop(step);
        // The write's answer comes after the step ended.
        told.answered(
            &super::replay_key(id, 2, "app", &stamped_write(1)),
            &Ok(b"taken".to_vec()),
        );
        let (kept, waited, replaying) = {
            let held = told.lock();
            (
                held.replayed.is_empty(),
                held.waited.is_empty(),
                held.replaying.is_empty(),
            )
        };
        assert!(kept, "the dropped step's answers went");
        assert!(waited, "nothing waits for the dropped step");
        assert!(replaying, "the store asks nothing for the dropped step");
    }

    /// A write asked after a write the device has not answered goes to the device only once the
    /// first is answered, however the device orders its calls: an origin's next step writes into
    /// what its last one made, and the pass that asked both went on without either answer. A read
    /// waits for neither.
    #[test]
    fn a_write_after_a_write_on_its_way_is_asked_once_the_first_landed() {
        let runtime = runtime();
        let (woken, _wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let landing = Landing::default();
        let (read, write) = commands();
        let next = serde_json::to_string(&Command::Batch(vec![Command::Get {
            kind: "tl.app.Layout".to_owned(),
            id: "root-layout".to_owned(),
        }]))
        .unwrap();
        let (let_write_go, write_goes) = tokio::sync::oneshot::channel::<()>();
        let on_the_loop = tilo_session_client::daemon_documents::OnTheLoop::mark();
        let taken = write_of(&record);
        let first = asked_of(
            &told,
            &asked,
            &landing,
            runtime.handle(),
            "app",
            &write,
            async move {
                let _ = write_goes.await;
                taken.await
            },
        );
        assert!(
            first.is_ok_and(|reply| reply == super::pending().unwrap()),
            "the first write is on its way"
        );
        let (next_done, next_answered) = std::sync::mpsc::channel();
        let seen = Arc::clone(&record);
        let second = asked_of(
            &told,
            &asked,
            &landing,
            runtime.handle(),
            "app",
            &next,
            async move {
                let _ = next_done.send(seen.load(Ordering::SeqCst));
                Ok(b"taken".to_vec())
            },
        );
        assert!(
            second.is_ok_and(|reply| reply == super::pending().unwrap()),
            "the second write is on its way"
        );
        drop(on_the_loop);
        // A read goes to the device at once, the first write still on its way.
        let _waits = WaitsForAnswers::now();
        assert_eq!(
            asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                &read,
                read_of(&record)
            )
            .unwrap(),
            b"0",
            "a read waits for no write"
        );
        assert!(
            next_answered
                .recv_timeout(std::time::Duration::from_millis(200))
                .is_err(),
            "the second write reached the device before the first"
        );
        let_write_go.send(()).unwrap();
        assert_eq!(
            next_answered
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("the second write is asked once the first landed"),
            1,
            "the device took the first write before the second"
        );
    }

    /// A read on its way when the workspace moves on wakes the pass waiting for it, which asks
    /// it again once and reads what the workspace holds now.
    #[test]
    fn a_read_on_its_way_when_the_workspace_moves_is_asked_again_once() {
        let runtime = runtime();
        let (woken, wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let landing = Landing::default();
        let (read, _) = commands();
        let (answer, answering) = tokio::sync::oneshot::channel::<()>();
        let first = asked_of(
            &told,
            &asked,
            &landing,
            runtime.handle(),
            "app",
            &read,
            async move {
                let _ = answering.await;
                Ok(b"0".to_vec())
            },
        );
        assert_eq!(first.unwrap(), super::pending().unwrap());
        record.store(1, Ordering::SeqCst);
        told.forget();
        let waiting = asked_of(
            &told,
            &asked,
            &landing,
            runtime.handle(),
            "app",
            &read,
            asked_again(),
        );
        assert_eq!(
            waiting.unwrap(),
            super::pending().unwrap(),
            "it waits for the read on its way"
        );
        answer.send(()).unwrap();
        wakes.recv().unwrap();
        let _waits = WaitsForAnswers::now();
        let again = asked_of(
            &told,
            &asked,
            &landing,
            runtime.handle(),
            "app",
            &read,
            read_of(&record),
        );
        assert_eq!(
            again.unwrap(),
            b"1",
            "the read is asked again and reads what moved"
        );
    }

    /// A write of a step, `title`d, as the invocation `invocation` stamps it at `moment`: what a
    /// step asked again on a later pass writes, the same but for when it was stamped.
    fn put(invocation: &str, title: &str, moment: u64) -> String {
        let fields = std::collections::BTreeMap::from([(
            "title".to_owned(),
            collab_types::store::Cell::One(collab_types::store::Value::Text(title.to_owned())),
        )]);
        serde_json::to_string(&Command::Put {
            kind: "tl.app.Task".to_owned(),
            id: "task".to_owned(),
            resource: collab_types::store::Resource {
                readers: "*".to_owned(),
                parent: None,
                order: None,
                fields,
                read: None,
            },
            stamp: collab_types::Stamp {
                verb: "new_task".to_owned(),
                invocation: invocation.to_owned(),
                at: format!("2026-12-02T11:41:{:02}Z", moment % 60),
                moment,
                ..collab_types::Stamp::default()
            },
        })
        .unwrap()
    }

    /// What the daemon answers a command it must not be asked for: one on its way.
    fn asked_again() -> Daemon {
        Box::pin(async { panic!("the device is asked again for a command on its way") })
    }

    /// A step asked again on pass after pass while its write is on its way is the same write,
    /// stamped anew ([`Replayed`]): the device is asked for it once, every pass in between waits for that
    /// answer, and the pass the answer wakes reads it. A store asking each pass's write would send
    /// the device one more on every pass while it is slow to answer, and fall further behind.
    #[test]
    fn a_step_asked_again_while_its_write_is_on_its_way_is_sent_once() {
        let runtime = runtime();
        let (woken, wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let landing = Landing::default();
        // The session's loop asks it: a pass waits no longer than its patience for the device.
        let _on_the_loop = tilo_session_client::daemon_documents::OnTheLoop::mark();
        // The device answers the write only once the test lets it.
        let (answer, answering) = tokio::sync::oneshot::channel::<()>();
        let step = Replayed::new();
        let first = {
            let _pass = step.pass();
            let record = Arc::clone(&record);
            asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                &put("r-1", "Book the ferry", 1),
                async move {
                    let _ = answering.await;
                    record.fetch_add(1, Ordering::SeqCst);
                    Ok(b"taken".to_vec())
                },
            )
        };
        assert_eq!(
            first.unwrap(),
            super::pending().unwrap(),
            "the write is on its way"
        );
        for pass in 2..12 {
            let _pass = step.pass();
            let again = asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                &put("r-1", "Book the ferry", pass),
                asked_again(),
            );
            assert_eq!(
                again.unwrap(),
                super::pending().unwrap(),
                "pass {pass} waits for it"
            );
        }
        answer.send(()).unwrap();
        wakes.recv().unwrap();
        let _pass = step.pass();
        let read = asked_of(
            &told,
            &asked,
            &landing,
            runtime.handle(),
            "app",
            &put("r-1", "Book the ferry", 12),
            asked_again(),
        );
        assert_eq!(
            read.unwrap(),
            b"taken",
            "the woken pass reads what the write answered"
        );
        assert_eq!(
            record.load(Ordering::SeqCst),
            1,
            "the device took the write once"
        );
    }

    /// The workspace moving on (another device's change, or this write landing) lets go of what
    /// was read, never of a write: one on its way is not asked again, and the same write asked
    /// again after it reads what it answered.
    #[test]
    fn a_write_on_its_way_when_the_workspace_moves_is_sent_once() {
        let runtime = runtime();
        let (woken, wakes) = std::sync::mpsc::channel();
        let (told, asked, _record) = kept_store(woken);
        let landing = Landing::default();
        let (answer, answering) = tokio::sync::oneshot::channel::<()>();
        let first = asked_of(
            &told,
            &asked,
            &landing,
            runtime.handle(),
            "app",
            &put("r-1", "Ferry", 1),
            async move {
                let _ = answering.await;
                Ok(b"taken".to_vec())
            },
        );
        assert_eq!(first.unwrap(), super::pending().unwrap());
        told.forget();
        let again = asked_of(
            &told,
            &asked,
            &landing,
            runtime.handle(),
            "app",
            &put("r-1", "Ferry", 1),
            asked_again(),
        );
        assert_eq!(
            again.unwrap(),
            super::pending().unwrap(),
            "still on its way, not asked again"
        );
        answer.send(()).unwrap();
        wakes.recv().unwrap();
        told.forget();
        let read = asked_of(
            &told,
            &asked,
            &landing,
            runtime.handle(),
            "app",
            &put("r-1", "Ferry", 1),
            asked_again(),
        );
        assert_eq!(
            read.unwrap(),
            b"taken",
            "what it answered outlives the workspace moving on"
        );
    }

    /// Two presses of the same thing are two invocations: each is its own write, whatever they
    /// write alike, and the device takes both.
    #[test]
    fn two_presses_writing_alike_are_two_writes() {
        let runtime = runtime();
        let (woken, _wakes) = std::sync::mpsc::channel();
        let (told, asked, record) = kept_store(woken);
        let landing = Landing::default();
        let _waits = WaitsForAnswers::now();
        for invocation in ["r-1", "r-2"] {
            let written = asked_of(
                &told,
                &asked,
                &landing,
                runtime.handle(),
                "app",
                &put(invocation, "", 1),
                write_of(&record),
            );
            assert_eq!(written.unwrap(), b"taken");
        }
        assert_eq!(
            record.load(Ordering::SeqCst),
            2,
            "the device took both presses"
        );
    }

    /// A move of the apps' records waits for the device's answer however slow: one refused on an
    /// answer still on its way would leave the records outside the workspace for good.
    #[test]
    fn a_move_waits_for_the_device_to_answer() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let asked = std::sync::Mutex::new(Asked::default());
        // The device answers only once the test lets it, well after a pass's patience.
        let waits = WaitsForAnswers::now();
        let answer = answered_within(runtime.handle(), &asked, "key".to_owned(), async {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            Ok(b"kept".to_vec())
        });
        assert_eq!(
            answer.unwrap(),
            b"kept",
            "the move read the device's answer"
        );
        drop(waits);
        // A device that never answers: the pass after the move goes on without it.
        let after = answered_within(runtime.handle(), &asked, "other".to_owned(), async {
            std::future::pending::<()>().await;
            Ok(b"later".to_vec())
        });
        assert!(
            after.is_err(),
            "a pass after the move waits no longer: {after:?}"
        );
    }

    /// The session's loop waits a pass's patience for the device, whatever the step that asks
    /// says it must: the answer is read on the pass the store wakes it for, and every pass in
    /// between answers the person. Without the loop's rule this waits at the step's will.
    #[test]
    fn a_command_on_the_loop_is_never_waited_for() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let asked = std::sync::Mutex::new(Asked::default());
        // The step says it must not go on without the answer, as the move and a shell part do.
        let waits = WaitsForAnswers::now();
        let on_the_loop = tilo_session_client::daemon_documents::OnTheLoop::mark();
        // The device answers only once the loop has gone on: a loop that waited for it would
        // never come back.
        let (answer, answering) = tokio::sync::oneshot::channel::<()>();
        let first = answered_within(runtime.handle(), &asked, "key".to_owned(), async {
            let _ = answering.await;
            Ok(b"kept".to_vec())
        });
        assert!(
            first.is_err(),
            "a loop does not wait for an answer still on its way: {first:?}"
        );
        drop(on_the_loop);
        // The answer lands, and the step off the loop that asks again, waiting for it, reads it
        // without asking the device.
        answer.send(()).unwrap();
        let second = answered_within(runtime.handle(), &asked, "key".to_owned(), async {
            panic!("the device is not asked again for an answer that came")
        });
        drop(waits);
        assert_eq!(second.unwrap(), b"kept", "the answer kept for this pass");
    }

    /// A device slow to answer costs the pass its patience and no more: the command is answered
    /// from the thread it was asked on when the answer came, and the pass that asks again reads
    /// it there. A desktop whose loop waited on its device would freeze for the person.
    #[test]
    fn a_command_the_device_is_slow_to_answer_never_holds_the_pass() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let asked = std::sync::Mutex::new(Asked::default());
        // The device answers only once the test lets it: a pass that waited for it would never
        // come back.
        let (answer, answering) = tokio::sync::oneshot::channel::<()>();
        let first = answered_within(runtime.handle(), &asked, "key".to_owned(), async {
            let _ = answering.await;
            Ok(b"kept".to_vec())
        });
        assert!(
            first.is_err(),
            "an answer not yet come is not waited for: {first:?}"
        );
        // The answer lands, and the step that asks again, waiting for it, reads it without
        // asking the device.
        answer.send(()).unwrap();
        let waits = WaitsForAnswers::now();
        let second = answered_within(runtime.handle(), &asked, "key".to_owned(), async {
            panic!("the device is not asked again for an answer that came")
        });
        drop(waits);
        assert_eq!(second.unwrap(), b"kept", "the answer kept for this pass");
        assert!(
            asked.lock().unwrap().pending.is_empty(),
            "nothing waits on the device now"
        );
    }
}
