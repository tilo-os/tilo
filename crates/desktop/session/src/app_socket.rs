//! Where the apps this session starts connect, and how each connection reaches the device's
//! daemon.
//!
//! The launcher connects every app the session starts to the socket it hands it, and the
//! session's own windows connect there too. Only this session can tell those connections apart:
//! it started the processes, they run as the person, and the daemon runs as the device's own
//! account and sees neither the processes nor this socket. So the session attests each
//! connection by the launch it recorded ([`Launches`]) and hands the connection itself to the
//! daemon over its shell link, vouching for the app, workspace and window it belongs to. The
//! daemon serves the app from then on: its documents, its actions, what it asks of the person,
//! and the session's own services through the providers the session serves on the same link.
//! This session decides nothing an app asks.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use futures_util::FutureExt as _;
use futures_util::future::{BoxFuture, Shared};

use tilo_action_policy::agent_answers::Preset;
use tilo_capabilities::DeviceCap;

use tilo_lock::MutexRecover as _;

use tilo_app_host::collab_app_broker::seat;

use crate::launches::Launches;

/// The app socket while this session serves it: dropping it stops taking connections and
/// removes the socket. A connection already handed to the daemon is the daemon's.
pub(crate) struct AppSocket {
    _socket: seat::AppSocket,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    /// The native socket beside the app socket, where a package's native part's launcher
    /// connects the part's link ([`serve_native`]).
    native: Option<Box<AppSocket>>,
}

impl Drop for AppSocket {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

/// Serve the app socket at `path`: each connection is attested by `launches` and handed to the
/// daemon over `shell`. The native socket beside it is served with it ([`serve_native`]).
///
/// # Errors
/// The socket's directory is not this account's own, another session answers at `path`, or the
/// thread that takes connections could not start.
pub(crate) fn serve(
    path: &std::path::Path,
    launches: Arc<Launches>,
    shell: runtime_collab::ShellClient,
) -> std::io::Result<AppSocket> {
    let native = serve_native(
        &path.with_file_name(format!("{}.sock", launcher::services::NATIVE_SERVICE)),
        Arc::clone(&launches),
        shell.clone(),
    )?;
    // The launcher's handoff is read where the connection is taken, on a thread of its own: a
    // slow or stalled app never holds the session's loop.
    let mut socket = taking(path, "tilo-app-socket", move |listener, stopped| {
        accept(listener, launches, shell, stopped)
    })?;
    socket.native = Some(Box::new(native));
    Ok(socket)
}

/// Serve the identity socket at `path`: each connection is handed to the daemon's identity
/// service over `shell`. An app presents itself there by what it says, as it did to the identity
/// service the session ran itself, so the session attests nothing of it.
///
/// # Errors
/// As [`serve`].
pub(crate) fn serve_identity(
    path: &std::path::Path,
    shell: runtime_collab::ShellClient,
) -> std::io::Result<AppSocket> {
    taking(path, "tilo-identity-socket", move |listener, stopped| {
        hand_identity(listener, shell, stopped)
    })
}

/// Serve the native socket at `path`, where the launcher of a package's native part connects the
/// part's one link to the device, from its own process before the sandbox: each connection is
/// attested by the launch this session started that process for, and handed to the daemon over
/// `shell`, which serves it as that launch's package. The session decides nothing the part asks.
///
/// # Errors
/// As [`serve`].
fn serve_native(
    path: &std::path::Path,
    launches: Arc<Launches>,
    shell: runtime_collab::ShellClient,
) -> std::io::Result<AppSocket> {
    taking(path, "tilo-native-socket", move |listener, stopped| {
        hand_native(listener, launches, shell, stopped)
    })
}

/// The kind of question the API socket asks the person about a program of theirs.
pub(crate) const PROGRAM_KIND: &str = "session.api-program";

/// What the person is asked about a program: its executable, by its path, and where it would
/// work as their agent, when it would.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct ProgramAsked {
    pub(crate) program: String,
    #[serde(flatten)]
    pub(crate) agent: Option<crate::agent_admission::Admission>,
}

/// Which runs of programs of this login the person said yes to, and how they are asked about the
/// others.
///
/// A program is the process at the other end of its connection, as the kernel names it while the
/// connection's pidfd pins it ([`peer_facts::Process`]): its pid, when it started and the
/// executable it runs. Being a program of this login admits nothing by itself: only the person's
/// yes to that run of it does, given on the system's own sheet as an asked record
/// ([`crate::program_asks`]) and never by anything the program says. A yes stands for that one
/// process while it runs that executable, and no longer than this session: another process of the
/// same program, one a launcher starts, or this one once it runs another executable, is asked
/// about again. Each yes is the person's answer about this device ([`DeviceCap::Api`]), which
/// Settings lists and takes back.
pub(crate) struct Programs {
    questions: Option<tilo_service::AskSender>,
    /// The person's answers about this device: a yes to a run of a program stands there for this
    /// session.
    grants: tilo_capabilities::device_answers::DeviceGrants,
    /// Connections own the question. The last one leaving drops the exact
    /// pending ask, even when the dispatch is still waiting to put it.
    waiting: std::sync::Mutex<std::collections::HashMap<Scope, Weak<Decision>>>,
    /// The programs this session starts itself for the person (the files service): it is the
    /// person's own act that started them, so they act as them without a question, and no other
    /// program of the login does.
    started: std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>>,
}

/// Share only equivalent questions. In particular, a grant for one workspace
/// must never supply the answer to a different workspace's admission card.
#[derive(PartialEq, Eq, Hash)]
struct Scope {
    program: peer_facts::Process,
    environment: Option<String>,
    workspace: Option<String>,
    destination: Option<String>,
}

pub(crate) struct AgentRequest<'a> {
    pub workspace: &'a str,
    pub destination: Option<&'a str>,
    pub card: crate::agent_admission::Admission,
}

struct Decision {
    answer: Shared<BoxFuture<'static, Option<tilo_service::Answer>>>,
    presets: bool,
    /// Whether the card asks about an agent: a yes to it lets the agent in and never makes the
    /// process the person at Tilo's API.
    agent: bool,
    applied: AtomicBool,
}

impl Programs {
    /// The runs of programs the person allowed, kept in `grants`, asked about through `questions`.
    pub(crate) fn new(
        questions: Option<tilo_service::AskSender>,
        grants: tilo_capabilities::device_answers::DeviceGrants,
    ) -> Arc<Self> {
        Arc::new(Self {
            questions,
            grants,
            waiting: std::sync::Mutex::default(),
            started: std::sync::Mutex::default(),
        })
    }

    /// Say that this session starts `program` for the person: a connection it makes at the API
    /// socket is handed over as them without a question, since starting it is already their own
    /// act. It is no other program of the login: a run at any other path is asked about as before.
    pub(crate) fn started_here(&self, program: &std::path::Path) {
        let _ = self.started.lock_recover().insert(program.to_path_buf());
    }

    /// A connection that went away receives no decision. Another live caller
    /// still asking the same question can take the person's answer in its place.
    pub(crate) async fn admit(
        &self,
        stream: &(impl std::os::fd::AsRawFd + Sync),
        program: &peer_facts::Process,
        environment: Option<&str>,
        agent: Option<AgentRequest<'_>>,
    ) -> Option<Result<Option<Preset>, String>> {
        let live = || !crate::agent_socket::gone(stream, 0) && program.runs();
        if !live() {
            return None;
        }
        self.forget_ended();
        // A program this session started for the person is theirs already: the person's act was
        // starting it, and it is the same program the same session runs, whatever its pid. An
        // agent working inside it, or inside one they said yes to, is not the person: it is put
        // to them on its own card every time.
        if agent.is_none() && self.started.lock_recover().contains(&program.exe) {
            return Some(Ok(None));
        }
        let allowed = agent.is_none()
            && self
                .grants
                .given(&answers_of(program), DeviceCap::Api)
                .is_some_and(|(answer, _)| answer == tilo_action_policy::Answer::Allow);
        if allowed {
            return Some(Ok(None));
        }
        let Some(questions) = &self.questions else {
            return Some(Err(crate::i18n::t("api-program-nobody-asked")));
        };
        let scope = Scope {
            program: program.clone(),
            environment: environment.map(str::to_owned),
            workspace: agent.as_ref().map(|request| request.workspace.to_owned()),
            destination: agent
                .as_ref()
                .and_then(|request| request.destination.map(str::to_owned)),
        };
        let decision = self.pending(scope, agent.map(|request| request.card), questions);
        let answer = tokio::select! {
            answer = decision.answer.clone() => answer,
            () = async {
                while live() {
                    tokio::time::sleep(crate::agent_socket::LOOK_WAITING).await;
                }
            } => return None,
        };
        live().then(|| self.apply(program, &decision, answer.and_then(|answer| answer.choice)))
    }

    fn pending(
        &self,
        scope: Scope,
        card: Option<crate::agent_admission::Admission>,
        questions: &tilo_service::AskSender,
    ) -> Arc<Decision> {
        let mut waiting = self.waiting.lock_recover();
        waiting.retain(|_, question| question.strong_count() > 0);
        if let Some(held) = waiting.get(&scope).and_then(Weak::upgrade)
            && held.answer.peek().is_none()
        {
            return held;
        }
        let decision = Arc::new(Self::ask(&scope, card, questions));
        waiting.insert(scope, Arc::downgrade(&decision));
        decision
    }

    /// Take back the person's yes to every run of the program at `exe`: its next connection is
    /// asked about again.
    pub(crate) fn forget(&self, exe: &std::path::Path) {
        for (app, cap) in self.grants.allowed_here() {
            let theirs = cap == DeviceCap::Api
                && tilo_capabilities::program_of(&app)
                    .is_some_and(|(program, _, _)| program == exe);
            if theirs {
                self.grants.revoke_here(&app, cap);
            }
        }
    }

    /// Take back the yes to each run that ended, or runs another executable now: nothing can use
    /// it any more, and Settings lists it no longer.
    fn forget_ended(&self) {
        for (app, cap) in self.grants.allowed_here() {
            let ended = cap == DeviceCap::Api
                && tilo_capabilities::program_of(&app).is_some_and(|(exe, pid, started)| {
                    !peer_facts::Process {
                        pid,
                        started,
                        exe: exe.to_owned(),
                    }
                    .runs()
                });
            if ended {
                self.grants.revoke_here(&app, cap);
            }
        }
    }

    /// Bind an agent card to the workspace chosen when its program connected.
    /// A later foreground change cannot move that question to another workspace.
    fn ask(
        scope: &Scope,
        card: Option<crate::agent_admission::Admission>,
        questions: &tilo_service::AskSender,
    ) -> Decision {
        let questions = match &scope.workspace {
            Some(workspace) => questions.in_workspace(workspace),
            None => questions.clone(),
        };
        let program = &scope.program;
        let exe = &program.exe;
        let label = exe.file_name().map_or_else(
            || exe.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let label = match scope.environment.as_deref() {
            Some(environment) => crate::i18n::words(
                "api-program-in-environment",
                &[("program", &label), ("environment", environment)],
            ),
            None => label,
        };
        // A card offering presets admits the run for this session as the one chosen.
        let presets = card.as_ref().is_some_and(|card| !card.presets.is_empty());
        let agent = card.is_some();
        let details = serde_json::to_value(ProgramAsked {
            program: exe.display().to_string(),
            agent: card,
        })
        .unwrap_or_default();
        tracing::info!(program = %exe.display(), pid = program.pid, "API: asking the person about a program");
        let question = tilo_service::Question {
            handle: format!("api-program:{}", uuid::Uuid::new_v4().simple()),
            kind: PROGRAM_KIND.to_owned(),
            app_id: None,
            label,
            details,
        };
        // AskSender wakes the session synchronously. Start the question on
        // the first poll, after releasing the map of waiting programs.
        let answer = async move { questions.ask(question).await }
            .boxed()
            .shared();
        Decision {
            answer,
            presets,
            agent,
            applied: AtomicBool::new(false),
        }
    }

    /// Keep the person's grant and deliver a chosen preset exactly once, to a
    /// connection that is still waiting. Every waiter hears the same refusal.
    fn apply(
        &self,
        program: &peer_facts::Process,
        decision: &Decision,
        choice: Option<usize>,
    ) -> Result<Option<Preset>, String> {
        let (preset, chosen) = match choice {
            Some(choice) if decision.presets => match Preset::ALL.get(choice) {
                Some(&preset) => (Some(preset), Some(tilo_action_types::Lifetime::Session)),
                None => (None, None),
            },
            choice => (
                None,
                choice.and_then(|choice| {
                    tilo_action_types::Lifetime::chosen(choice, tilo_clock::unix_now_ms())
                }),
            ),
        };
        match chosen {
            None => Err(crate::i18n::t("api-program-declined")),
            Some(_) if decision.applied.swap(true, Ordering::AcqRel) => Ok(None),
            Some(tilo_action_types::Lifetime::Once | tilo_action_types::Lifetime::Until(_)) => {
                Ok(preset)
            }
            // An agent's card lets the agent in as the preset chosen: the process it runs in is
            // no more the person at Tilo's API than it was.
            Some(_) if decision.agent => Ok(preset),
            // The question offers nothing beyond this session: a yes that lasts is a key the
            // person gives the program, which the grants they can see and revoke keep.
            Some(
                tilo_action_types::Lifetime::Session | tilo_action_types::Lifetime::UntilRevoked,
            ) => {
                self.grants.answer(
                    &answers_of(program),
                    DeviceCap::Api,
                    tilo_action_policy::Answer::Allow,
                    tilo_action_types::Lifetime::Session,
                );
                Ok(preset)
            }
        }
    }
}

/// What the person's answer about the run `program` is kept under.
fn answers_of(program: &peer_facts::Process) -> String {
    tilo_capabilities::program_answers(&program.exe, program.pid, program.started)
}

/// Take the connections the person's own programs (the `tilo` command, the SDKs, scripts) make
/// at `path`, the API socket in the login's private directory, and hand each the person said yes
/// to to the daemon over `shell`, which serves Tilo's API to it as the person. The kernel's
/// account of the peer says which program it is: one of this login's own, never one a sandbox
/// confined though it is the same account, and `programs` decides whether the person lets that
/// program act as them. The socket is taken for as long as the session runs.
///
/// # Errors
/// The socket's directory is not this account's own, a live session answers at `path`, or the
/// thread that takes connections could not start.
pub(crate) fn serve_api(
    path: &std::path::Path,
    shell: runtime_collab::ShellClient,
    programs: Arc<Programs>,
) -> std::io::Result<()> {
    let listener = crate::sockets::bind_private(path)?;
    listener.set_nonblocking(true)?;
    std::thread::Builder::new()
        .name("tilo-api-socket".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::error!(%error, "the API socket takes no connection");
                    return;
                }
            };
            let listener = {
                let _inside = runtime.enter();
                match tokio::net::UnixListener::from_std(listener) {
                    Ok(listener) => listener,
                    Err(error) => {
                        tracing::error!(%error, "the API socket takes no connection");
                        return;
                    }
                }
            };
            let local = tokio::task::LocalSet::new();
            local.block_on(&runtime, hand_api(listener, shell, programs));
        })?;
    Ok(())
}

/// Take connections on `listener`, handing each of this login's own programs the person said yes
/// to to the daemon's API.
async fn hand_api(
    listener: tokio::net::UnixListener,
    shell: runtime_collab::ShellClient,
    programs: Arc<Programs>,
) {
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                tracing::warn!(%error, "the API socket did not take a connection");
                continue;
            }
        };
        let facts = peer_facts::facts(&stream);
        let login = facts.as_ref().is_ok_and(|facts| {
            matches!(
                tilo_api::daemon::admission::SessionPeer::of(
                    facts,
                    rustix::process::geteuid().as_raw()
                ),
                tilo_api::daemon::admission::SessionPeer::Login { .. }
            )
        });
        if !login {
            tracing::warn!("API: a connection from another account or a sandbox is refused");
            continue;
        }
        let shell = shell.clone();
        let programs = Arc::clone(&programs);
        tokio::task::spawn_local(async move {
            // The program is its executable, as the kernel names it for the process the
            // connection's pidfd pins, run by the process it pins: one the kernel does not name in
            // full is no program the person can be asked about.
            let Some(program) = facts.ok().and_then(|facts| facts.process()) else {
                tracing::warn!("API: a program the kernel does not name is refused");
                refuse(stream, &crate::i18n::t("api-program-unidentified")).await;
                return;
            };
            let Some(answer) = programs.admit(&stream, &program, None, None).await else {
                return;
            };
            if let Err(why) = answer {
                tracing::info!(program = %program.exe.display(), %why, "API: a program is not let act as the person");
                refuse(stream, &why).await;
                return;
            }
            // The run the person said yes to, pinned: the daemon serves it while this says it runs,
            // and never a later process at its pid.
            let process = match peer_facts::peer_pidfd(&stream) {
                Ok(process) => process,
                Err(error) => {
                    tracing::warn!(%error, "API: a program the kernel does not pin is refused");
                    refuse(stream, &crate::i18n::t("api-program-unidentified")).await;
                    return;
                }
            };
            let connection = match stream.into_std() {
                Ok(connection) => std::os::fd::OwnedFd::from(connection),
                Err(error) => {
                    tracing::error!(%error, "a program's API connection could not be handed over");
                    return;
                }
            };
            let program = vouched(program, &process).await;
            if let Err(error) = shell.hand_api(connection, process, program).await {
                tracing::error!(%error, "the device's daemon did not take a program's API connection");
            }
        });
    }
}

/// What the shell tells the daemon of `program`, a run of this login's: its executable and the
/// image it runs. The daemon cannot read the image itself where it runs as an account of its own
/// that the person's processes are hidden from; this login's account sees them. The image is
/// read off the API thread: a first read hashes the whole program.
async fn vouched(
    program: peer_facts::Process,
    process: &std::os::fd::OwnedFd,
) -> runtime_collab::wire::shell::VouchedProgram {
    let run = process
        .try_clone()
        .and_then(tilo_socket::peer::Pinned::from_pidfd);
    let exe = program.exe.clone();
    let image = match run {
        Ok(run) => tokio::task::spawn_blocking(move || {
            image_while_running(&exe, &run, peer_facts::image_of)
        })
        .await
        .ok()
        .flatten(),
        Err(error) => {
            tracing::warn!(%error, "API: a program's run could not be pinned; vouched with no image");
            None
        }
    };
    runtime_collab::wire::shell::VouchedProgram::api(program.exe, image)
}

/// The image `read` finds at `run`'s pid, kept only when it is `run`'s own running `exe`. The
/// pidfd keeps the pid from being reused while its process runs, so a run still alive after the
/// read proves the image was read from it; one that ended meanwhile, its pid perhaps another's,
/// is vouched for with no image, never with another's.
fn image_while_running(
    exe: &std::path::Path,
    run: &tilo_socket::peer::Pinned,
    read: impl FnOnce(u32) -> Option<(String, [u8; 32])>,
) -> Option<(String, [u8; 32])> {
    let image = read(run.pid())?;
    (run.alive() && std::path::Path::new(&image.0) == exe).then_some(image)
}

/// Tell a program at the API socket why it is not served, as the API answers a refusal, then let
/// it go.
async fn refuse(mut stream: tokio::net::UnixStream, why: &str) {
    use tokio::io::AsyncWriteExt as _;
    let body = serde_json::json!({"error": {"code": "not_allowed", "message": why}}).to_string();
    let reply = format!(
        "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    let told = tokio::time::timeout(std::time::Duration::from_secs(1), async {
        stream.write_all(reply.as_bytes()).await?;
        stream.shutdown().await?;
        // What the program sent is read to its end before the connection closes: closing on
        // unread bytes resets it, and the program would lose the answer before reading it.
        tokio::io::copy(&mut stream, &mut tokio::io::sink())
            .await
            .map(drop)
    })
    .await;
    if !matches!(told, Ok(Ok(()))) {
        tracing::debug!("a program refused at the API socket was not told why");
    }
}

/// Bind `path` and take its connections with `accept` on a thread named `name`, until the socket
/// drops.
fn taking<F, Taken>(path: &std::path::Path, name: &str, accept: F) -> std::io::Result<AppSocket>
where
    F: FnOnce(tokio::net::UnixListener, tokio::sync::oneshot::Receiver<()>) -> Taken
        + Send
        + 'static,
    Taken: std::future::Future<Output = ()>,
{
    let socket = seat::AppSocket::bind(path)?;
    let listener = socket.copy()?;
    let (stop, stopped) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::error!(%error, "the app socket takes no connection");
                    return;
                }
            };
            let listener = {
                let _inside = runtime.enter();
                match tokio::net::UnixListener::from_std(listener) {
                    Ok(listener) => listener,
                    Err(error) => {
                        tracing::error!(%error, "the app socket takes no connection");
                        return;
                    }
                }
            };
            let local = tokio::task::LocalSet::new();
            local.block_on(&runtime, accept(listener, stopped));
        })?;
    Ok(AppSocket {
        _socket: socket,
        stop: Some(stop),
        native: None,
    })
}

/// Take connections on `listener` until `stopped`, handing each to the daemon's identity service.
async fn hand_identity(
    listener: tokio::net::UnixListener,
    shell: runtime_collab::ShellClient,
    mut stopped: tokio::sync::oneshot::Receiver<()>,
) {
    loop {
        let stream = tokio::select! {
            _ = &mut stopped => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(error) => {
                    tracing::warn!(%error, "the identity socket did not take a connection");
                    continue;
                }
            },
        };
        let shell = shell.clone();
        tokio::task::spawn_local(async move {
            let connection = match stream.into_std() {
                Ok(connection) => std::os::fd::OwnedFd::from(connection),
                Err(error) => {
                    tracing::error!(%error, "an app's identity connection could not be handed over");
                    return;
                }
            };
            if let Err(error) = shell.hand_identity(connection).await {
                // Error, not warning: the app signs nothing for this, and the default session log
                // keeps errors only.
                tracing::error!(%error, "the device's daemon did not take an app's identity connection");
            }
        });
    }
}

/// Take connections on `listener` until `stopped`, handing each native part's link to the daemon
/// as the launch whose process made it.
async fn hand_native(
    listener: tokio::net::UnixListener,
    launches: Arc<Launches>,
    shell: runtime_collab::ShellClient,
    mut stopped: tokio::sync::oneshot::Receiver<()>,
) {
    loop {
        let stream = tokio::select! {
            _ = &mut stopped => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(error) => {
                    tracing::warn!(%error, "the native socket did not take a connection");
                    continue;
                }
            },
        };
        let (launches, shell) = (Arc::clone(&launches), shell.clone());
        tokio::task::spawn_local(async move {
            // The kernel names the process that connected: a launcher this session started for a
            // launch the daemon decided, or nothing any launch vouches for.
            let Some(pid) = stream
                .peer_cred()
                .ok()
                .and_then(|peer| peer.pid())
                .and_then(|pid| u32::try_from(pid).ok())
            else {
                tracing::error!("a native part's link names no process");
                return;
            };
            let Some(process) = tilo_app_launch::kept::pidfd(pid) else {
                tracing::error!(pid, "a native part's launcher ended as it connected");
                return;
            };
            let Some(ticket) = launches.ticket_of(pid) else {
                tracing::error!(
                    pid,
                    "a native part's link comes from no launch this session started"
                );
                return;
            };
            let Some((shell, ticket)) = launches.recorded_ticket(shell.generation(), ticket).await
            else {
                tracing::error!(
                    ticket,
                    "a native part's link is vouched for by no launch the daemon recorded"
                );
                return;
            };
            let connection = match stream.into_std() {
                Ok(connection) => std::os::fd::OwnedFd::from(connection),
                Err(error) => {
                    tracing::error!(%error, "a native part's link could not be handed over");
                    return;
                }
            };
            let app = runtime_collab::wire::shell::VouchedApp {
                ticket,
                process: 0,
                question_window: None,
            };
            if let Err(error) = shell.hand_native(connection, (app, process)).await {
                // Error, not warning: the part ends for this, and the default session log keeps
                // errors only.
                tracing::error!(ticket, %error, "the device's daemon did not take a native part's link");
            }
        });
    }
}

/// Take connections on `listener` until `stopped`, attesting and handing over each.
async fn accept(
    listener: tokio::net::UnixListener,
    launches: Arc<Launches>,
    shell: runtime_collab::ShellClient,
    mut stopped: tokio::sync::oneshot::Receiver<()>,
) {
    let services: Arc<dyn tilo_broker_core::services::LauncherServices> = launches.clone();
    loop {
        let stream = tokio::select! {
            _ = &mut stopped => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(error) => {
                    tracing::warn!(%error, "the app socket did not take a connection");
                    continue;
                }
            },
        };
        let (services, shell, launches) =
            (Arc::clone(&services), shell.clone(), Arc::clone(&launches));
        tokio::task::spawn_local(async move {
            let handed = match seat::attest(stream, services).await {
                seat::Attested::App {
                    connection,
                    mut app,
                    process,
                } => {
                    let name = format!("launch {}", app.ticket);
                    let Some((shell, ticket)) = launches
                        .recorded_ticket(shell.generation(), app.ticket)
                        .await
                    else {
                        // Error, not warning: the app ends for this, and its window says it
                        // could not open.
                        tracing::error!(
                            app = %name,
                            "an app's connection is vouched for by no launch the daemon recorded"
                        );
                        return;
                    };
                    app.ticket = ticket;
                    shell
                        .vouch(connection, Some((app, process)))
                        .await
                        .map_err(|error| (name, error))
                }
                seat::Attested::Unnamed(connection) => shell
                    .vouch(connection, None)
                    .await
                    .map_err(|error| (String::new(), error)),
                seat::Attested::Refused => return,
            };
            if let Err((app, error)) = handed {
                // Error, not warning: the app is about to end for this, and the default session
                // log keeps errors only.
                tracing::error!(%app, %error, "the device's daemon did not take an app's connection");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_test_env::SpawnUnderEnvLock as _;

    /// Several connections of the same real process can ask together. The
    /// first connection can disappear without making the others start over.
    #[tokio::test]
    async fn only_the_last_waiter_withdraws_a_program_question() {
        use std::os::unix::net::UnixStream;
        let (sender, person) = tilo_service::asks::channel();
        let programs = Programs::new(
            Some(sender),
            tilo_capabilities::device_answers::DeviceGrants::unkept(),
        );
        let (a, first) = UnixStream::pair().unwrap();
        let (_b, second) = UnixStream::pair().unwrap();
        let (c, third) = UnixStream::pair().unwrap();
        let (_d, fourth) = UnixStream::pair().unwrap();
        let run = peer_facts::facts(&first).unwrap().process().unwrap();
        let ask = |workspace| AgentRequest {
            workspace,
            destination: Some("Studio"),
            card: crate::agent_admission::Admission::new("Project", "Editor", None),
        };
        let mut one = Box::pin(programs.admit(&first, &run, None, Some(ask("a"))));
        let mut two = Box::pin(programs.admit(&second, &run, None, Some(ask("a"))));
        let mut three = Box::pin(programs.admit(&third, &run, None, Some(ask("b"))));
        let mut four = Box::pin(programs.admit(&fourth, &run, None, Some(ask("a"))));
        for pending in [&mut one, &mut two, &mut three, &mut four] {
            assert!(futures_util::poll!(pending).is_pending());
        }
        let [shared, other]: [tilo_service::Question; 2] = person.pending().try_into().unwrap();
        assert_eq!(person.workspace_of(&shared.handle).as_deref(), Some("a"));
        assert_eq!(person.workspace_of(&other.handle).as_deref(), Some("b"));
        drop((a, c));
        let (ended, left) = tokio::join!(one, three);
        assert!(ended.is_none() && left.is_none());
        assert_eq!(person.pending().as_slice(), std::slice::from_ref(&shared));
        assert!(!person.decline(&other.handle));
        assert!(person.answer(
            &shared.handle,
            tilo_service::Answer {
                choice: Some(1),
                ..Default::default()
            }
        ));
        let (two, four) = tokio::join!(two, four);
        let granted = [two.unwrap().unwrap(), four.unwrap().unwrap()];
        assert!(granted.contains(&Some(Preset::Contributor)));
        assert!(
            granted.contains(&None),
            "a preset reaches the workspace once"
        );
        assert!(person.pending().is_empty());
    }

    /// When another asker replaces a card, disconnecting the earlier program
    /// cannot withdraw the newer card, even if both have the same handle.
    #[tokio::test]
    async fn closing_a_program_leaves_the_replacement_prompt_alone() {
        let (sender, person) = tilo_service::asks::channel();
        let programs = Programs::new(
            Some(sender.clone()),
            tilo_capabilities::device_answers::DeviceGrants::unkept(),
        );
        let (client, stream) = std::os::unix::net::UnixStream::pair().unwrap();
        let run = peer_facts::facts(&stream).unwrap().process().unwrap();
        let mut wait = Box::pin(programs.admit(&stream, &run, None, None));
        assert!(futures_util::poll!(&mut wait).is_pending());
        let mut replacement = person.pending().pop().unwrap();
        replacement.label = "Another program".into();
        let newer = sender.ask(replacement.clone());
        drop(client);
        assert!(wait.await.is_none());
        assert_eq!(
            person.pending().as_slice(),
            std::slice::from_ref(&replacement)
        );
        assert!(person.decline(&replacement.handle));
        assert!(newer.await.is_none());
    }

    /// The programs a session starts itself for the person (the files service) act as them
    /// without a question, and the same session asks about every other program of the login.
    #[test]
    fn a_program_the_session_started_is_handed_over_without_a_question() {
        let programs = Programs::new(
            None,
            tilo_capabilities::device_answers::DeviceGrants::unkept(),
        );
        let (_client, stream) = std::os::unix::net::UnixStream::pair().unwrap();
        let run = peer_facts::facts(&stream).unwrap().process().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let other = runtime.block_on(programs.admit(&stream, &run, None, None));
        assert!(
            matches!(other, Some(Err(_))),
            "a program this session did not start is not: {other:?}"
        );
        programs.started_here(&run.exe);
        let admitted = runtime.block_on(programs.admit(&stream, &run, None, None));
        assert!(
            matches!(admitted, Some(Ok(None))),
            "the program this session started is handed over: {admitted:?}"
        );
    }

    /// A run that ends while its image is read, its pid then another process's, is vouched for
    /// with no image: never with the image of whatever runs at that pid now.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_run_that_ends_during_its_image_read_is_vouched_with_no_image() {
        let pin = |child: &std::process::Child| {
            let pid = rustix::process::Pid::from_raw(child.id().cast_signed()).unwrap();
            let pidfd =
                rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()).unwrap();
            tilo_socket::peer::Pinned::from_pidfd(pidfd).unwrap()
        };
        let exe = std::fs::read_link("/proc/self/exe").unwrap();
        let read = |pid: u32| {
            let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
            Some((path.display().to_string(), [7_u8; 32]))
        };
        let mut sleeper = std::process::Command::new("sleep")
            .arg("30")
            .spawn_locked()
            .unwrap();
        let sleep = std::fs::read_link(format!("/proc/{}/exe", sleeper.id())).unwrap();
        let run = pin(&sleeper);
        assert_eq!(
            image_while_running(&sleep, &run, read).map(|image| image.0),
            Some(sleep.display().to_string()),
            "a run still going after the read is vouched with its image"
        );
        assert_eq!(
            image_while_running(&exe, &run, read),
            None,
            "an image of another program than the one admitted is not vouched for"
        );
        let ended = image_while_running(&sleep, &run, |_| {
            // The run ends and is reaped mid-read, and a new process, even one of the same
            // program, takes its pid: the read finds that process's image.
            sleeper.kill().unwrap();
            sleeper.wait().unwrap();
            Some((sleep.display().to_string(), [9_u8; 32]))
        });
        assert_eq!(
            ended, None,
            "a run that ended during the read is vouched with no image"
        );
    }
}
