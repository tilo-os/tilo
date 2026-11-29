//! The session's own services, as a connection reaches them: the one search, the records of the
//! packages the session runs itself, the person's own steps on the session's actions, the
//! readings its services publish, and what a task's host loads ([`SessionServices`]); and the
//! device's one dispatch with those beside it ([`Host`]), which the control socket, the activity's
//! undo and the task programs' host call through. An agent program of this login reaches none of
//! this here: the session hands its connection to the device's daemon ([`crate::agent_socket`]).

pub(crate) mod service_steps;
mod task_hosts;

pub(crate) use service_steps::{ServiceStep, invoke_service_step};
use service_steps::{arguments_of, with_turn_beside};
use task_hosts::SessionCatalogue;

use std::collections::HashMap;

use std::sync::Arc;
use std::time::Duration;

use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, Completer, ContentPuts,
    InvocationReceipt, InvocationState, InvokeRequest, Pending,
};
use tilo_lock::MutexRecover as _;
use tilo_service::Wake;
use tilo_session_core::desktop::state::DesktopHandle;

use crate::platform::steps::SessionSteps as _;

// The records a connection reads and changes, which the services answer for.
mod records;
pub(crate) use records::ServiceRecords;

/// What a connection asks of the session's own services: answered on the loop's pass, the only place
/// that may touch them.
enum ApiAsk {
    /// What the session's one search finds by `needle`: the same search the
    /// palette and text typed on the canvas run, answered here because the
    /// search lives on the loop's thread.
    Find {
        needle: String,
        /// The workspace an agent asking works in, which alone it finds in; `None` for the person.
        workspace: Option<String>,
        done: crate::search::FoundSearch,
    },
    /// Run one of their actions as a step of an agent's turn, already decided
    /// by the broker where it lands: `slot` is its arguments in their slot
    /// form, as the broker carries them, and `beside` the place the ask is in
    /// (the turn's conversation, or empty for the place in front). No
    /// `reads_only`: the broker decided the step.
    Step(Box<StepAsked>),
    /// The page `query` asks of a level of the services' records under its parent, whose items
    /// the page they offer the device's dispatch leaves out ([`crate::services::app_wire::level_page`]).
    Level {
        query: Box<tilo_actions::remote::CatalogueQuery>,
        done: tilo_actions::remote::Completer<tilo_actions::remote::CataloguePage>,
    },
    /// The packages the session runs itself, which a task's host loads to run programs against:
    /// each one's compiled module, its description embedded, the packages it uses first
    /// ([`task_hosts`] adds every installed app).
    Apps(tilo_actions::remote::Completer<Vec<runtime_portal::process_link::App>>),
}

/// A step an agent's turn runs as the person, asked of the session's loop: `slot` is its
/// arguments in their slot form, as the broker carries them, and `beside` the place the ask is
/// in (the turn's conversation, or empty for the place in front). No `reads_only`: the broker
/// decided the step.
struct StepAsked {
    step: crate::platform::steps::Step,
    done: tilo_actions::remote::Completer<
        Result<Option<tilo_actions::ActionOutput>, ActionCallError>,
    >,
}

/// The boundary between the server's connections and the session's own services.
pub(crate) struct SessionServices {
    asks: std::sync::Mutex<Vec<ApiAsk>>,
    wake: Wake,
    /// Who sits here: the person a program typed in a conversation runs as.
    person: String,
    /// The session's own actions, which it hands to a connection's services as they are read on
    /// its pass: `None` on a session that serves no broker and lists them itself.
    actions: std::sync::OnceLock<Arc<crate::session_actions::SessionActions>>,
    /// The workspace each of the shell's windows stands in, by its tab, as of the loop's last
    /// pass: an agent works in one workspace, and the shell's windows of another are not its.
    tabs: std::sync::Mutex<HashMap<u64, String>>,
    /// The shell's workspaces, as of the loop's last pass: each one's decimal id, name and the id it
    /// is shared under, by which an action names a workspace.
    workspaces: std::sync::Mutex<Vec<[String; 2]>>,
    /// The workspaces on the shell this session is founding or about to found, by their id, as of
    /// the loop's last pass: an ask of one of them waits for the founding and is delivered once it
    /// lands, rather than refused for a workspace this device is making.
    founding: std::sync::Mutex<std::collections::BTreeSet<String>>,
    /// The asks held for a workspace this session is founding, until the loop delivers them.
    held: std::sync::Mutex<Vec<HeldFounding>>,
    /// The catalogues held for a workspace this session is founding, until the loop delivers
    /// them: a catalogue is asked as a workspace, and one this device is making answers none yet.
    held_catalogues: std::sync::Mutex<Vec<HeldCatalogue>>,
    /// The device's tilolang processes, which start a task's host as they start every app's
    /// process: unset until the session reaches them, and on a session that reaches none.
    processes: std::sync::OnceLock<runtime_portal::device_processes::Device>,
    /// How the person's workspaces stand, to tell a workspace this device holds from one it is
    /// founding even between passes (a founding is under way while the loop waits for it).
    view: std::sync::OnceLock<Arc<crate::workspace_view::WorkspaceView>>,
    /// The apps whose records the session's services keep, the packages it runs itself: only
    /// their records are read and changed on the loop's pass. Every other app's are the
    /// workspace's, which a connection reads without waiting for a pass.
    kept: std::sync::Mutex<std::collections::BTreeSet<String>>,
    /// The resources the session's services publish, each at any depth, as the loop's last pass
    /// read them ([`Self::keep_served`]): a call at the session's own provider whose resource is
    /// one of these is answered telling the caller it stands at the services' own provider, not
    /// refused as an action that does not exist.
    served: std::sync::Mutex<Vec<String>>,
    /// The app wire's link, which reads what the session's services publish ([`Self::keep_published`]).
    published: std::sync::OnceLock<Arc<dyn tilo_app_host::services::PublishedResources>>,
    /// Why the apps of each shell workspace this device holds but is not admitted to yet run
    /// nothing, by the workspace's id, as of the loop's last pass ([`Self::keep_awaiting`]).
    awaiting: std::sync::Mutex<HashMap<String, String>>,
    /// When [`Self::awaiting`] was last read: once a second, not on every pass.
    awaited_at: std::sync::Mutex<Option<std::time::Instant>>,
    /// What changed in the records of the workspaces this device holds, for a watch of a whole
    /// workspace ([`crate::change_feed`]).
    changes: Arc<crate::change_feed::Feeds>,
    /// The follows watching the resources the session's services publish themselves, woken when
    /// what they publish moves ([`Self::watch_reading`]).
    readings_woken: std::sync::Mutex<Vec<tilo_actions::remote::ResourceWake>>,
    /// The services' revision the follows were last woken at: a pass that published nothing new
    /// wakes none.
    readings_at: std::sync::Mutex<u64>,
}

/// Every resource of `resources` and of their children, each by its id, in the order a lookup
/// reads them: what the session's services publish, at any depth.
fn served_ids(resources: &[tilo_actions::ResourceSpec], out: &mut Vec<String>) {
    for resource in resources {
        out.push(resource.id.as_str().to_owned());
        served_ids(&resource.children, out);
    }
}

/// An ask of a workspace this session is founding, held until the founding lands: the broker
/// takes it then as it would have at the ask, so nothing of a workspace this device is making is
/// refused or dropped.
struct HeldFounding {
    /// The workspace the ask names, by its id.
    workspace: String,
    caller: Caller,
    request: InvokeRequest,
    /// The dispatch that would have taken it: the same one, once the workspace is the service's.
    state: Option<Arc<Dispatch>>,
    done: Completer<Result<InvocationReceipt, ActionCallError>>,
}

/// A catalogue asked as a workspace this session is founding, held until the founding lands: what
/// it lists is decided by the workspace, so this device answers it once the workspace is its.
struct HeldCatalogue {
    /// The workspace the ask names, by its id.
    workspace: String,
    caller: Caller,
    query: CatalogueQuery,
    /// The dispatch that would have answered it: the same one, once the workspace is the
    /// service's.
    state: Option<Arc<Dispatch>>,
    done: Completer<Result<CataloguePage, ActionCallError>>,
}

/// How often the loop reads again which workspaces wait for their host to admit this device: the
/// admission arrives from the host, at most once per workspace.
const AWAITED_EVERY: Duration = Duration::from_secs(1);

/// How long a connection's thread waits on the session's pass for an answer (its record, a change,
/// the modules): the loop answers each pass, so this is only a bound on a frozen session rather
/// than a wait that should ever reach it.
const WAIT: Duration = Duration::from_secs(30);

/// How long a service's `find` waits for its sources before answering with the rows that came: a
/// source reading a disk, a mailbox or a service off the loop has its own time, and the find is
/// answered with what is in rather than the loop or the caller waiting longer than this. The
/// answer says in its log which source did not (a called tool reads the rows, not the log).
const FIND_WITHIN: Duration = Duration::from_secs(10);

impl crate::platform::steps::SessionSteps for SessionServices {
    /// Run the session's own action `address` as `actor` with `slot` (its
    /// arguments in the slot form the broker carries), as a step of an agent's
    /// turn the broker already decided: answered on the loop's pass, which is
    /// where the layout and the windows are.
    fn invoke_step(
        &self,
        step: crate::platform::steps::Step,
        done: tilo_actions::remote::Completer<
            Result<Option<tilo_actions::ActionOutput>, ActionCallError>,
        >,
    ) {
        self.ask(ApiAsk::Step(Box::new(StepAsked { step, done })));
    }

    /// The loop passes again: a step that waits looks whether it was stopped.
    fn stopped(&self) {
        (self.wake)();
    }
}

impl SessionServices {
    /// Who sits here: the person a program typed in a conversation, or one an agent writes in its
    /// task, runs as.
    pub(crate) fn person(&self) -> &str {
        &self.person
    }

    /// Whether the session's services keep `app`'s records (a package it runs itself): those are
    /// read and changed on the loop's pass, every other app's are the workspace's.
    pub(crate) fn keeps(&self, app: &str) -> bool {
        self.kept.lock_recover().contains(app)
    }

    /// Keep the resources the session's services publish, each at any depth, as the loop's last
    /// pass read them: what a call at the session's own provider for one of them is pointed at the
    /// services' provider for, rather than refused as an action that does not exist.
    pub(crate) fn keep_served(&self, resources: &[tilo_actions::ResourceSpec]) {
        let mut ids = Vec::new();
        served_ids(resources, &mut ids);
        *self.served.lock_recover() = ids;
    }

    /// Whether `resource` is one of the session's services', as its last pass read them.
    fn serves(&self, resource: &str) -> bool {
        self.served
            .lock_recover()
            .iter()
            .any(|served| served == resource)
    }

    /// Address an action of a record the session's services keep (a package it runs itself) to
    /// the session's own provider: the session is that record's origin, so its action is one of
    /// the session's own steps.
    pub(crate) fn address_kept(&self, request: &mut InvokeRequest) {
        let provider = &request.target.provider;
        if tilo_actions::remote::names_app(provider) && self.keeps(provider) {
            wire_provider().clone_into(&mut request.target.provider);
        }
    }

    /// The services `wake` wakes the loop for, shared by every connection that asks the session's own
    /// services, for the person sitting here.
    pub(crate) fn new(wake: Wake, person: &str) -> Self {
        Self {
            asks: std::sync::Mutex::new(Vec::new()),
            wake,
            person: person.to_owned(),
            actions: std::sync::OnceLock::new(),
            tabs: std::sync::Mutex::new(HashMap::new()),
            workspaces: std::sync::Mutex::new(Vec::new()),
            kept: std::sync::Mutex::default(),
            served: std::sync::Mutex::default(),
            published: std::sync::OnceLock::new(),
            awaiting: std::sync::Mutex::default(),
            awaited_at: std::sync::Mutex::default(),
            changes: Arc::default(),
            founding: std::sync::Mutex::default(),
            held: std::sync::Mutex::default(),
            held_catalogues: std::sync::Mutex::default(),
            processes: std::sync::OnceLock::new(),
            view: std::sync::OnceLock::new(),
            readings_woken: std::sync::Mutex::default(),
            readings_at: std::sync::Mutex::default(),
        }
    }

    /// Follow what the session's services publish: wake `wake` once they move, as a write lands a
    /// record ([`Self::readings_moved`]). The reader decides again for itself whether the reading
    /// it follows actually changed.
    pub(crate) fn watch_reading(&self, wake: &tilo_actions::remote::ResourceWake) {
        let mut woken = self.readings_woken.lock_recover();
        woken.retain(tilo_actions::remote::ResourceWake::waiting);
        woken.push(wake.clone());
    }

    /// What the session's services publish moved to `revision`: wake every follow waiting on it,
    /// once for that revision. A follow woken with nothing new waits again; nothing polls on a
    /// timer of its own.
    pub(crate) fn readings_moved(&self, revision: u64) {
        let mut at = self.readings_at.lock_recover();
        if *at == revision {
            return;
        }
        *at = revision;
        drop(at);
        let woken = std::mem::take(&mut *self.readings_woken.lock_recover());
        for wake in woken {
            wake.wake();
        }
    }

    /// Start a task's host through `processes` from now on: the device's, which start every
    /// tilolang process of this computer.
    pub(crate) fn keep_processes(&self, processes: runtime_portal::device_processes::Device) {
        let _ = self.processes.set(processes);
    }

    /// Where the programs of a task run as `person` here are done: each task's host, which the
    /// device's processes start over this session's catalogue. `None` on a session that reaches
    /// no tilolang process.
    pub(crate) fn task_hosts(
        self: &Arc<Self>,
        person: Option<&str>,
    ) -> Option<Arc<tilo_runtime::device::tasks::TaskHosts>> {
        let processes = self.processes.get()?;
        Some(Arc::new(tilo_runtime::device::tasks::TaskHosts::new(
            Arc::new(processes.clone()),
            person,
            Arc::new(SessionCatalogue::new(Arc::clone(self))),
        )))
    }

    /// Follow the changes of the workspaces' records in the device's workspace service `reads`,
    /// woken by what `changes` notes.
    pub(crate) fn keep_records(
        &self,
        reads: std::sync::Arc<dyn tilo_peer_state::workspace_documents::DeviceDocuments>,
        changes: crate::platform::records::Changes,
    ) {
        self.changes.keep(reads, changes);
    }

    /// Keep which of the shell's workspaces this device holds but its host has not taken it in
    /// yet, read from `view` on the loop's pass: a machine copied from one of the person's
    /// devices is a device of its own, and only the workspace's host admits it, once it reaches
    /// that host. Until then the workspace's apps take part in nothing there, so what is asked of
    /// them is refused at once, saying so ([`Self::awaited_reason`]).
    pub(crate) fn keep_awaiting(
        &self,
        handle: &DesktopHandle,
        view: &crate::workspace_view::WorkspaceView,
    ) {
        {
            let mut at = self.awaited_at.lock_recover();
            let now = std::time::Instant::now();
            if at.is_some_and(|at| now.duration_since(at) < AWAITED_EVERY) {
                return;
            }
            *at = Some(now);
        }
        let awaiting = handle.read(|tree| {
            tree.workspaces
                .iter()
                .filter_map(|workspace| {
                    let host = view.awaited_host(workspace.id())?;
                    Some((
                        workspace.id().to_string(),
                        awaited_sentence(
                            &tilo_session_core::desktop::names::workspace(&workspace.name),
                            &host,
                        ),
                    ))
                })
                .collect()
        });
        *self.awaiting.lock_recover() = awaiting;
    }

    /// Why an action of `provider` 's app is refused: the workspace it runs in is one this device
    /// holds but is not admitted to yet. `None` for any other provider.
    fn awaited_reason(&self, provider: &str) -> Option<String> {
        let workspace = app_provider_workspace(provider)?;
        self.awaiting.lock_recover().get(workspace).cloned()
    }

    /// The session's services keep `app`'s records from now on.
    pub(crate) fn keep_records_of(&self, app: &str) {
        self.kept.lock_recover().insert(app.to_owned());
    }

    /// Keep how the person's workspaces stand: what tells a workspace this device holds from one
    /// it is founding, even between passes.
    pub(crate) fn keep_view(&self, view: Arc<crate::workspace_view::WorkspaceView>) {
        let _ = self.view.set(view);
    }

    /// Keep the workspaces this session is founding, as of the loop's last pass: an ask of one of
    /// them waits for the founding ([`Self::hold_founding`]), and what waits is delivered when it
    /// is no longer being founded ([`Self::release_founding`]).
    pub(crate) fn keep_founding(&self, founding: std::collections::BTreeSet<String>) {
        *self.founding.lock_recover() = founding;
    }

    /// Whether `workspace` is one this session is founding now: on the shell, made here, and not
    /// this device's yet, or a founding of it under way.
    pub(crate) fn founding_here(&self, workspace: &str) -> bool {
        self.founding.lock_recover().contains(workspace)
            || self
                .view
                .get()
                .is_some_and(|view| founding_of(view, workspace))
    }

    /// Hold an ask of the workspace `workspace` until this session's founding of it lands, and
    /// answer the asker then: the broker takes it as it would have at the ask, so nothing of a
    /// workspace this device is making is refused or dropped.
    pub(crate) fn hold_founding(
        &self,
        workspace: String,
        caller: Caller,
        request: InvokeRequest,
        state: Option<Arc<Dispatch>>,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let (done, answer) = tilo_actions::remote::pending();
        self.held.lock_recover().push(HeldFounding {
            workspace,
            caller,
            request,
            state,
            done,
        });
        (self.wake)();
        answer
    }

    /// Hold a catalogue asked as `workspace`, a workspace this session is founding, until the
    /// founding lands, and answer the asker then: what it lists is decided by the workspace, so
    /// asking before it exists is asking nobody. As an ask of an action, it is never refused for a
    /// workspace this device is making, and never dropped.
    pub(crate) fn hold_founding_catalogue(
        &self,
        workspace: String,
        caller: Caller,
        query: CatalogueQuery,
        state: Option<Arc<Dispatch>>,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        let (done, answer) = tilo_actions::remote::pending();
        self.held_catalogues.lock_recover().push(HeldCatalogue {
            workspace,
            caller,
            query,
            state,
            done,
        });
        (self.wake)();
        answer
    }

    /// Deliver every ask held for a workspace this session is no longer founding: as of the loop's
    /// last pass it is this device's now, or the founding was given up, and the asker hears what
    /// the broker says either way.
    pub(crate) fn release_founding(&self) {
        let mut ready = Vec::new();
        {
            let mut held = self.held.lock_recover();
            let mut kept = Vec::with_capacity(held.len());
            for ask in std::mem::take(&mut *held) {
                if self.founding_here(&ask.workspace) {
                    kept.push(ask);
                } else {
                    ready.push(ask);
                }
            }
            *held = kept;
        }
        let mut catalogues = Vec::new();
        {
            let mut held = self.held_catalogues.lock_recover();
            let mut kept = Vec::with_capacity(held.len());
            for ask in std::mem::take(&mut *held) {
                if self.founding_here(&ask.workspace) {
                    kept.push(ask);
                } else {
                    catalogues.push(ask);
                }
            }
            *held = kept;
        }
        for ask in ready {
            // The broker's answer waits on this session's loop for a launch to start, so it is
            // taken off the loop, as every ask the broker takes is: the loop that holds the ask is
            // the one that would have to answer it.
            let deliver = async move {
                let delivered = match &ask.state {
                    Some(dispatch) => dispatch.invoke(&ask.caller, ask.request),
                    None => Pending::ready(Err(ActionCallError::Unavailable {
                        reason: "this desktop's apps are not running here".to_owned(),
                    })),
                };
                let done = ask.done;
                delivered.then(move |answer| {
                    if let Some(answer) = answer {
                        done.complete(answer);
                    }
                });
            };
            match tilo_rt::try_app() {
                Ok(runtime) => {
                    runtime.spawn(deliver);
                }
                Err(error) => tracing::warn!(
                    %error,
                    "no task delivers an ask held for a workspace this session was founding"
                ),
            }
        }
        for ask in catalogues {
            // The catalogue is answered off the loop for the same reason an ask's answer is.
            let deliver = async move {
                let delivered = match &ask.state {
                    Some(dispatch) => dispatch.query(&ask.caller, ask.query),
                    None => Pending::ready(Err(ActionCallError::Unavailable {
                        reason: "this desktop's apps are not running here".to_owned(),
                    })),
                };
                let done = ask.done;
                delivered.then(move |answer| {
                    if let Some(answer) = answer {
                        done.complete(answer);
                    }
                });
            };
            match tilo_rt::try_app() {
                Ok(runtime) => {
                    runtime.spawn(deliver);
                }
                Err(error) => tracing::warn!(
                    %error,
                    "no task delivers a catalogue held for a workspace this session was founding"
                ),
            }
        }
    }

    /// Keep where the shell's windows stand now, read from `handle` on the loop's pass.
    pub(crate) fn keep_tabs(&self, handle: &DesktopHandle) {
        let tabs = handle.read(|tree| {
            let mut tabs = HashMap::new();
            for workspace in &tree.workspaces {
                let id = workspace.id().to_string();
                for tab in workspace
                    .strips
                    .iter()
                    .flat_map(|strip| &strip.window_groups)
                    .flat_map(|group| &group.tabs)
                {
                    tabs.insert(tab.id, id.clone());
                }
            }
            tabs
        });
        *self.tabs.lock_recover() = tabs;
        let workspaces = handle.read(|tree| {
            tree.workspaces
                .iter()
                .map(|workspace| {
                    [
                        workspace.id().to_string(),
                        tilo_session_core::desktop::names::workspace(&workspace.name),
                    ]
                })
                .collect()
        });
        *self.workspaces.lock_recover() = workspaces;
    }

    /// Whether `request` branches a workspace other than `workspace` , or one the shell does not
    /// know ([`crate::workspace_branch::branches_elsewhere`]).
    fn branches_elsewhere(&self, request: &InvokeRequest, workspace: &str) -> bool {
        let workspaces = self.workspaces.lock_recover().clone();
        crate::workspace_branch::branches_elsewhere(request, &workspaces, workspace)
    }

    /// Whether the shell's window `resource` (`desktop:tab:<tab>`) stands in a workspace other than
    /// `workspace`: a window the shell no longer knows is no one's.
    fn window_elsewhere(&self, resource: &str, workspace: &str) -> bool {
        tilo_session_core::desktop::window::resource_tab(resource).is_some_and(|tab| {
            self.tabs
                .lock_recover()
                .get(&tab)
                .is_none_or(|stands| stands != workspace)
        })
    }

    /// Read what the session's services publish through `published`, the app wire's link, from
    /// now on: the one reader of them, which the device's daemon reaches over the link too.
    pub(crate) fn keep_published(
        &self,
        published: Arc<dyn tilo_app_host::services::PublishedResources>,
    ) {
        let _ = self.published.set(published);
    }

    /// The app wire's link, once the session serves one.
    pub(crate) fn published(
        &self,
    ) -> Option<&Arc<dyn tilo_app_host::services::PublishedResources>> {
        self.published.get()
    }

    /// The session's own actions these services hand a connection, once the session has them.
    pub(crate) fn keep_actions(&self, actions: Arc<crate::session_actions::SessionActions>) {
        let _ = self.actions.set(actions);
    }

    /// The session's own actions, once they are made.
    pub(crate) fn actions(&self) -> Option<Arc<crate::session_actions::SessionActions>> {
        self.actions.get().cloned()
    }

    fn ask(&self, ask: ApiAsk) {
        self.asks.lock_recover().push(ask);
        (self.wake)();
    }

    /// What the session's one search finds by `needle` , answered on the loop's pass: the search
    /// lives on the thread holding the desktop.
    pub(crate) fn find(
        &self,
        needle: String,
        workspace: Option<String>,
        done: crate::search::FoundSearch,
    ) {
        self.ask(ApiAsk::Find {
            needle,
            workspace,
            done,
        });
    }

    /// Read the page `query` asks of a level of the services' records on the loop's next pass,
    /// answering `done` with it.
    pub(crate) fn level(
        &self,
        query: tilo_actions::remote::CatalogueQuery,
        done: tilo_actions::remote::Completer<tilo_actions::remote::CataloguePage>,
    ) {
        self.ask(ApiAsk::Level {
            query: Box::new(query),
            done,
        });
    }

    /// Answer what the connections asked since the last pass, from `surfaces`,
    /// the `services` the session runs, and the one `search`; `shows` names
    /// the resources a place can show, as the layout holds them, and
    /// `person` is whose calls are their own, not someone's for them.
    ///
    /// The services are borrowed briefly, one ask at a time: a change they carry out is the
    /// published action's own, so a run never needs the services held across a turn of the
    /// loop, and no borrow outlives a single answer.
    pub(crate) fn answer(
        &self,
        surfaces: &tilo_session_core::surfaces::Surfaces,
        services: &std::rc::Rc<std::cell::RefCell<tilo_service::Services>>,
        search: &crate::search::SessionSearch,
        shows: &std::rc::Rc<dyn Fn(&str) -> bool>,
        look: &mut tilo_session_core::surfaces::Look<'_>,
    ) {
        let asked = std::mem::take(&mut *self.asks.lock_recover());
        for ask in asked {
            match ask {
                ApiAsk::Find {
                    needle,
                    workspace,
                    done,
                } => {
                    // Asked, never waited for here: the sources answer on their own threads, and
                    // the loop takes the answer up on a later pass ([`crate::search::SessionSearch::poll_finds`]).
                    // A source that never answers cuts the find off at the caller's own deadline.
                    search.find_soon(
                        &needle,
                        workspace.as_deref(),
                        std::rc::Rc::clone(shows),
                        FIND_WITHIN,
                        done,
                    );
                }
                ApiAsk::Step(step) => {
                    let StepAsked {
                        step:
                            crate::platform::steps::Step {
                                actor,
                                address,
                                slot,
                                beside,
                                serving,
                                stop,
                                device,
                            },
                        done,
                    } = *step;
                    match arguments_of(slot.as_deref()) {
                        // A step a service publishes runs there, on the record the service keeps —
                        // Chat's `record-work` on a turn's summons is the session's Chat service's,
                        // not the layout's. Every other step is the session's own services': the
                        // layout, the windows and the notices. Any resource a service publishes,
                        // at any depth: a note in a notebook the session keeps is the service's as
                        // its notebook is.
                        Ok(arguments)
                            if tilo_actions::api::resolve(
                                &services.borrow().resources(),
                                &address,
                            )
                            .is_some() =>
                        {
                            invoke_service_step(
                                services,
                                ServiceStep {
                                    actor: &actor,
                                    device,
                                    run: serving.group.as_ref(),
                                    address: &address,
                                    arguments: &arguments,
                                    beside: &beside,
                                    stop,
                                },
                                done,
                            );
                        }
                        // The system's `open` stands a place beside the conversation of the turn that
                        // asked when it names none (`docs/designs/app-language/one-app-model.md` §3).
                        // What it changes in the layout names the invocation it serves.
                        Ok(arguments) => done.complete(
                            tilo_actions::with_invoking_context(Some(serving), || {
                                surfaces.invoke_as(
                                    &actor,
                                    &address,
                                    &with_turn_beside(&address, &arguments, &beside),
                                    look,
                                )
                            })
                            .map(tilo_ui_base::host_operation::ResourceOperationStart::completed)
                            .map_err(|error| ActionCallError::from_api(&error)),
                        ),
                        Err(why) => done.complete(Err(why)),
                    }
                }
                ApiAsk::Level { query, done } => {
                    done.complete(crate::services::app_wire::level_page(
                        &mut services.borrow_mut(),
                        &query,
                    ));
                }
                ApiAsk::Apps(done) => {
                    done.complete(session_packages(services));
                }
            }
        }
        // A step that ran here may have moved what the services publish: a follow of a reading
        // reads again, rather than waiting for a pass that publishes nothing new.
        self.readings_moved(services.borrow().revision());
    }
}

/// What the person's own steps answered, by invocation, for a later look.
type Answered =
    std::collections::VecDeque<(tilo_actions::InvocationId, tilo_actions::InvocationUpdate)>;

/// How many answered session steps a connection remembers.
const ANSWERED_KEPT: usize = 256;

/// The device's one dispatch, as this session's person, over the shell's link to its daemon: what
/// every call a connection makes outside the session's own steps is decided by, as the caller
/// that made it.
pub(crate) type Dispatch = runtime_collab::ShellDispatch;

/// The broker as an admitted client's API: every call passes the check as the agent or person
/// and workspace the connection was admitted for, and the session's own actions are among what
/// the same broker publishes.
#[derive(Clone)]
pub(crate) struct Host {
    /// The session's broker, once it starts one. Without it (a session in a window of another
    /// desktop) the session's own services are all it offers.
    state: Option<Arc<Dispatch>>,
    /// What a connection asks the session on its pass: the one search, the records a package
    /// the session runs itself keeps, and the person's own steps on its actions.
    session: Arc<SessionServices>,
    /// What the person's own steps answered, by invocation, for a later look.
    answered: Arc<std::sync::Mutex<Answered>>,
    /// The session's own actions, when this session serves them: a desktop with no broker
    /// lists them itself.
    session_actions: Option<Arc<crate::session_actions::SessionActions>>,
}

impl Host {
    /// The API over `state` , with `session` beside it.
    pub(crate) fn new(state: Option<Arc<Dispatch>>, session: Arc<SessionServices>) -> Self {
        Self {
            state,
            session,
            answered: Arc::default(),
            session_actions: None,
        }
    }

    /// The same API, listing and answering the session's own actions from `actions` when this
    /// desktop runs no broker.
    pub(crate) fn with_session_actions(
        mut self,
        actions: Option<Arc<crate::session_actions::SessionActions>>,
    ) -> Self {
        self.session_actions = actions;
        self
    }

    /// The answer to `request` for `caller`: the session's own step on its loop, else the device's
    /// dispatch's, which decides it as the caller itself (the person at this device as the person
    /// the session's link was made for).
    fn invoke_within(
        &self,
        caller: &Caller,
        mut request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // Whether the call named the session's own provider itself, before a kept app's record is
        // addressed to it: a call that names it for an action its services answer is told where
        // the action stands (the refusal below).
        let named_own = request.target.provider == wire_provider();
        self.session.address_kept(&mut request);
        // An app of a workspace this device is not admitted to yet takes part in nothing there:
        // asked of it, an action would wait for an app that never answers. It is refused now, with
        // the reason, for the person and an agent alike.
        if let Some(reason) = self.session.awaited_reason(&request.target.provider) {
            return Pending::ready(Err(ActionCallError::Unavailable { reason }));
        }
        // This device's own sockets, and a desktop with no broker at all, reach the session's own
        // actions on the loop: the broker is the check for a caller on another's word, and the
        // person at this device is nobody's delegate.
        let own = request.target.provider == wire_provider();
        let person = caller.acting().is_person();
        // An action the session's services answer stands once, at the services' own provider on
        // the device's dispatch: a call that names the session's own provider for it is told where
        // it lives, not refused as an action that does not exist. A desktop with no dispatch has
        // no services' provider, so there the loop is where such a step is answered instead.
        if named_own
            && self.state.is_some()
            && self.placed(&request).is_none()
            && self.session.serves(&request.target.address.resource)
        {
            return Pending::ready(Err(ActionCallError::Refused {
                reason: format!(
                    "{}#{} is served by the session's services; ask it at the {} provider",
                    request.target.address.resource,
                    request.target.address.action,
                    crate::services::app_wire::SERVICES_PROVIDER,
                ),
            }));
        }
        // An agent works in one workspace: a shell window of another is not its to read or act on,
        // whatever it names it by.
        if !person
            && let Some(workspace) = caller.workspace()
            && self
                .session
                .window_elsewhere(request.target.address.resource.as_str(), workspace)
        {
            return Pending::ready(Err(ActionCallError::NotPermitted));
        }
        // Nor may it branch another workspace: what it would copy is not its to read.
        if !person
            && let Some(workspace) = caller.workspace()
            && self.session.branches_elsewhere(&request, workspace)
        {
            return Pending::ready(Err(ActionCallError::NotPermitted));
        }
        // What the session offers people alone (ending an agent's session) is no agent's step: it
        // is refused at once, saying why, never put to the person on a sheet that stands over the
        // shell until they answer it.
        if !person
            && own
            && self
                .placed(&request)
                .is_some_and(|placed| !placed.action.contract.reaches_agents())
        {
            return Pending::ready(Err(ActionCallError::Refused {
                reason: "this action is for people only; ask the person to run it".to_owned(),
            }));
        }
        // The session's own steps run on the loop, where the layout and the windows are. A step
        // its own API publishes nothing of is a host step's — the person's own tilolang line,
        // which runs in the session's program host — and goes to the broker, which starts it,
        // stops it when the person cancels, and answers when it ends.
        if person && ((own && self.placed(&request).is_some()) || self.state.is_none()) {
            return self.invoke_person_step(caller, request);
        }
        // An agent's read of the session's own actions needs no turn and no durably signed
        // admission: it changes nothing, and the catalogue already held it to the caller's
        // grants. Its change is the turn's, and the broker decides it (shell.md §8.1).
        if own && self.reads(&request) {
            return self.invoke_read_step(caller, request);
        }
        // An ask of a workspace this session is founding on its own service lands once the
        // workspace is the service's: the ask waits for the founding, as one of a workspace this
        // device joined waits for its enrollment, and is delivered then. It is never refused for a
        // workspace this device is making, and never dropped.
        if let Some(workspace) = tilo_actions::remote::provider_workspace(&request.target.provider)
            .or_else(|| app_provider_workspace(&request.target.provider))
            && self.session.founding_here(workspace)
        {
            return self.session.hold_founding(
                workspace.to_owned(),
                caller.clone(),
                request,
                self.state.clone(),
            );
        }
        match &self.state {
            Some(dispatch) => dispatch.invoke(caller, request),
            None => Pending::ready(Err(ActionCallError::Unavailable {
                reason: "this desktop's apps are not running here".to_owned(),
            })),
        }
    }

    /// The session's own step `request` names, as its services publish it.
    fn placed(&self, request: &InvokeRequest) -> Option<tilo_actions::api::PlacedAction> {
        self.session_actions
            .as_ref()?
            .offered()
            .into_iter()
            .find(|placed| placed.action.address == request.target.address)
    }

    /// Whether the step `request` names reads what it acts on, as the session's own services
    /// describes it. A read changes nothing, so it needs neither a turn nor a durable admission.
    fn reads(&self, request: &InvokeRequest) -> bool {
        self.placed(request)
            .is_some_and(|placed| placed.action.kind == tilo_actions::OperationKind::View)
    }

    /// An agent's read of the session's own actions: handed to the loop, which is where they
    /// run, as the person's own step is, and answered with what it read.
    fn invoke_read_step(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let Some(agent) = caller
            .acting()
            .member_id()
            .filter(|member| member.is_agent())
        else {
            return Pending::ready(Err(ActionCallError::NotPermitted));
        };
        let actor = agent.clone().into();
        self.invoke_step_at(actor, request, caller.turn())
    }

    /// The session's own actions as rows, as the kind of publisher its own services are, for a
    /// desktop that runs no broker.
    fn session_rows(&self) -> Vec<tilo_actions::remote::CatalogueRow> {
        let rows = match &self.session_actions {
            Some(actions) => actions.offered(),
            None => Vec::new(),
        };
        rows.into_iter()
            .map(|placed| {
                tilo_actions::remote::CatalogueRow::for_placed_action(
                    wire_provider(),
                    wire_provider(),
                    placed,
                )
            })
            .collect()
    }

    /// A person's own step: handed to the loop, which is where the session's own services are,
    /// and answered as the services answer an invocation.
    fn invoke_person_step(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let Some(person) = caller.acting().person_id() else {
            return Pending::ready(Err(ActionCallError::NotPermitted));
        };
        let actor = tilo_actions::MemberId::person(person).into();
        self.invoke_step_at(actor, request, caller.turn())
    }

    /// The session's own action `request` names, carried out on the loop's pass as `actor` (the
    /// person at this device, or an agent reading): where the layout and the windows are.
    fn invoke_step_at(
        &self,
        actor: tilo_actions::Actor,
        request: InvokeRequest,
        turn: Option<&tilo_action_policy::turn::Turn>,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let slot = request.argument.to_slot();
        let invocation = request.invocation;
        // The place the ask is in: the turn's conversation, when the step is an agent's; else the
        // place in front. A place the step opens stands beside it
        // (`docs/designs/app-language/one-app-model.md` §3).
        let beside = service_steps::turn_beside(turn);
        let serving = crate::platform::steps::serving(&request);
        let (done, ran) = tilo_actions::remote::pending();
        self.session.invoke_step(
            crate::platform::steps::Step {
                actor,
                address: request.target.address,
                slot,
                beside,
                serving,
                // Answered on the pass that carries it out: nothing of it waits to be stopped.
                stop: std::sync::Arc::default(),
                device: None,
            },
            done,
        );
        let answered = Arc::clone(&self.answered);
        ran.map(move |ran| {
            use tilo_actions::remote::ReceiptStatus;
            let status = match ran {
                Ok(Some(output)) => ReceiptStatus::Completed { output },
                Ok(None) => ReceiptStatus::Accepted,
                Err(error) => ReceiptStatus::Rejected { error },
            };
            // The connection reads its own step back by its invocation id, as it reads any
            // other action it took.
            if let Some(update) = crate::surfaces::outcome(invocation, &status) {
                let mut answered = answered.lock_recover();
                if answered.len() >= ANSWERED_KEPT {
                    answered.pop_front();
                }
                answered.push_back((invocation, update));
            }
            Ok(InvocationReceipt { invocation, status })
        })
    }
}

impl ActionProvider for Host {
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        // A catalogue is asked as a workspace: what it lists is decided by that workspace's
        // grants. One this session is founding on its own service answers nothing yet, so the ask
        // waits for the founding and is delivered then, as an ask of an action does — never
        // refused for a workspace this device is making.
        if let Some(workspace) = caller.workspace()
            && self.session.founding_here(workspace)
        {
            return self.session.hold_founding_catalogue(
                workspace.to_owned(),
                caller.clone(),
                query,
                self.state.clone(),
            );
        }
        // An agent works in one workspace: the shell's windows of another (each listed by the title
        // of what it shows) are not its to read or act on. The person's own catalogue is theirs.
        let confined = if caller.acting().is_person() {
            None
        } else {
            caller.workspace().map(str::to_owned)
        };
        if let Some(workspace) = confined {
            let session = Arc::clone(&self.session);
            let page = match &self.state {
                Some(dispatch) => dispatch.query(caller, query),
                None => Pending::ready(Ok(CataloguePage::from_rows(
                    String::new(),
                    self.session_rows(),
                    &query,
                ))),
            };
            return page.map(move |page| {
                page.map(|mut page| {
                    // A step for people alone stays listed: asking for it is refused, saying why.
                    page.rows.retain(|row| {
                        !session.window_elsewhere(&row.resource.id, &workspace)
                            && !session.window_elsewhere(&row.parent_resource, &workspace)
                    });
                    page
                })
            });
        }
        match &self.state {
            Some(dispatch) => dispatch.query(caller, query),
            // A desktop that runs no broker (a session in a window of another, a test with no
            // app wire) still publishes its own actions: they are read on the loop and
            // held here, so the services list them itself.
            None => Pending::ready(Ok(CataloguePage::from_rows(
                String::new(),
                self.session_rows(),
                &query,
            ))),
        }
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // The session's one search, answered on the loop's pass: the palette, text typed on the
        // canvas and an agent's `find` are the same search.
        if tilo_workspace_records::search::is_search(&request.target) {
            let session = Arc::clone(&self.session);
            let search = crate::search::SearchThrough::new(Arc::new(
                move |needle: String,
                      workspace: Option<String>,
                      done: crate::search::FoundSearch| {
                    session.find(needle, workspace, done);
                },
            ));
            return tilo_workspace_records::search::serve(&search, caller, &request);
        }
        // A person typing at a REPL is the person at this device: their own step is carried out on
        // the loop's pass, where the layout and the windows are, as their own input is. An agent's
        // step is the turn's, and the device's dispatch decides it exactly as it decides the
        // agent's app action in that turn. An admitted connection invokes as itself, and the
        // person's own steps on the session go to the loop wherever they come from
        // ([`Host::invoke_within`]).
        self.invoke_within(caller, request)
    }

    fn observe(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<InvocationState> {
        let ours = self
            .answered
            .lock_recover()
            .iter()
            .rev()
            .find(|(invocation, _)| invocation == id)
            .map(|(_, update)| InvocationState::new(*id, update.clone()));
        ours.or_else(|| {
            self.state
                .as_ref()
                .and_then(|dispatch| dispatch.observe(caller, id))
        })
    }

    fn next_change(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<Pending<()>> {
        self.state
            .as_ref()
            .and_then(|dispatch| dispatch.next_change(caller, id))
    }

    fn cancel(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        match &self.state {
            Some(dispatch) => dispatch.cancel(caller, id),
            None => Pending::ready(Err(ActionCallError::UnknownInvocation)),
        }
    }

    fn content_puts(&self) -> Option<Arc<dyn ContentPuts>> {
        self.state
            .as_ref()
            .and_then(tilo_actions::remote::ActionProvider::content_puts)
    }

    fn content_puts_for(
        &self,
        target: Option<&tilo_actions::remote::RemoteActionTarget>,
    ) -> Option<Arc<dyn ContentPuts>> {
        self.state
            .as_ref()
            .and_then(|dispatch| dispatch.content_puts_for(target))
    }

    /// What changed in the records of the workspace a connection works in, from this device's
    /// replica of them: what a watch of the whole workspace reads.
    fn change_feed(&self) -> Option<Arc<dyn tilo_actions::remote::ChangeFeed>> {
        Some(Arc::clone(&self.session.changes) as Arc<dyn tilo_actions::remote::ChangeFeed>)
    }

    /// The next write landing in this device's replica of any of its workspaces, which is what
    /// a watch of its records and of a resource's history reads. `None` for its roster: this
    /// host keeps none to say who is in the workspace, so a watch of presence holds until its
    /// own deadline.
    fn changed(
        &self,
        _caller: &Caller,
        scope: tilo_actions::remote::WatchScope,
    ) -> Option<tilo_actions::remote::Pending<Result<(), tilo_actions::remote::ActionCallError>>>
    {
        match scope {
            tilo_actions::remote::WatchScope::Records => {
                self.session.changes.watching().map(|landed| landed.map(Ok))
            }
            tilo_actions::remote::WatchScope::Here => None,
        }
    }

    /// The records a connection reads outside their apps: the workspace's own, as the broker
    /// decides them, and the records of packages this session runs itself (the shell), which its
    /// services keep: a program reads them by the app, as it reads Notes', with no case of its own.
    fn resource_reads(&self) -> Option<Arc<dyn tilo_actions::remote::ResourceReads>> {
        Some(Arc::new(self.service_records()))
    }
}

impl Host {
    fn service_records(&self) -> ServiceRecords {
        ServiceRecords {
            state: self.state.as_ref().map(Arc::downgrade),
            session: Arc::clone(&self.session),
        }
    }
}

/// The packages the session runs itself (the shell), each its compiled module: what a task's
/// programs read those records by, answered on the loop's pass, where the services are.
fn session_packages(
    services: &std::rc::Rc<std::cell::RefCell<tilo_service::Services>>,
) -> Vec<runtime_portal::process_link::App> {
    use runtime_portal::process_link::{App, Module};
    let services = services.borrow();
    services
        .apps()
        .iter()
        .filter_map(|app| services.module(app))
        .map(|wasm| {
            App::Module(Module {
                wasm: wasm.to_vec(),
                ids: String::new(),
                imports: Vec::new(),
                ..Module::default()
            })
        })
        .collect()
}

/// The provider the session's own actions are published under.
fn wire_provider() -> &'static str {
    tilo_actions::remote::session_actions::PROVIDER
}

/// The workspace an app's own provider names: `application:<workspace>:<app>…`, an app the shell
/// opened there, or `launch:<workspace>:<app>…`, one it would start there.
fn app_provider_workspace(provider: &str) -> Option<&str> {
    let rest = provider
        .strip_prefix("application:")
        .or_else(|| provider.strip_prefix("launch:"))?;
    let (workspace, _) = rest.split_once(':')?;
    (!workspace.is_empty()).then_some(workspace)
}

/// Whether a founding of `workspace` is under way on `view` now, for a provider naming it by id.
fn founding_of(view: &crate::workspace_view::WorkspaceView, workspace: &str) -> bool {
    tilo_desktop_model::WorkspaceId::parse(workspace).is_some_and(|id| view.is_founding(id))
}

/// Why nothing of `workspace` (its id) runs here yet: the shell holds it, but `view` says it has not been
/// admitted to it by its host ([`awaited_sentence`]). `None` once admitted, for a workspace the shell
/// does not hold, or one that is no workspace's id.
pub(crate) fn awaited_reason(
    view: &crate::workspace_view::WorkspaceView,
    handle: &DesktopHandle,
    workspace: &str,
) -> Option<String> {
    let id = tilo_desktop_model::WorkspaceId::parse(workspace)?;
    let host = view.awaited_host(id)?;
    let name = handle
        .read(|tree| {
            tree.workspaces
                .iter()
                .find(|held| held.id() == id)
                .map(|held| tilo_session_core::desktop::names::workspace(&held.name))
        })
        .unwrap_or_else(|| workspace.to_owned());
    Some(awaited_sentence(&name, &host))
}

/// What a person and an agent are told of an app's action in the workspace `name` , which this
/// device holds but `host` has not admitted it to yet.
pub(crate) fn awaited_sentence(name: &str, host: &str) -> String {
    let host = if host.is_empty() { "its host" } else { host };
    format!(
        "this device hasn't been admitted to {name} yet: {host}, the workspace's host, must be \
         reachable once to take it in"
    )
}

#[cfg(test)]
mod tests;
