//! The person's shell, as this device's daemon answers it on its dispatch
//! (`tilo_app_host::shell`): the desktop session of the person signed in on this
//! computer, which reaches their workspaces through the daemon and never on its own.
//!
//! - Who a shell is: the process the daemon started as the shell, holding the link it made for it
//!   (`Daemon::start_shell`); no other process, whatever account it runs as.
//! - Its documents: the daemon's own reads and writes of the workspaces it holds, each write
//!   sealed with the keys of the document's group this device reads and signed as the device.
//! - Its calls: every action it invokes reaches this device's one dispatch, as the person
//!   ([`PersonDispatch`]), the dispatch the person's own runs reach. Founding a workspace here and
//!   joining one by an invitation are the person's workspace list's actions; a change the person
//!   makes to a workspace's people and settings is written as this device's own, into the
//!   workspace this device keeps or its member copy; any other key access and membership action is
//!   answered where this device keeps the workspace, and asked of the device keeping it over
//!   tilo-actions/1 otherwise; the host's own operations are this device's workspace service's
//!   ([`Kept`]).
//! - How its workspaces stand: [`Standing`], read again whenever a workspace changes.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use collab_types::signer::DeviceSigner;
use runtime_collab::shell_dispatch;
use runtime_collab::wire::shell::{
    BRANCH, CREATE, DELETE, FIRST, JOIN, LIST, Listed, MEMBERSHIP, PLACE, Part, RENAME, SHOW,
    UNLIST, part as part_resource, resource,
};
use runtime_collab::wire::{Event, Receipt};
use serde_json::{Map, Value};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeArgument, InvokeRequest, MAX_REMOTE_WAIT, Pending, ReceiptStatus,
};
use tilo_actions::{ActionFailure, InvocationUpdate};
use tilo_app_host::services::{PublishedResources, Reading, ResourceWatch};
use tilo_app_host::shell::{
    AdmittedLaunch, ShellActions, ShellCaller, ShellDispatch, ShellLinks, ShellServices,
};
use tilo_desktop_model::WorkspaceId;
use tilo_server_protocol::servers::person_workspace_id;
use tilo_user_identity::DeviceCert;
use tilo_workspace_service::OwnError;
use tilo_workspace_service::device_documents::{ServiceDocuments, ServiceWrites};
use tilo_workspace_service::workspaces::Workspaces;
use tilo_workspace_service::workspaces::person_workspace;
use tilo_workspace_service::workspaces::standing;
use tokio::sync::{Notify, mpsc, oneshot};

use super::confined::refused;
use super::services::{PersonDispatch, RuntimeActionProvider};
use super::workspaces::ServiceWorkspaces;

/// What this device's dispatch answers its person's shell with, read again as `workspaces`
/// changes. Its calls reach `dispatching` once the daemon serves it.
/// What the shell is served beside its workspaces and links: the identity it takes its
/// connections for, its live links, and what it says of what it speaks.
pub(crate) struct Serving {
    pub identity: Arc<dyn Fn(tilo_socket::Stream) + Send + Sync>,
    pub live: Option<tilo_app_host::shell::LiveLinks>,
    pub vpn: Option<tilo_app_host::shell::DeviceVpnLinks>,
    pub speakers: Option<tilo_app_host::shell::SpeakersLinks>,
    pub speaking: Arc<dyn tilo_app_host::shell::ShellSpeaking>,
    /// The device's launcher, which decides and records the shell's launches.
    pub launcher: Arc<dyn tilo_app_host::shell::ShellLauncher>,
    /// The MCP sessions of the agents this device runs for its person, which the person's session
    /// asks for the steps it carries out that land in a workspace under an agent's key.
    pub agents: Arc<AgentSessions>,
}

/// The MCP sessions of the agents this device runs for its person, as the person's own session
/// asks them ([`tilo_app_host::shell::ShellAgentSessions`]): one session per agent and workspace,
/// kept while it is asked, because a step's upload begun in one request is finished by another.
///
/// The agent's key and the workspace's admission are the device's, so the call is made here; the
/// files the step reads are the person's, so the step runs in their session. The daemon installs
/// itself once it exists ([`Self::install`]).
#[derive(Default)]
pub(crate) struct AgentSessions {
    daemon: OnceLock<std::sync::Weak<super::services::Daemon>>,
    held: Held,
}

/// The agents' sessions kept while a step asks them, by workspace and agent.
type Held = Arc<tokio::sync::Mutex<HashMap<(String, String), AgentSession>>>;

/// One agent's session in one workspace.
type AgentSession = Arc<tilo_mcp::McpServer<super::services::RuntimeActionProvider>>;

impl AgentSessions {
    /// Answer the person's session's asks from `daemon` from now on.
    pub(crate) fn install(&self, daemon: std::sync::Weak<super::services::Daemon>) {
        let _ = self.daemon.set(daemon);
    }
}

impl tilo_app_host::shell::ShellAgentSessions for AgentSessions {
    fn exchange(
        &self,
        workspace: String,
        agent: String,
        request: String,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<String>, String>> + Send>>
    {
        let daemon = self.daemon.get().and_then(std::sync::Weak::upgrade);
        let held = Arc::clone(&self.held);
        Box::pin(async move {
            let daemon = daemon.ok_or("this device's daemon is stopping")?;
            let request: Value = serde_json::from_str(&request)
                .map_err(|error| format!("the session's request does not read: {error}"))?;
            let key = (workspace.clone(), agent.clone());
            let session = {
                let mut held = held.lock().await;
                if let Some(session) = held.get(&key) {
                    Arc::clone(session)
                } else {
                    let session = Arc::new(
                        daemon
                            .agent_session_in((&agent, &agent), &workspace, (None, None))
                            .map_err(|error| {
                                format!(
                                    "this device could not run {agent}'s session in \
                                     {workspace}: {error}"
                                )
                            })?,
                    );
                    held.insert(key, Arc::clone(&session));
                    session
                }
            };
            Ok(session
                .handle(request)
                .await
                .map(|answer| answer.to_string()))
        })
    }
}

pub(crate) fn services(
    workspaces: &Arc<ServiceWorkspaces>,
    links: &Arc<ShellLinks>,
    socket: std::path::PathBuf,
    dispatching: Arc<Dispatching>,
    published: Arc<dyn PublishedResources>,
    serving: Serving,
) -> ShellServices {
    let Serving {
        identity,
        live,
        vpn,
        speakers,
        speaking,
        launcher,
        agents,
    } = serving;
    let standing = Standing::new(
        workspaces.copies().clone(),
        workspaces.device_cert(),
        workspaces.signer(),
    );
    standing.follow();
    let copies = workspaces.copies().clone();
    let api = Arc::clone(&dispatching);
    let parts = Arc::clone(&dispatching);
    ShellServices {
        links: Arc::clone(links),
        socket,
        documents: Arc::new(ServiceDocuments::of(copies.clone())),
        writes: Arc::new(ServiceWrites::of(copies.clone())),
        document_writes: Arc::new({
            let copies = copies.clone();
            move || copies.document_writes()
        }),
        workspaces: copies,
        device_itself: Arc::clone(workspaces.device_itself()),
        live,
        vpn,
        speakers,
        speaking: Some(speaking),
        launcher: Some(launcher),
        actions: Arc::new(Actions {
            kept: Arc::new(Kept {
                workspaces: Arc::clone(workspaces),
                changed: standing.changed(),
            }),
            dispatching,
        }),
        standing,
        published: Some(published),
        identity: Some(identity),
        agent_sessions: Some(agents as Arc<dyn tilo_app_host::shell::ShellAgentSessions>),
        native_parts: Some(Arc::new(move |ticket, launch: &AdmittedLaunch, stream| {
            parts.native_part(ticket, launch, stream)
        })),
        api: Some(Arc::new(
            move |shell: &ShellCaller,
                  seat,
                  to: runtime_collab::wire::shell::HandedTo,
                  program: &runtime_collab::wire::shell::VouchedProgram,
                  run,
                  stream| {
                if to == runtime_collab::wire::shell::HandedTo::Agent {
                    api.agent(shell, seat, program, &run, stream)
                } else {
                    api.api(shell, seat, program, run, stream)
                }
            },
        )),
    }
}

/// The one dispatch the person's calls reach, once the daemon's broker serves it, and Tilo's API
/// their own programs reach, once the daemon serves that.
pub(crate) struct Dispatching {
    /// The one dispatch the person's own calls reach, filled as the part's broker serves it and
    /// let go of as the part ends: it reaches the broker back, which serves these shell services.
    person: std::sync::RwLock<Option<Arc<PersonRuns>>>,
    /// Moves as the person's dispatch starts or stops serving calls, and as a provider a shell
    /// serves is offered again: what a shell waits on instead of a clock of its own.
    moved: tokio::sync::watch::Sender<u64>,
    /// The person whose programs the API is served to, and the daemon that serves it.
    api: OnceLock<([u8; 32], std::sync::Weak<super::services::Daemon>)>,
    /// What serves an agent program's MCP connection as the person's agent for that program.
    agents: OnceLock<AgentPrograms>,
}

/// A provider can reach the broker that serves the shell. Keep these
/// runs with the person who admitted them, so forgetting the person also
/// releases those providers. An admission finishing late can only fill
/// its original person's cache.
struct PersonRuns {
    dispatch: PersonDispatch,
    /// Unpressed calls in a workspace share one current enrollment.
    by_workspace: Mutex<HashMap<String, Arc<RuntimeActionProvider>>>,
    /// Agents are admitted independently of their person's own run.
    agents: Arc<AgentRuns>,
    /// The API each run of a program a seat handed over is served: one for all the connections
    /// of that run, so what a program session keeps (a REPL's `let`s) lasts from one call to the
    /// next, and never for another run, which the person's yes did not cover. Kept with the
    /// pidfd of the run it is for, and gone once the run ends.
    programs: Arc<Mutex<ProgramRuns>>,
}

/// The API served to each run of a program a seat handed over, with the run it is for.
type ProgramRuns = HashMap<ProgramRun, (tilo_socket::peer::Pinned, Arc<tilo_api::direct::Direct>)>;

impl Default for Dispatching {
    fn default() -> Self {
        Self {
            person: std::sync::RwLock::default(),
            moved: tokio::sync::watch::channel(0).0,
            api: OnceLock::default(),
            agents: OnceLock::default(),
        }
    }
}

/// One run of a program a seat handed over: the seat, the process's pid, and what it runs, since a
/// process that runs another executable in its place is another program. A pid is reused: what
/// is kept for it ([`ProgramRuns`]) is that run's only while the pidfd kept with it says it runs.
type ProgramRun = (u64, u32, String);

/// What serves `stream`, an MCP connection of the agent program `program` names that the shell
/// of a seat handed over, as the person's agent for it.
pub(crate) type AgentPrograms = Arc<
    dyn Fn(
            u64,
            &runtime_collab::wire::shell::VouchedProgram,
            tilo_socket::Stream,
        ) -> Result<(), String>
        + Send
        + Sync,
>;

impl Dispatching {
    /// The person's calls reach `person` from now on.
    pub(crate) fn serve(&self, person: PersonDispatch) {
        let running = Arc::new(PersonRuns {
            dispatch: person,
            by_workspace: Mutex::default(),
            agents: Arc::default(),
            programs: Arc::default(),
        });
        let previous = self
            .person
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(running);
        drop(previous);
        self.moved();
    }

    fn current(&self) -> Option<Arc<PersonRuns>> {
        self.person
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Let go of the person's dispatch, as the part that served it ends: it reaches the part's
    /// app broker back, so the broker outlives the part while the dispatch is kept.
    pub(crate) fn forget_person(&self) {
        let previous = self
            .person
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        drop(previous);
        self.moved();
    }

    /// The dispatch moved: it serves calls now, serves none any more, or a provider a shell serves
    /// was offered again.
    pub(crate) fn moved(&self) {
        self.moved
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    /// The dispatch's counter now, or once it differs from `after`, waiting at most `wait_ms`:
    /// what [`crate::device::shell::Actions::dispatch_state`] answers.
    pub(crate) fn state(&self, after: Option<u64>, wait_ms: u32) -> Pending<u64> {
        let mut seen = self.moved.subscribe();
        let now = *seen.borrow_and_update();
        if after.is_none_or(|after| after != now) {
            return Pending::ready(now);
        }
        let (done, state) = tilo_actions::remote::pending();
        let held = std::time::Duration::from_millis(u64::from(wait_ms)).min(MAX_REMOTE_WAIT);
        tokio::spawn(async move {
            let _ = tilo_failure::ignored!(
                "the wait's bound passed without a move, and the counter is read as it stands",
                tokio::time::timeout(held, seen.changed()).await
            );
            done.complete(*seen.borrow());
        });
        state
    }

    /// The connections the shell of `person` takes for their programs are served by `daemon`
    /// from now on.
    pub(crate) fn serve_api(
        &self,
        person: [u8; 32],
        daemon: std::sync::Weak<super::services::Daemon>,
    ) {
        let _ = self.api.set((person, daemon));
    }

    /// The MCP connections the person's shell takes for their agent programs are served by
    /// `agents` from now on.
    pub(crate) fn serve_agents(&self, agents: AgentPrograms) {
        let _ = self.agents.set(agents);
    }

    /// Serve `stream`, an MCP connection `program` made at the agent socket of `shell`'s person,
    /// as their agent for that program: only the shell of the person the API is served to hands
    /// one over, for a program the person said yes to at `seat`, which its calls come from.
    fn agent(
        &self,
        shell: &ShellCaller,
        seat: u64,
        program: &runtime_collab::wire::shell::VouchedProgram,
        run: &tilo_socket::peer::Pinned,
        stream: tilo_socket::Stream,
    ) -> Result<(), String> {
        let (person, _) = self
            .api
            .get()
            .ok_or("this device serves no agent of its person's yet")?;
        if shell.person != *person {
            return Err("this device serves its own person's agents only".to_owned());
        }
        vouched_run(seat, &stream, run)?;
        let agents = self
            .agents
            .get()
            .ok_or("this device serves no agent of its person's yet")?;
        agents(seat, program, stream)
    }

    /// Serve `stream`, the link a launcher of `launch` made for the package's native part, as that
    /// package in the launch's workspace: what it changes, it changes through the package's own
    /// actions, decided with the package's grants alone.
    fn native_part(
        &self,
        ticket: u64,
        launch: &AdmittedLaunch,
        stream: tilo_socket::Stream,
    ) -> Result<(), String> {
        let (_, daemon) = self
            .api
            .get()
            .ok_or("this device serves no native part yet")?;
        let daemon = daemon
            .upgrade()
            .ok_or("this computer's daemon is stopping")?;
        if launch.app == tilo_app_id::apps::BROWSER && !launch.windowless {
            return super::vault_release::serve_page_window(&daemon, ticket, launch, stream)
                .map_err(|error| format!("Browser could not connect to Passwords: {error}"));
        }
        crate::daemon::serve_native_part(&daemon, Some(launch), stream)
            .map_err(|error| format!("a native part's link cannot be served: {error}"))
    }

    /// Serve `stream`, a connection `program` made at the API socket of `shell`'s person, on the
    /// daemon's runtime: only the shell of the person the API is served to hands one over, and
    /// only for a program the person said yes to at `seat`, which its calls come from.
    fn api(
        &self,
        shell: &ShellCaller,
        seat: u64,
        program: &runtime_collab::wire::shell::VouchedProgram,
        run: tilo_socket::peer::Pinned,
        stream: tilo_socket::Stream,
    ) -> Result<(), String> {
        let (person, daemon) = self
            .api
            .get()
            .ok_or("this device's API for its person's programs is not up yet")?;
        if shell.person != *person {
            return Err("this device serves its API to its own person's programs only".to_owned());
        }
        let daemon = daemon
            .upgrade()
            .ok_or("this computer's daemon is stopping")?;
        // The run is the process the shell vouched for by the pidfd it handed over, which is the
        // one at the other end of the connection, and the seat's person's.
        vouched_run(seat, &stream, &run)?;
        let pid = run.pid();
        let key = (seat, pid, program.exe.display().to_string());
        let runtime = tilo_rt::part().handle();
        let running = self
            .current()
            .ok_or("this device's dispatch is not up yet")?;
        let mut programs = running
            .programs
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let api = if let Some(api) = kept(&mut programs, &key) {
            api
        } else {
            // The program's identity: the path it runs and the SHA-256 of the bytes there, as
            // the kernel names them to this daemon, or as the shell read them where the person's
            // processes are hidden from it. The image only bounds the program by the grants its
            // person gave it, never past what their session may do itself.
            let image = super::local::image_of(pid).or_else(|| program.image.clone());
            let api = super::api_lane::handed_program(&daemon, seat, &key.2, image)?;
            programs.insert(key.clone(), (run.clone(), Arc::clone(&api)));
            forget_when_ended(Arc::downgrade(&running.programs), key, run);
            api
        };
        drop(programs);
        let stream = {
            let _inside = runtime.enter();
            tilo_socket::tokio::from_std(stream)
                .map_err(|error| format!("a program's API connection cannot be served: {error}"))?
        };
        tracing::debug!(program = %program.exe.display(), "serving a program the person said yes to");
        runtime.spawn(async move { api.serve_admitted(stream).await });
        Ok(())
    }
}

/// Whether `run`, the process the shell of `seat` vouched for by the pidfd it handed over, is
/// the program at the other end of `stream`, still running, and the seat's own person's: the
/// account the kernel named for the connection is the seat's. A shell vouches for its own
/// person's processes alone, and a pidfd tells the run from any later process at its pid, which
/// the daemon need not see to tell: a pidfd whose process ended is a run that has ended.
#[cfg(unix)]
fn vouched_run(
    seat: u64,
    stream: &tilo_socket::Stream,
    run: &tilo_socket::peer::Pinned,
) -> Result<(), String> {
    const ENDED: &str = "the program behind an API connection has ended";
    if !run.alive() {
        return Err(ENDED.to_owned());
    }
    let peer = peer_facts::facts(stream)
        .map_err(|error| format!("the program behind an API connection is unknown: {error}"))?;
    if peer.uid != crate::seats::seat_uid(seat) {
        return Err("a shell vouches for its own person's programs only".to_owned());
    }
    let connected = tilo_socket::peer::Pinned::of(stream)
        .map_err(|error| format!("the program behind an API connection is unknown: {error}"))?;
    if connected.pid() != run.pid() {
        return Err("the connection is not the program the shell vouched for".to_owned());
    }
    // Both still running, the one pid is one process: a pid is reused only once its process is
    // gone.
    if !run.alive() || !connected.alive() {
        return Err(ENDED.to_owned());
    }
    Ok(())
}

/// Only a Unix shell hands over a program's process.
#[cfg(not(unix))]
fn vouched_run(
    _: u64,
    _: &tilo_socket::Stream,
    _: &tilo_socket::peer::Pinned,
) -> Result<(), String> {
    Err("a program's process is handed over on Linux alone".to_owned())
}

/// What `programs` keeps for the run `key` names, while the run it was kept for goes on: a
/// later process at the same pid is another run, and what was kept for the ended one is let go.
fn kept<T: Clone>(
    programs: &mut HashMap<ProgramRun, (tilo_socket::peer::Pinned, T)>,
    key: &ProgramRun,
) -> Option<T> {
    match programs.get(key) {
        Some((run, kept)) if run.alive() => Some(kept.clone()),
        Some(_) => {
            programs.remove(key);
            None
        }
        None => None,
    }
}

/// Forget the API served to the run `key` names once `run`, the process it is, ends: on a thread
/// of its own, blocked on the process's pidfd, so the daemon stops whether or not it has ended.
#[cfg(target_os = "linux")]
fn forget_when_ended(
    programs: std::sync::Weak<Mutex<ProgramRuns>>,
    key: ProgramRun,
    run: tilo_socket::peer::Pinned,
) {
    let watched = std::thread::Builder::new()
        .name("tilo-api-program".into())
        .spawn(move || {
            let pidfd = run.pidfd();
            let mut ended = [rustix::event::PollFd::new(
                &pidfd,
                rustix::event::PollFlags::IN,
            )];
            // A pidfd reads once its process ended; an interrupted wait looks again.
            while !matches!(rustix::event::poll(&mut ended, None), Ok(1..)) {}
            // A later run at the same key is not this one, and is kept on.
            if let Some(programs) = programs.upgrade() {
                kept(
                    &mut programs.lock().unwrap_or_else(PoisonError::into_inner),
                    &key,
                );
            }
        });
    if let Err(error) = watched {
        tracing::error!(%error, "the end of a program served the API cannot be watched");
    }
}

/// Elsewhere a run's API is let go when a later run at its key asks ([`kept`]).
#[cfg(not(target_os = "linux"))]
fn forget_when_ended(
    _: std::sync::Weak<Mutex<ProgramRuns>>,
    _: ProgramRun,
    _: tilo_socket::peer::Pinned,
) {
}

/// What a shell's calls reach.
struct Actions {
    kept: Arc<Kept>,
    dispatching: Arc<Dispatching>,
}

/// The runs of the agents the person admitted on their shell, by workspace and agent as the
/// shell names it ([`PersonDispatch::agent_provider`]).
type AgentRuns = Mutex<HashMap<String, Arc<dyn ActionProvider + Send + Sync>>>;

impl PersonRuns {
    /// A member copy can be enrolled again while the shell stays open. The workspace
    /// closes the old execution then. Discard it before the next request so the
    /// ordinary admission path checks the person and the new enrollment afresh.
    /// Keep explicit withdrawals as refusals. Never replay a call or revive its run.
    fn cached(&self, workspace: &str) -> Option<Arc<RuntimeActionProvider>> {
        let mut runs = self
            .by_workspace
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let run = runs.get(workspace)?;
        let admission = run.admission()?;
        let caller = admission.caller();
        if caller.execution_is_live()
            || caller
                .execution_lease()
                .is_some_and(|lease| lease.ended_because().is_some())
        {
            return Some(Arc::clone(run));
        }
        let ended = runs.remove(workspace);
        drop(runs);
        drop(ended);
        None
    }
}

impl ShellActions for Actions {
    fn dispatch(
        &self,
        caller: &ShellCaller,
        workspace: Option<String>,
        pressed: Option<runtime_collab::wire::shell::ShellPress>,
    ) -> ShellDispatch {
        let kept = Arc::clone(&self.kept);
        let shell = *caller;
        let Some(workspace) = workspace else {
            let cert = kept.workspaces.device_cert();
            let person = Caller::authenticated(cert.user_public_key, cert.device_public_key);
            return Box::pin(std::future::ready(Ok((
                Arc::new(Shell {
                    kept,
                    caller: shell,
                    workspace: None,
                    agents: None,
                }) as Arc<dyn ActionProvider + Send + Sync>,
                person,
            ))));
        };
        // A device placed for records of one workspace admits nothing itself: its session's calls
        // there, its `settings#set` among them, go to the workspace's host over the link this
        // device dialled, which decides each as this placed device.
        if kept.workspaces.confined().is_some() {
            let cert = kept.workspaces.device_cert();
            let device = Caller::visitor(cert.device_public_key).in_workspace(workspace.clone());
            return Box::pin(std::future::ready(
                super::confined::forwarded(&kept.workspaces, Some(&workspace)).map(|host| {
                    (
                        Arc::new(Shell {
                            kept,
                            caller: shell,
                            workspace: Some(host),
                            agents: None,
                        }) as Arc<dyn ActionProvider + Send + Sync>,
                        device,
                    )
                }),
            ));
        }
        let Some(running) = self.dispatching.current() else {
            return Box::pin(std::future::ready(Err(
                "this device's dispatch is not up yet".to_owned(),
            )));
        };
        if shell.person != kept.workspaces.device_cert().user_public_key {
            return Box::pin(std::future::ready(Err(
                "this device acts for its own person only".to_owned(),
            )));
        }
        // A press names a window of its own, which the cached dispatch does not: only a call
        // nobody pressed shares the workspace's one.
        let keep = pressed.is_none();
        let caller = running.dispatch.caller(&workspace);
        let agents = AgentsHere {
            person: running.dispatch.clone(),
            workspace: workspace.clone(),
            runs: Arc::clone(&running.agents),
        };
        if keep && let Some(dispatch) = running.cached(&workspace) {
            return Box::pin(std::future::ready(Ok((
                Arc::new(Shell {
                    kept,
                    caller: shell,
                    workspace: Some(dispatch),
                    agents: Some(agents),
                }) as Arc<dyn ActionProvider + Send + Sync>,
                caller,
            ))));
        }
        // Admitting this workspace's dispatch waits on the device's workspaces, and so does a
        // call that arrives as a login enters one. It runs on a thread of its own: this is the
        // one thread every shell's calls are served on, and an admission that waits must not
        // hold up the calls beside it, a launch's among them.
        let person = running.dispatch.clone();
        Box::pin(async move {
            let asked = workspace.clone();
            let admitted =
                tokio::task::spawn_blocking(move || person.provider_pressed(&asked, pressed))
                    .await
                    .map_err(|error| format!("the dispatch's admission stopped: {error}"))?
                    .map(Arc::new)
                    .map_err(|error| error.to_string())?;
            if keep {
                running
                    .by_workspace
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(workspace.clone(), Arc::clone(&admitted));
            }
            Ok((
                Arc::new(Shell {
                    kept,
                    caller: shell,
                    workspace: Some(admitted),
                    agents: Some(agents),
                }) as Arc<dyn ActionProvider + Send + Sync>,
                caller,
            ))
        })
    }

    fn dispatch_state(&self, after: Option<u64>, wait_ms: u32) -> Pending<u64> {
        self.dispatching.state(after, wait_ms)
    }

    fn moved(&self) {
        self.dispatching.moved();
    }
}

/// A shell's calls: those of the person's workspace list, a workspace's key access and
/// membership and the host's own operations answered where they are decided ([`Kept`]), and every
/// other one by the person's dispatch in the workspace it names.
struct Shell {
    kept: Arc<Kept>,
    caller: ShellCaller,
    workspace: Option<Arc<dyn ActionProvider + Send + Sync>>,
    /// Where the calls the shell makes for an agent its person admitted go, in the workspace
    /// it names.
    agents: Option<AgentsHere>,
}

/// The runs of the person's agents in the one workspace a shell's call names.
struct AgentsHere {
    person: PersonDispatch,
    workspace: String,
    runs: Arc<AgentRuns>,
}

impl AgentsHere {
    /// The run `agent` calls in, admitted the first time it calls here.
    fn run_of(
        &self,
        agent: &Caller,
    ) -> Result<Arc<dyn ActionProvider + Send + Sync>, ActionCallError> {
        let key = format!("{}\n{:?}", self.workspace, agent.kept());
        if let Some(run) = self
            .runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return Ok(Arc::clone(run));
        }
        let run: Arc<dyn ActionProvider + Send + Sync> = Arc::new(
            self.person
                .agent_provider(&self.workspace, agent)
                .map_err(|error| ActionCallError::Refused {
                    reason: error.to_string(),
                })?,
        );
        self.runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, Arc::clone(&run));
        Ok(run)
    }
}

impl Shell {
    fn in_workspace(&self) -> Result<&Arc<dyn ActionProvider + Send + Sync>, ActionCallError> {
        self.workspace
            .as_ref()
            .ok_or_else(|| ActionCallError::Refused {
                reason: "the shell calls that in a workspace, and named none".into(),
            })
    }

    /// Whether the shell names `caller` as an agent its person admitted: such a caller's calls
    /// are its own, and reach the run its grant decides, never what this device answers for its
    /// person.
    fn names_an_agent(&self, caller: &Caller) -> bool {
        self.agents.is_some() && caller.acting().is_agent() && caller.is_session_delegated()
    }

    /// Whether this device answers `request` itself for `caller`: its workspaces' governance,
    /// the host's own operations and the person's workspace list are the person's own answers to
    /// their calls and to an app's acting for them. An agent the person admitted on their shell
    /// is never the device, whatever its grant: its call reaches its own run.
    fn answers_itself(&self, caller: &Caller, request: &InvokeRequest) -> bool {
        kept_here(request) && !self.names_an_agent(caller)
    }

    /// Whether `request` is an agent's call to `workspace`'s governance, which the agent's own
    /// grant decides: the device's own answers are the person's, and the host's own operations
    /// are refused to an agent whole ([`Self::dispatch_for`]).
    fn agent_answers_kept_here(&self, caller: &Caller, request: &InvokeRequest) -> bool {
        kept_here(request)
            && request.target.provider.as_str()
                != tilo_server_protocol::workspaces::HOST_ACTIONS_PROVIDER
            && self.names_an_agent(caller)
    }

    /// The dispatch `caller`'s calls reach: an agent the person admitted on their shell calls in
    /// a run of its own, delegated by them; the person, and an app acting for them, in theirs.
    fn reaching(
        &self,
        caller: &Caller,
    ) -> Result<Arc<dyn ActionProvider + Send + Sync>, ActionCallError> {
        match &self.agents {
            Some(agents) if self.names_an_agent(caller) => agents.run_of(caller),
            _ => self.in_workspace().map(Arc::clone),
        }
    }

    /// The dispatch `caller`'s `request` reaches, where this device does not answer it: an agent
    /// the person admitted on their shell reaches the run its grant decides, and the host's own
    /// operations — this device's own for its person, asked as it — are none of an agent's.
    fn dispatch_for(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<Arc<dyn ActionProvider + Send + Sync>, ActionCallError> {
        let hosts_own = request.target.provider.as_str()
            == tilo_server_protocol::workspaces::HOST_ACTIONS_PROVIDER;
        if hosts_own && self.names_an_agent(caller) {
            return Err(ActionCallError::NotPermitted);
        }
        self.reaching(caller)
    }
}

/// Whether `request` is the person's workspace list's, a workspace's key access and membership,
/// or the host's own: what this device answers where it is decided ([`ask`]).
fn kept_here(request: &InvokeRequest) -> bool {
    request.target.provider == tilo_server_protocol::workspaces::HOST_ACTIONS_PROVIDER
        || tilo_actions::remote::workspace_governance_operation(&request.target.address).is_some()
}

impl ActionProvider for Shell {
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        let dispatch = match self.reaching(caller) {
            Ok(dispatch) => dispatch,
            Err(refused) => return Pending::ready(Err(refused)),
        };
        if self.kept.workspaces.confined().is_none() || !query.cursor.is_empty() {
            return dispatch.query(caller, query);
        }
        // A device placed for records sends its own settings actions to its host, which keeps
        // them where its certificate says: they lead what the host lists of what this device may
        // call there, so `tilo do settings#set` finds them as on any device.
        let own = super::ticket::settings_catalogue(&query);
        dispatch.query(caller, query).map(move |answered| {
            answered.map(|mut page| {
                let mut rows = own.rows;
                rows.append(&mut page.rows);
                page.rows = rows;
                page
            })
        })
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // The device's one search, answered from its index: the person's search spans every
        // workspace they see.
        if tilo_workspace_records::search::is_search(&request.target) {
            let Some(search) = self.kept.workspaces.search() else {
                return Pending::ready(Err(ActionCallError::Unavailable {
                    reason: "this device holds no records to search".into(),
                }));
            };
            return tilo_workspace_records::search::serve(&*search, caller, &request);
        }
        if self.answers_itself(caller, &request) {
            return self.kept.invoke(self.caller, request);
        }
        let by_its_grant = self.agent_answers_kept_here(caller, &request);
        match self.dispatch_for(caller, &request) {
            Ok(dispatch) if by_its_grant => {
                let answer = dispatch.invoke(caller, request);
                answer.map(|answer| match answer {
                    // The workspace publishes this operation and does not let this agent
                    // invoke it: its grant does not cover it, and what it may not do is not
                    // an action nobody knows.
                    Err(ActionCallError::UnknownAction) => Err(ActionCallError::NotPermitted),
                    answer => answer,
                })
            }
            Ok(dispatch) => dispatch.invoke(caller, request),
            Err(refused) => Pending::ready(Err(refused)),
        }
    }

    fn observe(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<InvocationState> {
        self.reaching(caller).ok()?.observe(caller, id)
    }

    fn next_change(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<Pending<()>> {
        self.reaching(caller).ok()?.next_change(caller, id)
    }

    fn cancel(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        match self.reaching(caller) {
            Ok(dispatch) => dispatch.cancel(caller, id),
            Err(refused) => Pending::ready(Err(refused)),
        }
    }

    /// What this device says of the actions a window shows, decided in the workspace the shell's
    /// call names: the same dispatch the person's calls reach.
    fn shown_actions(
        &self,
        caller: &Caller,
        ask: tilo_actions::shown::ShownAsk,
    ) -> Pending<Result<Vec<tilo_actions::shown::ActionDecision>, ActionCallError>> {
        match self.reaching(caller) {
            Ok(dispatch) => dispatch.shown_actions(caller, ask),
            Err(refused) => Pending::ready(Err(refused)),
        }
    }

    fn run(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        admitted: tilo_actions::remote::Admitted,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if self.answers_itself(caller, &request) {
            // The device answers this one itself: it starts nothing that outlives the answer.
            return self.kept.invoke(self.caller, request);
        }
        let by_its_grant = self.agent_answers_kept_here(caller, &request);
        match self.dispatch_for(caller, &request) {
            Ok(dispatch) if by_its_grant => {
                let answer = dispatch.run(caller, request, admitted);
                answer.map(|answer| match answer {
                    Err(ActionCallError::UnknownAction) => Err(ActionCallError::NotPermitted),
                    answer => answer,
                })
            }
            Ok(dispatch) => dispatch.run(caller, request, admitted),
            Err(refused) => Pending::ready(Err(refused)),
        }
    }

    fn asks_first(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        admitted: &tilo_actions::remote::Admitted,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        if self.answers_itself(caller, request) {
            return None;
        }
        self.dispatch_for(caller, request)
            .ok()
            .and_then(|dispatch| dispatch.asks_first(caller, request, admitted))
    }

    fn watch(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<tilo_actions::remote::LiveView, String> {
        if self.answers_itself(caller, request) {
            return Err("what this device answers itself has no live result".to_owned());
        }
        match self.dispatch_for(caller, request) {
            Ok(dispatch) => dispatch.watch(caller, request),
            Err(refused) => Err(refused.to_string()),
        }
    }
}

/// What this device answers of a shell's calls itself: its workspace service, and the devices
/// keeping the workspaces it holds as a member, over tilo-actions/1.
struct Kept {
    workspaces: Arc<ServiceWorkspaces>,
    /// Told once an ask settled, so the workspaces' standing is read again.
    changed: Arc<Notify>,
}

impl Kept {
    /// `request` asked for `shell`, answered once it settled.
    fn invoke(
        &self,
        shell: ShellCaller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let (done, receipt) = tilo_actions::remote::pending();
        let workspaces = Arc::clone(&self.workspaces);
        let changed = Arc::clone(&self.changed);
        let invocation = request.invocation;
        tilo_rt::part().spawn(async move {
            let answer = Box::pin(ask(&workspaces, shell, request)).await;
            changed.notify_one();
            let status = match answer {
                Ok(value) => ReceiptStatus::Completed {
                    output: tilo_actions::ActionOutput {
                        value: Some(value),
                        ..tilo_actions::ActionOutput::default()
                    },
                },
                // The failure as it was made, code and words: a join's carries the join's code.
                Err(error) => ReceiptStatus::Failed { error },
            };
            done.complete(Ok(InvocationReceipt { invocation, status }));
        });
        receipt
    }
}

/// `request` asked as this device for `caller`, answered where it is decided: its value, or
/// its failure as it was made, by its code and in its words.
async fn ask(
    workspaces: &ServiceWorkspaces,
    caller: ShellCaller,
    request: InvokeRequest,
) -> Result<Value, ActionFailure> {
    let refusal = |message: &str| refused(message.to_owned());
    let cert = workspaces.device_cert().clone();
    if caller.person != cert.user_public_key {
        return Err(refusal("this device acts for its own person only"));
    }
    let address = &request.target.address;
    if request.target.provider == tilo_server_protocol::workspaces::HOST_ACTIONS_PROVIDER {
        let arguments = named(request.argument).map_err(refused)?;
        // The person's workspace list: founding one here, and joining one.
        if address.resource == LIST {
            return Box::pin(listed(workspaces, &address.action, &arguments)).await;
        }
        // The host's own operations are this device's workspace service's: a refusal keeps
        // its own code.
        return workspaces
            .service()
            .ask_own(&cert, &address.action, arguments)
            .await
            .map_err(|error| match &error {
                OwnError::Refused(why) => ActionFailure {
                    code: why.code().to_owned(),
                    ..refused(error.to_string())
                },
                OwnError::Failed(_) | OwnError::Declined => refused(error.to_string()),
            });
    }
    let workspace = tilo_actions::remote::workspace_governance_operation(address)
        .map(|(workspace, _)| workspace.to_owned())
        .ok_or_else(|| {
            refusal(
                "the shell asks a workspace's key access and membership or the host, and nothing \
                 else",
            )
        })?;
    let id = WorkspaceId::parse(&workspace).ok_or_else(|| refusal("that is not a workspace"))?;
    // A change to the workspace's people and settings is this device's own, signed with its key:
    // the workspace's admission decides it as any member's.
    if address.action == MEMBERSHIP {
        let command = named(request.argument)
            .map_err(refused)?
            .remove("command")
            .ok_or_else(|| refusal("a change to a workspace's people names its `command`"))?;
        let command = serde_json::from_value(command)
            .map_err(|error| refusal(&format!("the change does not read: {error}")))?;
        workspaces
            .copies()
            .commit_own_change(&workspace, command, None)
            .await
            .map_err(refused)?;
        return Ok(Value::Null);
    }
    // A workspace this device keeps answers here, as it answers every member's device.
    if workspaces.copies().administers_workspace(&workspace).await {
        let as_device = Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace);
        let provider = workspaces.copies().device_actions();
        let receipt: InvocationReceipt = provider
            .invoke(&as_device, request)
            .await
            .ok_or_else(|| refusal("the workspace dropped the request"))?
            .map_err(|error| shell_dispatch::refused(&error))?;
        return match receipt.status {
            ReceiptStatus::Accepted => {
                follow(provider.as_ref(), &as_device, &receipt.invocation).await
            }
            status => shell_dispatch::settled(status).map(answered),
        };
    }
    // Kept elsewhere: asked of the device keeping it, at the address that device signed.
    let peer = workspaces
        .peer(id)
        .ok_or_else(|| refusal("this device does not hold the workspace"))?;
    let (_, addr) = standing::keeping_device_elsewhere(&peer, &cert.device_public_key)
        .ok_or_else(|| refusal("this device reaches no device keeping the workspace"))?;
    let (actions, endpoint, _) = workspaces
        .turn_action_service()
        .ok_or_else(|| refusal("this device runs no action service"))?;
    let followed = Arc::new(actions.remote(&endpoint, &addr, &workspace))
        .invoke_until_settled(request, tilo_peer_state::actions::FOLLOW_DEADLINE)
        .await;
    match followed {
        Some(Ok(update)) => shell_dispatch::finished(update).map(answered),
        Some(Err(error)) => Err(shell_dispatch::refused(&error)),
        None => Err(refusal(
            "the workspace's keeping device dropped the request",
        )),
    }
}

/// The value an action that finished answered.
fn answered(output: tilo_actions::ActionOutput) -> Value {
    output.value.unwrap_or_default()
}

/// Why a list action wrote nothing: this device keeps no copy of the person's own workspace, or
/// is not the one that writes it.
fn not_the_lists_writer() -> String {
    "this device does not write the person's workspace list".to_owned()
}

/// The named arguments `argument` carries.
fn named(argument: InvokeArgument) -> Result<Map<String, Value>, String> {
    match argument {
        InvokeArgument::Json(arguments) => Ok(arguments),
        InvokeArgument::None => Ok(Map::new()),
        InvokeArgument::Text(_) => Err("the device's actions take named arguments".to_owned()),
    }
}

/// The person's workspace list's `action` with `arguments`: [`JOIN`] joins the workspace an
/// invitation is to, or one through its open entry, and every other action is [`changed`]'s.
/// Answers the workspace the action made, when it makes one, or how it failed: a join that gave
/// no workspace fails with the join's own code ([`tilo_workspace_join::join_code`]) and its
/// words, the code saying whether the workspace refused or this computer failed.
pub(super) async fn listed(
    workspaces: &ServiceWorkspaces,
    action: &str,
    arguments: &Map<String, Value>,
) -> Result<Value, ActionFailure> {
    if action != JOIN {
        return Box::pin(changed(workspaces, action, arguments))
            .await
            .map_err(refused);
    }
    let text = |name: &str| {
        arguments
            .get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("`{action}` names its `{name}`"))
    };
    // A workspace whose entry is open is joined through it, as its directory publishes its
    // host: this device signs its own admission. Any other is joined by its invitation.
    let joined = if arguments.contains_key("workspace") {
        let workspace =
            tilo_server_protocol::WorkspaceId::parse(text("workspace").map_err(refused)?)
                .ok_or_else(|| refused("that is not a workspace".to_owned()))?;
        let host = arguments
            .get("host")
            .cloned()
            .ok_or_else(|| refused(format!("`{action}` names its `host`")))?;
        let host: tilo_server_protocol::web::PageHost =
            serde_json::from_value(host).map_err(|error| {
                refused(format!(
                    "`host` is not a host as a directory publishes one: {error}"
                ))
            })?;
        Box::pin(workspaces.copies().join_entry(
            workspace,
            &host,
            super::services::person_name().as_deref(),
        ))
        .await
    } else {
        Box::pin(workspaces.copies().join_member_as(
            text("invite").map_err(refused)?,
            super::services::person_name().as_deref(),
        ))
        .await
    };
    joined
        .map(|workspace| Value::String(workspace.to_string()))
        .map_err(ActionFailure::from)
}

/// The person's workspace list's `action` with `arguments`, but for a join: [`CREATE`] founds a
/// workspace where the person's are founded ([`super::founding_create::found`]), [`BRANCH`]
/// copies one of the person's own into a new one, and [`DELETE`] deletes one where this device
/// keeps it. Answers the workspace the action made, when it makes one.
async fn changed(
    workspaces: &ServiceWorkspaces,
    action: &str,
    arguments: &Map<String, Value>,
) -> Result<Value, String> {
    let text = |name: &str| {
        arguments
            .get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("`{action}` names its `{name}`"))
    };
    match action {
        CREATE => {
            let workspace = WorkspaceId::parse(text("id")?).ok_or("that is not a workspace")?;
            super::founding_create::found(workspaces, workspace, text("name")?).await?;
            Ok(Value::String(workspace.to_string()))
        }
        FIRST => {
            let (workspace, name) = first(workspaces).await?;
            Ok(serde_json::json!({ "workspace": workspace, "name": name }))
        }
        BRANCH => {
            let source = text("workspace")?.to_owned();
            let name = text("name")?.to_owned();
            let branch = match arguments.get("id").and_then(Value::as_str) {
                Some(id) => uuid::Uuid::parse_str(id)
                    .map_err(|_| "`id` is a workspace id (a UUID)".to_owned())?
                    .to_string(),
                None => uuid::Uuid::new_v4().to_string(),
            };
            let device = &workspaces.device_cert();
            let made = super::services::branch_here(
                workspaces,
                device,
                device,
                source,
                name,
                branch,
                tilo_server_protocol::workspaces::WorkspaceLabels::new(),
            )
            .await
            .map_err(|error| error.to_string())?;
            Ok(Value::String(made.workspace.workspace))
        }
        DELETE => {
            let workspace = text("workspace")?.to_owned();
            let device = &workspaces.device_cert();
            super::services::delete_here(workspaces, device, device, &workspace)
                .await
                .map_err(|error| error.to_string())?;
            Ok(Value::Null)
        }
        PLACE => {
            let person = workspaces.device_cert().user_public_key;
            let wrote = workspaces
                .copies()
                .place_for(&person, text("workspace")?, text("after")?)
                .await;
            wrote
                .then_some(Value::Null)
                .ok_or_else(not_the_lists_writer)
        }
        SHOW => {
            let person = workspaces.device_cert().user_public_key;
            let device = hex::decode(text("device")?)
                .ok()
                .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
                .ok_or_else(|| format!("`{action}` names its `device` by key"))?;
            let shown = arguments
                .get("shown")
                .and_then(Value::as_bool)
                .ok_or_else(|| format!("`{action}` names whether it is `shown`"))?;
            let wrote = workspaces
                .copies()
                .show_for(&person, text("workspace")?, device, shown)
                .await;
            wrote
                .then_some(Value::Null)
                .ok_or_else(not_the_lists_writer)
        }
        UNLIST => {
            let person = workspaces.device_cert().user_public_key;
            let wrote = workspaces
                .copies()
                .unlist_for(&person, text("workspace")?)
                .await;
            wrote
                .then_some(Value::Null)
                .ok_or_else(not_the_lists_writer)
        }
        RENAME => {
            let person = workspaces.device_cert().user_public_key;
            let wrote = workspaces
                .copies()
                .rename_for(&person, text("workspace")?, text("name")?)
                .await;
            wrote
                .then_some(Value::Null)
                .ok_or_else(not_the_lists_writer)
        }
        _ => Err(format!("the person's workspaces have no action `{action}`")),
    }
}

/// The workspace the person's shell starts in ([`FIRST`]): the first their list names, read once
/// this device holds their own workspace — where the list lives — and once a founding of it that
/// is running here has settled it. When their list names none, it is their own workspace, which
/// one step founds and settles: asking never founds a second one beside it.
///
/// # Errors
/// This device's workspaces stopped before it held the person's own, or their list does not read.
async fn first(workspaces: &ServiceWorkspaces) -> Result<(String, String), String> {
    let copies = workspaces.copies();
    // A computer let in while the person's other devices were away waits here until one of them
    // hands it the person's workspace: an empty list before then is one that has not arrived,
    // never a person with no workspace.
    let list = loop {
        if !person_workspace::when_held(copies).await {
            return Err(
                "this device's workspaces stopped before it held the person's own workspace"
                    .to_owned(),
            );
        }
        // A founding of their own workspace that is running finishes, settling it, before this
        // reads: the list read here is the one that founding writes.
        let _one_at_a_time =
            super::founding_create::one_at_a_time(copies.device_cert().user_public_key).await;
        match person_workspace::read::<tilo_user_identity::WorkspaceList>(
            copies,
            tilo_server_protocol::workspaces::IDENTITY_LIST,
        )
        .await
        {
            Ok(list) => break list,
            // The copy caught up, and the keys that open the list are still on their way.
            Err(why) => {
                tracing::debug!(%why, "the person's list does not read here yet");
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        }
    };
    if let Some((workspace, listed)) = list.listed().next() {
        return Ok((workspace.to_string(), listed.name.clone()));
    }
    let own = person_workspace::workspace_id(copies);
    let name = WorkspaceId::parse(&own)
        .and_then(|own| copies.copy_now(own))
        .map_or_else(String::new, |copy| copy.name);
    Ok((own, name))
}

/// Follow `invocation` on `provider` until it finishes, as long as a request is followed: its
/// value, or its failure as the workspace made it.
async fn follow(
    provider: &(dyn tilo_actions::remote::ActionProvider + Send + Sync),
    caller: &Caller,
    invocation: &tilo_actions::InvocationId,
) -> Result<Value, ActionFailure> {
    let followed = tokio::time::timeout(tilo_peer_state::actions::FOLLOW_DEADLINE, async {
        loop {
            let state = provider
                .observe(caller, invocation)
                .ok_or_else(|| refused("the workspace lost the request".to_owned()))?;
            if !matches!(
                state.update,
                InvocationUpdate::Accepted { .. }
                    | InvocationUpdate::Progress { .. }
                    | InvocationUpdate::Item { .. }
            ) {
                return shell_dispatch::finished(state.update).map(answered);
            }
            provider
                .next_change(caller, invocation)
                .ok_or_else(|| {
                    refused("the workspace does not say when the request moves".to_owned())
                })?
                .await;
        }
    })
    .await;
    match followed {
        Ok(outcome) => outcome,
        Err(_) => Err(refused(
            "the workspace did not finish the request in time".to_owned(),
        )),
    }
}

/// How the person's workspaces stand, as the shell watches them: [`LIST`], and each workspace's
/// reading at [`resource`], read again whenever something changes there and published to every
/// watch whose resource reads differently.
pub struct Standing {
    /// The workspaces this device holds, read as it holds them.
    workspaces: Workspaces,
    /// The device whose person the readings are made for, and which signs them.
    cert: DeviceCert,
    signer: Arc<dyn DeviceSigner>,
    /// Told whenever a workspace may read differently; many tellings before a read are one.
    changed: Arc<Notify>,
    state: Mutex<Published>,
}

#[derive(Default)]
struct Published {
    revision: u64,
    /// The readings as last published, by resource.
    readings: BTreeMap<String, Vec<u8>>,
    watches: BTreeMap<u64, (String, mpsc::UnboundedSender<Event>)>,
    next_watch: u64,
}

impl Standing {
    /// How the workspaces `workspaces` stand for the device `cert`, signing its readings with
    /// `signer`.
    pub fn new(
        workspaces: Workspaces,
        cert: DeviceCert,
        signer: Arc<dyn DeviceSigner>,
    ) -> Arc<Self> {
        let standing = Arc::new(Self {
            workspaces,
            cert,
            signer,
            changed: Arc::new(Notify::new()),
            state: Mutex::default(),
        });
        standing.read_again();
        standing
    }

    /// Told whenever a workspace may read differently: what a change this device itself made
    /// tells, and what its own workspaces' changes tell.
    pub fn changed(&self) -> Arc<Notify> {
        Arc::clone(&self.changed)
    }

    /// Read again whenever a workspace changes here: its key access or membership changed, another
    /// device's write was taken in, this device took a workspace in, or a shell's ask settled.
    pub fn follow(self: &Arc<Self>) {
        let copies = self.workspaces.clone();
        let tell = |changed: &Arc<Notify>| {
            let changed = Arc::clone(changed);
            move || changed.notify_one()
        };
        let mut decided = copies.governance_changes();
        let hosted = tell(&self.changed);
        tilo_rt::part().spawn(async move {
            while !matches!(
                decided.recv().await,
                Err(tokio::sync::broadcast::error::RecvError::Closed)
            ) {
                hosted();
            }
        });
        let (written, lagged) = (tell(&self.changed), tell(&self.changed));
        tilo_rt::part().spawn(tilo_app_host::collab_inbound::follow_admitted_writes(
            &copies,
            move |_| written(),
            lagged,
        ));
        // A member copy taken in, and the person's own member copy catching up with the device
        // keeping it: before it caught up, it is not listed ([`Self::read_all`]).
        let (taken, took) = (copies.members_held(), tell(&self.changed));
        let own = tilo_server_protocol::WorkspaceId::parse(&person_workspace_id(
            &self.cert.user_public_key,
        ));
        let linked = copies.clone();
        tilo_rt::part().spawn(async move {
            let mut caught_up = None;
            loop {
                let held = taken.notified();
                tokio::pin!(held);
                held.as_mut().enable();
                if caught_up.is_none() {
                    caught_up = own.and_then(|id| linked.member_caught_up(id));
                    if caught_up.is_some() {
                        took();
                    }
                }
                let moved = async {
                    match caught_up.as_mut() {
                        Some(link) => link.changed().await.is_ok(),
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    () = held => {}
                    open = moved => {
                        if !open {
                            caught_up = None;
                        }
                    }
                }
                took();
            }
        });
        // A workspace founded here is held here for the first time: its standing is published as
        // it is held, so a follower of its resource reads it the moment the workspace exists.
        let told = tell(&self.changed);
        let mut founded = copies.holds_changed();
        tilo_rt::part().spawn(async move {
            while founded.changed().await.is_ok() {
                told();
            }
        });
        let standing = Arc::downgrade(self);
        let changed = Arc::clone(&self.changed);
        tilo_rt::part().spawn(async move {
            // Listen, then read the state as it stands: a workspace kept before this loop waited
            // is read here, never only when something moves after it.
            let Some(first) = standing.upgrade() else {
                return;
            };
            if tokio::task::spawn_blocking(move || first.read_again())
                .await
                .is_err()
            {
                return;
            }
            loop {
                changed.notified().await;
                let Some(standing) = standing.upgrade() else {
                    return;
                };
                // The read waits on the workspaces' own locks: off the runtime's workers.
                if tokio::task::spawn_blocking(move || standing.read_again())
                    .await
                    .is_err()
                {
                    return;
                }
            }
        });
    }

    /// Read every resource again, and publish those that read differently now.
    fn read_again(&self) {
        let readings = self.read_all();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let changed: BTreeSet<String> = readings
            .keys()
            .chain(state.readings.keys())
            .filter(|resource| readings.get(*resource) != state.readings.get(*resource))
            .cloned()
            .collect();
        if changed.is_empty() {
            return;
        }
        state.revision = state.revision.wrapping_add(1);
        state.readings = readings;
        let revision = state.revision;
        let Published {
            readings, watches, ..
        } = &mut *state;
        watches.retain(|_, (resource, sink)| {
            !changed.contains(resource)
                || sink
                    .send(Event::Reading {
                        resource: resource.clone(),
                        revision,
                        reading: readings.get(resource).cloned(),
                    })
                    .is_ok()
        });
        drop(state);
    }

    fn read_all(&self) -> BTreeMap<String, Vec<u8>> {
        let cert = &self.cert;
        let reader = standing::Reader {
            person: cert.user_public_key,
            device: cert.device_public_key,
            signer: self.signer.as_ref(),
        };
        let mut readings = BTreeMap::new();
        let mut listed = Vec::new();
        let mut kept_off: BTreeMap<String, Vec<[u8; 32]>> = BTreeMap::new();
        let mut held = self.workspaces.copies_now();
        held.sort_by_key(|(_, copy)| copy.member);
        let own =
            tilo_server_protocol::WorkspaceId::parse(&person_workspace_id(&cert.user_public_key));
        for (workspace, copy) in held {
            // The person's own workspace, held as a member copy, is held once that copy caught up
            // with the device keeping it: before, what has not arrived reads as absent.
            if copy.member
                && Some(workspace) == own
                && !person_workspace::linked_and_caught_up(&self.workspaces)
            {
                continue;
            }
            // The device that keeps it, which is this one unless another runs the workspace's work:
            // what a read of it and its changes are asked of.
            let (name, peer) = (copy.name, copy.peer);
            // The person's own workspace holds their list: what each of its workspaces is kept
            // off, for the shell's device choices.
            if Some(workspace) == own
                && let Some(bytes) = peer.document(
                    tilo_server_protocol::workspaces::IDENTITY_LIST.0,
                    tilo_server_protocol::workspaces::IDENTITY_LIST.1,
                )
                && let Ok(list) = tilo_user_identity::WorkspaceList::of_document(&bytes)
            {
                for (id, entry) in list.listed() {
                    let devices: Vec<[u8; 32]> = entry
                        .kept_off
                        .iter()
                        .filter(|(_, kept)| **kept)
                        .filter_map(|(key, _)| {
                            let bytes = hex::decode(key).ok()?;
                            <[u8; 32]>::try_from(bytes).ok()
                        })
                        .collect();
                    kept_off.insert(id.to_string(), devices);
                }
            }
            let holder = standing::keeping_device_elsewhere(&peer, &cert.device_public_key)
                .map_or(cert.device_public_key, |(device, _)| device);
            let reading = standing::reading(workspace, &peer, &reader, Some(holder), Vec::new());
            listed.push(Listed {
                id: workspace.to_string(),
                name,
                labels: Vec::new(),
                own: reading.owner.as_deref() == Some(hex::encode(cert.user_public_key).as_str()),
                host: standing::host_elsewhere(&peer, &cert.device_public_key)
                    .and_then(|host| host.written()),
                kept_off: kept_off
                    .get(&workspace.to_string())
                    .cloned()
                    .unwrap_or_default(),
            });
            match serde_json::to_vec(&reading) {
                Ok(bytes) => {
                    readings.insert(resource(&workspace.to_string()), bytes);
                }
                Err(error) => {
                    tracing::error!(%workspace, %error, "a workspace's standing does not encode");
                }
            }
            let seen = self.workspaces.revocations();
            for part in Part::ALL {
                // The person's devices live in their own workspace: only that one publishes them.
                if part == Part::Devices && Some(workspace) != own {
                    continue;
                }
                match standing::part(
                    &peer,
                    (cert.user_public_key, cert.device_public_key),
                    part,
                    &seen,
                ) {
                    Ok(bytes) => {
                        readings.insert(part_resource(&workspace.to_string(), part), bytes);
                    }
                    Err(error) => {
                        tracing::error!(%workspace, ?part, %error, "a workspace's part does not encode");
                    }
                }
            }
        }
        match serde_json::to_vec(&listed) {
            Ok(bytes) => {
                readings.insert(LIST.to_owned(), bytes);
            }
            Err(error) => tracing::error!(%error, "the workspace list does not encode"),
        }
        readings
    }
}

impl PublishedResources for Standing {
    fn snapshot(
        &self,
        _caller: &tilo_app_host::services::Caller,
        resource: &str,
    ) -> oneshot::Receiver<Result<Reading, String>> {
        let (answer, answered) = oneshot::channel();
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = answer.send(Ok((state.revision, state.readings.get(resource).cloned())));
        answered
    }

    fn watch(
        &self,
        _caller: &tilo_app_host::services::Caller,
        resource: &str,
        sink: mpsc::UnboundedSender<Event>,
    ) -> Result<ResourceWatch, String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let id = state.next_watch;
        state.next_watch = id.wrapping_add(1);
        let _ = sink.send(Event::Reading {
            resource: resource.to_owned(),
            revision: state.revision,
            reading: state.readings.get(resource).cloned(),
        });
        state.watches.insert(id, (resource.to_owned(), sink));
        drop(state);
        Ok(ResourceWatch::new(id))
    }

    fn unwatch(&self, watch: ResourceWatch) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .watches
            .remove(&watch.id());
    }

    fn invoke(
        &self,
        _caller: &tilo_app_host::services::Caller,
        resource: &str,
        action: &str,
        _arguments: Vec<u8>,
    ) -> oneshot::Receiver<Receipt> {
        let (answer, answered) = oneshot::channel();
        let _ = answer.send(Receipt::Refused {
            code: "unknown_action".to_owned(),
            message: format!(
                "{resource} is only read; {action} is one of the daemon's account actions"
            ),
        });
        answered
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
