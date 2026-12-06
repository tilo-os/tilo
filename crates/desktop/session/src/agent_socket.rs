//! The login's agent socket: `$XDG_RUNTIME_DIR/tilo-session/agent.sock` (0600, in the session's
//! 0700 directory), where an agent program of this login (`tilo mcp`, which a coding agent runs)
//! reaches Tilo over MCP. The session serves no MCP here: it is the entrance, and the device's
//! daemon serves each connection it hands over.
//!
//! The kernel's account of a connection's peer ([`peer_facts`]) decides who it is, never what the
//! program says: a program of another account, one a sandbox confined, or one the kernel cannot
//! name is refused, saying why. A program of this login is asked about by its executable, on the
//! same sheet the API socket asks on ([`crate::app_socket::Programs`]); only once the person says
//! yes is its connection handed to the daemon over the shell link
//! ([`runtime_collab::ShellClient::hand_agent`]), naming that program and the workspace in front
//! of the person, and the daemon serves it as the person's agent for that program. Until then it
//! is refused in words and nothing it sends runs.
//!
//! A client that presents the agent key the person started the session with
//! (`tilo-session --agent-key FILE`, [`tilo_mcp::session_api::KEY`]) is not asked about: starting
//! the session with it was the person's decision, and the session has their root certify the key
//! as an agent's grant when it starts ([`certify`]). Its connection is handed over carrying the
//! key, and the daemon admits it as the key's agent, or refuses it, saying why.
//!
//! Two things that are not MCP still come in here. A program inside an app this session started
//! speaks the control protocol as that app (`tilo do` in a terminal), served by the session's own
//! control ([`crate::test_control::serve_app`]). And `ush` asks for a confined environment's own
//! socket ([`environments`]), whose programs are handed over the same way, working in the
//! environment's workspace. A process of this account the kernel hides from the session is served
//! that ask and nothing else.

mod environments;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tilo_api::daemon::admission::SessionPeer;
use tilo_lock::MutexRecover as _;
use tilo_service::Wake;

use crate::agent_sessions::AgentSessions;
use crate::app_names::app_name;
use crate::app_socket::Programs;
use crate::launches::Launches;
use crate::workspace_settings::Feeding;

/// Where this session's agent socket goes: the login's well-known path in its runtime directory,
/// where its programs look. `None` when there is no runtime directory to put it in.
#[must_use]
pub fn path() -> Option<PathBuf> {
    Some(
        tilo_paths::login::session_dir(std::env::var_os("XDG_RUNTIME_DIR"))?
            .join(tilo_paths::login::AGENT_SOCKET_FILE),
    )
}

/// How long a connection has to say what it asks before it is let go.
const FIRST_LINE_WITHIN: Duration = Duration::from_secs(30);

/// Most of a first line read to know what a connection asks: an `initialize` is far shorter.
const FIRST_LINE_MOST: usize = 64 * 1024;

/// How often a first line that is not all in yet is looked at again.
const LOOK_AGAIN: Duration = Duration::from_millis(20);

/// Why a connection was refused before anyone was asked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PeerRefusal {
    Unidentified,
    OtherAccount,
    Sandboxed,
    /// A connection to an environment's socket from a process outside that environment.
    OutsideEnvironment,
}

impl PeerRefusal {
    pub(crate) fn message(&self) -> &'static str {
        match self {
            Self::Unidentified => "Tilo could not identify the connecting process",
            Self::OtherAccount => {
                "this socket serves only programs of the account whose session it is"
            }
            Self::Sandboxed => "programs inside a sandboxed app can't connect here",
            Self::OutsideEnvironment => {
                "this socket serves only programs inside the environment it belongs to"
            }
        }
    }
}

/// Decide one connection from its peer's facts: this session's account, in this session's
/// namespaces.
pub(crate) fn peer_decision(facts: &peer_facts::PeerFacts) -> Result<(), PeerRefusal> {
    match SessionPeer::of(facts, rustix::process::geteuid().as_raw()) {
        SessionPeer::Login { .. } => Ok(()),
        SessionPeer::Hidden { .. } | SessionPeer::Sandboxed => Err(PeerRefusal::Sandboxed),
        SessionPeer::OtherAccount => Err(PeerRefusal::OtherAccount),
        SessionPeer::Unidentified => Err(PeerRefusal::Unidentified),
    }
}

/// The kernel's account of an accepted connection's peer, as this session decides by it.
pub(crate) fn identify(stream: &UnixStream) -> Result<peer_facts::PeerFacts, PeerRefusal> {
    peer_facts::facts(stream).map_err(|_| PeerRefusal::Unidentified)
}

/// What the loop's pass says the connections need of the shell.
#[derive(Default)]
struct Seen {
    /// Whether the loop has looked yet: until it has, nothing is decided.
    followed: bool,
    /// The workspace in front of the person, by id.
    front: Option<String>,
    /// The workspaces the person may let an agent into (they are one of its people and not
    /// blocked in it), by id, each with its name.
    reachable: BTreeMap<String, String>,
    /// The workspaces on the shell whose policy this session has not read yet, by id: the
    /// person's place in one is unknown until a later pass reads it.
    unready: BTreeSet<String>,
    /// Whether the session lets no agent in yet: a guest session its host set up waits for the
    /// authority its operator grants it ([`crate::boot_join`]).
    withheld: bool,
}

/// What the connections need done on the loop's next pass, with the person's workspaces at hand:
/// reading or keeping the person's answers for an agent.
type Askings = Arc<std::sync::Mutex<Vec<Box<dyn FnOnce(&Feeding<'_>) + Send>>>>;

/// The agent socket while the session takes its connections: what the loop's pass tells it.
pub(crate) struct AgentSocket {
    seen: Arc<std::sync::Mutex<Seen>>,
    asking: Askings,
    environments: environments::Sockets,
    programs: Arc<Programs>,
    _acceptor: crate::services::SocketAcceptor,
}

impl AgentSocket {
    /// Read what the connections need of the shell, on the loop's pass: the workspace in front of
    /// the person `feed` reads for, those they may let an agent into, whether agents wait
    /// (`withheld`), and where each environment asking for a socket works; and read and keep the
    /// person's answers for the agents the connections ask about.
    pub(crate) fn follow(&self, feed: &Feeding<'_>, withheld: bool) {
        let (handle, person) = (feed.handle, feed.person);
        let askings = std::mem::take(&mut *self.asking.lock_recover());
        for asking in askings {
            asking(feed);
        }
        let (front, reachable, unready) = handle.read(|tree| {
            let front = tree
                .active_workspace()
                .map(|workspace| workspace.id().to_string());
            let reachable = tree
                .workspaces
                .iter()
                .filter(|workspace| {
                    workspace.policy.role_of(person).is_some()
                        && !workspace.policy.is_blocked(person)
                })
                .map(|workspace| {
                    (
                        workspace.id().to_string(),
                        tilo_session_core::desktop::names::workspace(&workspace.name),
                    )
                })
                .collect();
            // A workspace whose policy names no one has not been read here yet: the person's
            // place in it, and whether they may let an agent in, is what a later pass reads.
            let unready = tree
                .workspaces
                .iter()
                .filter(|workspace| workspace.policy.owner().is_none())
                .map(|workspace| workspace.id().to_string())
                .collect();
            (front, reachable, unready)
        });
        *self.seen.lock_recover() = Seen {
            followed: true,
            front,
            reachable,
            unready,
            withheld,
        };
        self.environments.follow(handle, person);
    }

    /// Take back the person's yes to the program at `exe`, wherever it runs: its next connection
    /// is asked about again.
    pub(crate) fn forget(&self, exe: &std::path::Path) {
        self.programs.forget(exe);
    }
}

/// A connection of an agent program, on its way to the person's yes and the daemon.
struct Entering {
    stream: UnixStream,
    /// The program: the run the kernel named, pinned by the connection's pidfd.
    program: peer_facts::Process,
    /// The confined environment it runs in, when it came in at one's socket.
    environment: Option<Arc<environments::Environment>>,
    /// What its client said of itself.
    hello: tilo_mcp::session_api::Hello,
    /// A request to work on another computer. The daemon reads the same
    /// preface after the shell has admitted the program and pinned its run.
    destination: Option<String>,
}

/// What a connection's thread takes it in with.
#[derive(Clone)]
pub(crate) struct Entrance {
    entering: tokio::sync::mpsc::UnboundedSender<Entering>,
    launches: Arc<Launches>,
    control: Arc<crate::test_control::Shared>,
    environments: environments::Opener,
    sessions: Arc<AgentSessions>,
    wake: Wake,
}

impl Entrance {
    /// Take in the connection of the agent program `program`, whose first line is `first`: a
    /// program inside `environment` opens no socket of its own and drives no app.
    fn arrive(
        &self,
        stream: UnixStream,
        first: &[u8],
        program: peer_facts::Process,
        environment: Option<Arc<environments::Environment>>,
    ) {
        if environment.is_some() {
            if runtime_portal::environment_socket::Request::of(first).is_some() {
                return refuse(stream, PeerRefusal::OutsideEnvironment.message());
            }
            if tilo_mcp::session_api::is_control_request(first) {
                return refuse_control(stream, CONTROL_IN_APP_ONLY);
            }
        }
        let forward = tilo_mcp::devices::forward_request(first);
        let (hello, destination) = if let Some(forward) = forward {
            if environment.is_some() {
                return refuse_forward(stream, &crate::i18n::t("agent-forward-confined"));
            }
            let Some(destination) = tilo_actions::context::one_line(&forward.device, 64)
                .filter(|name| name == forward.device.trim())
            else {
                return refuse_forward(stream, &crate::i18n::t("agent-forward-device"));
            };
            let Some(label) = program
                .exe
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| tilo_actions::context::one_line(name, 64))
            else {
                return refuse_forward(stream, &crate::i18n::t("api-program-unidentified"));
            };
            let mut hello = unnamed();
            hello.workspace = forward.workspace;
            hello.client_name = label;
            (hello, Some(destination))
        } else {
            let hello = match tilo_mcp::session_api::parse_hello(first) {
                Ok(hello) => hello,
                // A client that asks what the server speaks before it initializes is answered by the
                // daemon, and is known by its program alone.
                Err(tilo_mcp::session_api::HelloError::Discover(_)) => unnamed(),
                Err(tilo_mcp::session_api::HelloError::NotInitialize(_)) => {
                    return refuse(stream, NOT_INITIALIZE);
                }
                Err(tilo_mcp::session_api::HelloError::InvalidKey(_)) => {
                    return refuse(stream, &crate::i18n::t("agent-key-invalid"));
                }
                Err(tilo_mcp::session_api::HelloError::Io(error)) => {
                    return refuse(stream, &error.to_string());
                }
            };
            (hello, None)
        };
        let entering = Entering {
            stream,
            program,
            environment,
            hello,
            destination,
        };
        if let Err(refused) = self.entering.send(entering) {
            if refused.0.destination.is_some() {
                return refuse_forward(refused.0.stream, &crate::i18n::t("agent-forward-ended"));
            }
            refuse(refused.0.stream, "this session is ending");
        }
    }
}

/// What a client that opens with anything but MCP's `initialize` is told.
const NOT_INITIALIZE: &str = "this socket serves MCP: a client starts with `initialize`";

/// What a client that names nothing of itself is known by.
fn unnamed() -> tilo_mcp::session_api::Hello {
    tilo_mcp::session_api::Hello {
        request: serde_json::Value::Null,
        client_name: tilo_mcp::session_api::UNNAMED_CLIENT.to_owned(),
        client_version: None,
        workspace: None,
        key: None,
        language: None,
        session_name: None,
    }
}

/// What taking the agent socket's connections needs.
pub(crate) struct Taking {
    pub(crate) shell: runtime_collab::ShellClient,
    pub(crate) programs: Arc<Programs>,
    pub(crate) launches: Arc<Launches>,
    pub(crate) control: Arc<crate::test_control::Shared>,
    pub(crate) sessions: Arc<AgentSessions>,
    /// The person the session is, by their key's hex.
    pub(crate) person: String,
    pub(crate) wake: Wake,
    /// The file holding the agent key the person started the session with, when they did.
    pub(crate) agent_key: Option<PathBuf>,
}

/// Take the agent socket at `path` for as long as the session runs.
///
/// # Errors
/// The socket's directory is not this account's own, a live session answers at `path`, or a
/// thread that takes connections could not start.
pub(crate) fn serve(path: &std::path::Path, taking: Taking) -> io::Result<AgentSocket> {
    let Taking {
        shell,
        programs,
        launches,
        control,
        sessions,
        person,
        wake,
        agent_key,
    } = taking;
    let agent_key = agent_key.and_then(|file| {
        agent_key_in(&file)
            .inspect_err(|error| {
                tracing::warn!(%error, file = %file.display(), "the session's agent key is not kept");
            })
            .ok()
    });
    let listener = crate::sockets::bind_private(path)?;
    let environments = environments::Sockets::new(
        path.parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(tilo_paths::login::ENVIRONMENTS_DIR),
    );
    let seen = Arc::new(std::sync::Mutex::new(Seen::default()));
    let asking = Askings::default();
    let (entering, entered) = tokio::sync::mpsc::unbounded_channel();
    let entrance = Entrance {
        entering,
        launches,
        control,
        environments: environments.opener(),
        sessions: Arc::clone(&sessions),
        wake: wake.clone(),
    };
    let handing = Handing {
        shell,
        programs: Arc::clone(&programs),
        sessions,
        seen: Arc::clone(&seen),
        asking: Arc::clone(&asking),
        person_key: person_key(&person),
        wake,
    };
    std::thread::Builder::new()
        .name("tilo-agent-hand".into())
        .spawn(move || hand(entered, &handing, agent_key))?;
    let acceptor = crate::services::SocketAcceptor::spawn(
        "tilo-agent-socket",
        listener,
        move |listener, stopped| {
            for stream in listener.incoming() {
                if stopped.load(std::sync::atomic::Ordering::Acquire) {
                    return;
                }
                match stream {
                    Ok(stream) => {
                        let entrance = entrance.clone();
                        let started = std::thread::Builder::new()
                            .name("tilo-agent-entering".into())
                            .spawn(move || take(stream, &entrance));
                        if let Err(error) = started {
                            tracing::warn!(%error, "the agent socket could not take a connection");
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "the agent socket did not take a connection");
                    }
                }
            }
        },
    )?;
    Ok(AgentSocket {
        seen,
        asking,
        environments,
        programs,
        _acceptor: acceptor,
    })
}

/// The key of the person the session is, which their agents are named under: none for a session
/// whose person is no key, whose agents the daemon refuses.
fn person_key(person: &str) -> Option<[u8; 32]> {
    let key = hex::decode(person)
        .map_err(|error| error.to_string())
        .and_then(|key| <[u8; 32]>::try_from(key).map_err(|_| "not 32 bytes".to_owned()));
    match key {
        Ok(key) => Some(key),
        Err(why) => {
            tracing::warn!(%why, "the session's person is no key, so no agent is named for them");
            None
        }
    }
}

/// Take one connection at the login's agent socket: refuse what the kernel says is no program of
/// this login, and send the rest where its first line asks.
fn take(stream: UnixStream, entrance: &Entrance) {
    let facts = match identify(&stream) {
        Ok(facts) => facts,
        Err(refusal) => return refuse(stream, refusal.message()),
    };
    let (pid, hidden) = match SessionPeer::of(&facts, rustix::process::geteuid().as_raw()) {
        SessionPeer::Login { pid } => (pid, false),
        // A process of this account the kernel hides from the session (one inside a `ush`
        // guest's namespaces) asks for an environment's socket, and is served nothing else.
        SessionPeer::Hidden { pid } => (pid, true),
        SessionPeer::Sandboxed => return refuse(stream, PeerRefusal::Sandboxed.message()),
        SessionPeer::OtherAccount => return refuse(stream, PeerRefusal::OtherAccount.message()),
        SessionPeer::Unidentified => return refuse(stream, PeerRefusal::Unidentified.message()),
    };
    let Ok(first) = first_line(&stream) else {
        tilo_failure::ignored!(
            "a client that left before asking needs no answer",
            tracing::debug!(
                pid,
                "the agent socket: a client left before its first request"
            )
        );
        return;
    };
    if let Some(request) = runtime_portal::environment_socket::Request::of(&first) {
        let mut stream = stream;
        if tilo_mcp::session_api::read_first_line(&mut stream).is_ok() {
            environments::open(stream, request, pid, entrance.clone());
        }
        return;
    }
    if hidden {
        tracing::info!(
            pid,
            "the agent socket: a hidden process asked for something other than an environment's socket"
        );
        return refuse(stream, PeerRefusal::Sandboxed.message());
    }
    if tilo_mcp::session_api::is_control_request(&first) {
        return control(stream, pid, entrance);
    }
    // The program is the run the kernel names for the process the connection's pidfd pins: one
    // the kernel does not name is no program the person can be asked about.
    let Some(program) = facts.process() else {
        return refuse(stream, &crate::i18n::t("api-program-unidentified"));
    };
    entrance.arrive(stream, &first, program, None);
}

/// Serve the control protocol to the program `pid` inside an app this session started, as that
/// app, in the workspace it was started into; refuse any other program, in that protocol's words.
fn control(mut stream: UnixStream, pid: u32, entrance: &Entrance) {
    let Ok(first) = tilo_mcp::session_api::read_first_line(&mut stream) else {
        return;
    };
    let launches = &entrance.launches;
    let app = launches.app_of_descendant(pid);
    let workspace = app.as_ref().and_then(|app| launches.workspace_of(pid, app));
    let (Some(app), Some(workspace)) = (app, workspace) else {
        tracing::info!(
            pid,
            "the agent socket: a control connection is outside this session's apps"
        );
        return refuse_control(stream, CONTROL_IN_APP_ONLY);
    };
    tracing::info!(pid, %app, %workspace, "a program in an app asked in the control protocol");
    let first = String::from_utf8_lossy(&first).into_owned();
    crate::test_control::serve_app(stream, first, app_name(&app), workspace, &entrance.control);
}

/// How often a connection waiting for the loop's first look, or for agents to be let in, looks
/// again.
pub(crate) const LOOK_WAITING: Duration = Duration::from_millis(100);

/// What hands the connections the person said yes to over to the daemon.
#[derive(Clone)]
struct Handing {
    shell: runtime_collab::ShellClient,
    programs: Arc<Programs>,
    sessions: Arc<AgentSessions>,
    seen: Arc<std::sync::Mutex<Seen>>,
    asking: Askings,
    person_key: Option<[u8; 32]>,
    wake: Wake,
}

/// Take in each connection `entered` brings, on a thread of its own for as long as the session,
/// having `agent_key`, the key the session was started with, certified first.
fn hand(
    mut entered: tokio::sync::mpsc::UnboundedReceiver<Entering>,
    handing: &Handing,
    agent_key: Option<String>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!(%error, "the agent socket hands no connection over");
            return;
        }
    };
    let local = tokio::task::LocalSet::new();
    let daemon = tilo_session_client::daemon_documents::DaemonShell::new(
        Ok(handing.shell.clone()),
        runtime.handle().clone(),
    );
    local.block_on(&runtime, async move {
        if let (Some(key), Some(person)) = (agent_key, handing.person_key) {
            tokio::task::spawn_local(async move {
                match certify(&daemon, person, &key).await {
                    Ok(()) => tracing::info!("the session's agent key is certified"),
                    Err(why) => tracing::warn!(%why, "the session's agent key is not certified"),
                }
            });
        }
        while let Some(entering) = entered.recv().await {
            let handing = handing.clone();
            tokio::task::spawn_local(async move { handing.take_in(entering).await });
        }
    });
}

impl Handing {
    /// Hand `stream` to the daemon as `program`'s, with a pidfd of the process at its other end:
    /// the run the person said yes to, which the daemon serves while it runs and never a later
    /// process at its pid.
    async fn hand(
        &self,
        stream: UnixStream,
        program: runtime_collab::wire::shell::VouchedProgram,
    ) -> Result<(), String> {
        let process = peer_facts::peer_pidfd(&stream)
            .map_err(|error| format!("the kernel pins no process for the connection: {error}"))?;
        // first_line bounded the introduction. This admitted program may
        // now pause between requests. The daemon inherits the same socket.
        stream
            .set_read_timeout(None)
            .map_err(|error| format!("the agent socket could not resume normal reads: {error}"))?;
        self.shell
            .hand_agent(std::os::fd::OwnedFd::from(stream), process, program)
            .await
            .map_err(|error| error.to_string())
    }

    /// Ask about the agent's current permissions in the workspace it requested.
    /// A device name is shown on the card and never changes the workspace id.
    async fn approval_card<'a>(
        &self,
        (workspace, name): (&'a str, &str),
        (agent, label): (&str, &str),
        destination: Option<&'a str>,
    ) -> crate::app_socket::AgentRequest<'a> {
        let (at, them) = (workspace.to_owned(), agent.to_owned());
        let now = self.on_loop(move |feed| feed.agent_answers(&at, &them));
        let now = now.await.ok().flatten();
        let where_asked = destination.map(|device| format!("{name} · {device}"));
        let card = crate::agent_admission::Admission::new(
            where_asked.as_deref().unwrap_or(name),
            label,
            now,
        );
        crate::app_socket::AgentRequest {
            workspace,
            destination,
            card,
        }
    }

    /// Decide where `entering` works, ask the person about its program, and hand a connection
    /// they said yes to to the daemon over the shell link, as an agent session the shell keeps
    /// for as long as the connection lasts.
    async fn take_in(&self, entering: Entering) {
        let Entering {
            stream,
            program,
            environment,
            hello,
            destination,
        } = entering;
        let decline = if destination.is_some() {
            refuse_forward
        } else {
            refuse
        };
        let (workspace, workspace_name) = match self
            .works_in(&stream, environment.as_deref(), hello.workspace.as_deref())
            .await
        {
            Ok(Some(found)) => found,
            Ok(None) => return,
            Err(why) => return decline(stream, &why),
        };
        let within = environment
            .as_ref()
            .map(|environment| environment.name.as_str());
        // The program is the agent; what its client calls itself is the label the person sees.
        let label = hello
            .session_name
            .clone()
            .unwrap_or_else(|| hello.client_name.clone());
        let identity = program.exe.to_string_lossy().into_owned();
        let agent = match &hello.key {
            Some(key) => tilo_member_types::key_agent_id(&agent_key_public(key)),
            None => self
                .person_key
                .map(|person| tilo_actions::remote::device_agent_id(&person, &identity))
                .unwrap_or_default(),
        };
        // A client presenting an agent key is the daemon's to decide, by the key: the person
        // decided when they started the session with it. Any other is asked about on a card that
        // says what the workspace already lets its agent do, or offers the presets it may join as.
        if hello.key.is_none() {
            let request = self
                .approval_card(
                    (&workspace, &workspace_name),
                    (&agent, &label),
                    destination.as_deref(),
                )
                .await;
            let Some(answer) = self
                .programs
                .admit(&stream, &program, within, Some(request))
                .await
            else {
                return;
            };
            match answer {
                Ok(None) => {}
                Ok(Some(preset)) => {
                    let (at, them, named) = (workspace.clone(), agent.clone(), label.clone());
                    drop(self.on_loop(move |feed| feed.admit_as(&at, (&them, &named), preset)));
                }
                Err(why) => {
                    tracing::info!(program = %program.exe.display(), %why, "an agent program is not let in");
                    return decline(stream, &why);
                }
            }
        }
        let session = self.sessions.joining(
            environment
                .as_ref()
                .map(|environment| environment.entered()),
        );
        self.sessions.admit(
            &session,
            &workspace,
            &agent,
            &label,
            &identity,
            &workspace_name,
        );
        self.sessions.attached(&session, &stream);
        self.sessions.certified(&session);
        (self.wake)();
        let watching = stream.try_clone();
        let vouched = runtime_collab::wire::shell::VouchedProgram::agent(
            program.exe,
            workspace,
            label,
            session.as_str().to_owned(),
        );
        if let Err(error) = self.hand(stream, vouched).await {
            tracing::error!(%error, "the device's daemon did not take an agent program's connection");
            self.sessions.left(&session);
            (self.wake)();
            return;
        }
        self.follow_session(watching, session);
    }

    /// The session goes until its client leaves, the daemon ends it or the person stops it.
    fn follow_session(
        &self,
        watching: io::Result<UnixStream>,
        session: tilo_member_types::AgentSessionId,
    ) {
        let (sessions, wake) = (Arc::clone(&self.sessions), self.wake.clone());
        let followed = watching.and_then(|watching| {
            std::thread::Builder::new()
                .name("tilo-agent-session".into())
                .spawn(move || {
                    while !gone(&watching, -1) {}
                    sessions.left(&session);
                    wake();
                })
        });
        if let Err(error) = followed {
            tracing::warn!(%error, "an agent session's end is not followed");
        }
    }

    /// Do `work` on the loop's next pass, which tells back what it found: nothing if the session
    /// ends first.
    fn on_loop<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Feeding<'_>) -> T + Send + 'static,
    ) -> tokio::sync::oneshot::Receiver<T> {
        let (told, found) = tokio::sync::oneshot::channel();
        self.asking.lock_recover().push(Box::new(move |feed| {
            let _ = told.send(work(feed));
        }));
        (self.wake)();
        found
    }

    /// Where a connection works: it waits for the pass that reads the person's place in a
    /// workspace the shell has but has not read yet, as it does for the loop's first look.
    /// `Ok(None)` when its client left and needs no answer.
    async fn works_in(
        &self,
        stream: &UnixStream,
        environment: Option<&environments::Environment>,
        asked: Option<&str>,
    ) -> Result<Option<(String, String)>, String> {
        // A guest session waits for its operator's grant before choosing a workspace.
        while self.waiting() {
            if gone(stream, 0) {
                return Ok(None);
            }
            tokio::time::sleep(LOOK_WAITING).await;
        }
        let looking = Instant::now();
        loop {
            let found = {
                let seen = self.seen.lock_recover();
                where_it_works(&seen, environment, asked)
            };
            match found {
                Ok(found) => return Ok(Some(found)),
                Err(NotYet::Refused(why)) => return Err(why),
                Err(NotYet::Reading { then }) => {
                    if gone(stream, 0) {
                        return Ok(None);
                    }
                    if looking.elapsed() > FIRST_LINE_WITHIN {
                        return Err(then);
                    }
                    tokio::time::sleep(LOOK_WAITING).await;
                }
            }
        }
    }

    fn waiting(&self) -> bool {
        let seen = self.seen.lock_recover();
        !seen.followed || seen.withheld
    }
}

/// Why a connection works nowhere yet: the shell has its workspace but has not read the person's
/// place in it, or it is one the person may not let an agent into.
enum NotYet {
    /// The shell has the workspace, and a later pass reads the person's place in it: the
    /// connection waits for that pass, and is told `then` when it never comes.
    Reading { then: String },
    /// It is no workspace the person may let an agent into, as the client is told.
    Refused(String),
}

/// Where a connection works, by id and as the person reads it: its environment's, the one its
/// client asked for, or the one in front of the person, when the person may let an agent in
/// there.
fn where_it_works(
    seen: &Seen,
    environment: Option<&environments::Environment>,
    asked: Option<&str>,
) -> Result<(String, String), NotYet> {
    let named = |workspace: &str| {
        seen.reachable
            .get(workspace)
            .map(|name| (workspace.to_owned(), name.clone()))
    };
    // A workspace the shell has, whose policy is still to be read, is waited for; one it has not
    // read and knows nothing of, or one that names someone else, is refused.
    let not_yet = |workspace: &str, then: String| {
        if seen.unready.contains(workspace) {
            NotYet::Reading { then }
        } else {
            NotYet::Refused(then)
        }
    };
    if let Some(environment) = environment {
        if asked.is_some_and(|asked| asked != environment.workspace) {
            return Err(NotYet::Refused(crate::i18n::t(
                "agent-environment-workspace",
            )));
        }
        if let Some(found) = named(&environment.workspace) {
            return Ok(found);
        }
        return Err(not_yet(
            &environment.workspace,
            crate::i18n::t("agent-environment-workspace-gone"),
        ));
    }
    let wanted = asked
        .map(str::to_owned)
        .or_else(|| seen.front.clone())
        .ok_or_else(|| NotYet::Refused(crate::i18n::t("agent-environment-no-workspace")))?;
    if let Some(found) = named(&wanted) {
        return Ok(found);
    }
    Err(not_yet(
        &wanted,
        crate::i18n::t("agent-environment-workspace-refused"),
    ))
}

/// The agent key in `file`, made there when the file is empty or absent, readable by this account
/// alone: an agent configured with the file (`TILO_AGENT_KEY`) presents the same key after a
/// restart.
///
/// # Errors
/// The file cannot be read or written, or holds something that is no key.
fn agent_key_in(file: &std::path::Path) -> io::Result<String> {
    let kept = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    if !kept.trim().is_empty() {
        return tilo_mcp::session_api::key_text(&kept).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} holds no agent key", file.display()),
            )
        });
    }
    let mut secret = [0_u8; 32];
    getrandom::fill(&mut secret).map_err(|error| io::Error::other(error.to_string()))?;
    let key = format!(
        "{}{}",
        tilo_mcp::session_api::AGENT_KEY_PREFIX,
        hex::encode(secret)
    );
    tilo_files::native::atomic::write_private(file, format!("{key}\n").as_bytes())?;
    Ok(key)
}

/// The public key of the grant the agent key `key` stands for.
fn agent_key_public(key: &str) -> [u8; 32] {
    ed25519_dalek::SigningKey::from_bytes(&tilo_mcp::session_api::agent_key_seed(key))
        .verifying_key()
        .to_bytes()
}

/// Have the device's daemon certify the agent key `key` with the person's root, as an agent's
/// grant listed among their keys (`devices#certifyKey`), or find it certified already: what
/// starting the session with the key decides. A key the person took back is not certified again.
/// It is asked in the person's own workspace, as the person: the shell names a workspace for
/// every device action it asks.
///
/// # Errors
/// The daemon could not certify it, or the person revoked it.
async fn certify(
    daemon: &tilo_session_client::daemon_documents::DaemonShell,
    person: [u8; 32],
    key: &str,
) -> Result<(), String> {
    let mut arguments = serde_json::Map::new();
    arguments.insert("key".to_owned(), hex::encode(agent_key_public(key)).into());
    let request = tilo_actions::remote::InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        target: tilo_actions::remote::RemoteActionTarget {
            provider: tilo_device_identity::login::PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(
                tilo_device_identity::login::RESOURCE,
                tilo_device_identity::login::CERTIFY_KEY,
            ),
        },
        argument: tilo_actions::remote::InvokeArgument::Json(arguments),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let answer = daemon
        .dispatch(
            Some(&tilo_server_protocol::servers::person_workspace_id(&person)),
            &tilo_actions::remote::RemoteActionMessage::Invoke(request),
        )
        .await?;
    if answer.get("revoked").and_then(serde_json::Value::as_bool) == Some(true) {
        return Err("the person revoked this agent key; start the session with a new one".into());
    }
    Ok(())
}

/// Whether `stream`'s connection has ended, waiting at most `within` milliseconds (`-1`: until it
/// does). Nothing it sends is read.
pub(crate) fn gone(stream: &impl std::os::fd::AsRawFd, within: i32) -> bool {
    let mut fds = [libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLRDHUP,
        revents: 0,
    }];
    // SAFETY: one live pollfd, for a descriptor the caller keeps open for the whole call.
    let ready = unsafe { libc::poll(fds.as_mut_ptr(), 1, within) };
    if ready < 0 {
        return io::Error::last_os_error().kind() != io::ErrorKind::Interrupted;
    }
    fds[0].revents & (libc::POLLRDHUP | libc::POLLHUP | libc::POLLERR) != 0
}

/// The first line `stream` sends, looked at and left unread: what it asks decides where it goes,
/// and a connection handed to the daemon reaches it whole. A line longer than
/// [`FIRST_LINE_MOST`], or not ended in time, is what came of it.
///
/// # Errors
/// The client left before sending anything, or the socket failed.
fn first_line(stream: &UnixStream) -> io::Result<Vec<u8>> {
    use std::os::fd::AsRawFd as _;
    stream.set_read_timeout(Some(FIRST_LINE_WITHIN))?;
    let deadline = Instant::now()
        .checked_add(FIRST_LINE_WITHIN)
        .unwrap_or_else(Instant::now);
    let mut line = vec![0_u8; FIRST_LINE_MOST];
    loop {
        // SAFETY: a live descriptor this thread keeps open for the whole call, and a buffer of
        // the length given.
        let looked = unsafe {
            libc::recv(
                stream.as_raw_fd(),
                line.as_mut_ptr().cast(),
                line.len(),
                libc::MSG_PEEK,
            )
        };
        let looked = usize::try_from(looked).map_err(|_| io::Error::last_os_error())?;
        if looked == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if let Some(end) = line.iter().take(looked).position(|byte| *byte == b'\n') {
            line.truncate(end);
            return Ok(line);
        }
        if looked == line.len() || Instant::now() >= deadline {
            line.truncate(looked);
            return Ok(line);
        }
        std::thread::sleep(LOOK_AGAIN);
    }
}

/// Tell a refused client why, as a JSON-RPC error, then let it go once what it sent is read: a
/// connection closed on unread bytes is reset, and the client would lose the answer.
fn refuse(mut stream: UnixStream, why: &str) {
    let reply = tilo_mcp::session_api::error_reply(&serde_json::Value::Null, why);
    tell_refusal(&mut stream, &reply);
}

fn refuse_forward(mut stream: UnixStream, why: &str) {
    let reply = serde_json::json!(tilo_mcp::devices::ForwardAnswer::Refused {
        reason: why.to_owned()
    });
    tell_refusal(&mut stream, &reply);
}

fn tell_refusal(stream: &mut UnixStream, reply: &serde_json::Value) {
    if let Err(error) = stream.set_nonblocking(false) {
        tracing::warn!(%error, "a refused client's connection stays non-blocking");
    }
    if let Err(error) = stream.set_write_timeout(Some(Duration::from_secs(1))) {
        tracing::warn!(%error, "a refused client's connection has no write timeout");
    }
    if let Err(error) = stream.write_all(format!("{reply}\n").as_bytes()) {
        tracing::warn!(%error, "a refused agent was not told why");
    }
    let _ = tilo_failure::ignored!(
        "a client already gone has nothing left to read",
        stream.shutdown(std::net::Shutdown::Write)
    );
    let _ = tilo_failure::ignored!(
        "without a read timeout the drain ends at the client's close or the byte limit",
        stream.set_read_timeout(Some(Duration::from_millis(200)))
    );
    let mut sink = [0_u8; 4096];
    let mut drained = 0_usize;
    while drained < FIRST_LINE_MOST {
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(read) => drained = drained.saturating_add(read),
        }
    }
}

/// What a control client that is not a program inside an app this session started is told: the
/// pointer, the keys and the frames of the person's shell are theirs, and an agent acts through the
/// actions a resource publishes.
const CONTROL_IN_APP_ONLY: &str = "The control protocol is served here to a program running \
     inside an app this session started, as that app, and to nothing else: this program is \
     not one.";

/// Tell a control client it is served nothing here, in the control protocol's own framing, then
/// let it go.
fn refuse_control(mut stream: UnixStream, message: &str) {
    let reply = serde_json::json!({"error": {
        "code": "not_allowed",
        "message": message,
    }});
    if let Err(error) = stream.set_write_timeout(Some(Duration::from_secs(1))) {
        tracing::warn!(%error, "a control client's connection has no write timeout");
    }
    if let Err(error) = stream.write_all(format!("{reply}\n").as_bytes()) {
        tracing::warn!(%error, "a control client was not told why it is served nothing");
    }
}
