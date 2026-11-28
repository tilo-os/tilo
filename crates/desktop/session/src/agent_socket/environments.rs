//! The socket of each confined environment open on this login.
//!
//! The session's own socket serves only programs in the session's namespaces, so
//! nothing inside a `ush` guest reaches it. When `ush` opens an environment it
//! asks the session, on that socket, for a socket of the environment's own
//! ([`runtime_portal::environment_socket`]): the request passes the socket's kernel
//! peer checks like any other connection, so it comes from a program of this
//! login outside every sandbox. The session binds a fresh socket for the
//! environment, beside its own socket, and answers its path; `ush` binds that
//! socket into the environment alone, at
//! [`tilo_paths::login::GUEST_AGENT_SOCKET`].
//!
//! A program connecting to an environment's socket is handed to the daemon as
//! an agent of that environment, working in the environment's workspace rather
//! than the one in front of the person. Being reachable only inside the
//! environment is what authenticates it, and the kernel says so too: only a
//! process of this account descending from the process that owns the socket's
//! lease (the environment's own `ush`) is taken there, so neither a program of
//! the login outside the environment nor one in another environment is. The
//! person's yes still decides each program, kept per environment.
//!
//! The connection the request came on is the socket's lease: when it closes (the
//! environment ended, or its `ush` did) the socket is removed.

use std::io::{self, Read as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use crate::i18n::t;
use runtime_portal::environment_socket::{Reply, Request};
use tilo_session_core::desktop::state::DesktopHandle;

use super::{Entrance, PeerRefusal};

/// How often an environment waiting for the loop looks for its answer.
const ASK_EVERY: Duration = Duration::from_millis(50);

/// How long an environment waits for the loop to say where it works.
const WAIT: Duration = Duration::from_secs(30);

/// Environments with a socket open at once; more are refused one.
const MAX_ENVIRONMENTS: usize = 64;

/// A confined environment with a socket open.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Environment {
    /// Its id on this device, `<workspace>/<record>`.
    pub(super) id: String,
    /// What the person calls it, and what their yes to a program in it is kept by.
    pub(super) name: String,
    /// The workspace its programs work in, by id.
    pub(super) workspace: String,
    /// Its socket's number among those this session opened: what its agent sessions end by.
    socket: u64,
    /// The process that owns the socket's lease, and when it started: only its
    /// descendants are served here.
    owner: u32,
    owner_start: Option<u64>,
}

impl Environment {
    /// Whether `pid` runs inside this environment: a descendant of the
    /// process that owns its lease, while that process is the one that asked.
    fn contains(&self, pid: u32) -> bool {
        self.owner_start.is_some()
            && start_time(self.owner) == self.owner_start
            && descends_from(pid, self.owner)
    }

    /// The environment as an agent session that came in at its socket names it.
    pub(super) fn entered(&self) -> crate::agent_sessions::Entered {
        crate::agent_sessions::Entered {
            socket: self.socket,
            id: self.id.clone(),
            name: self.name.clone(),
        }
    }
}

/// The workspace `asked` names on the person's shell, when the person may let
/// an agent of theirs work there: they are one of its people, and not blocked
/// in it. `None` asks for the workspace in front of them. Its id and its name.
///
/// # Errors
/// The reason, as the client is told: no workspace is in front, or the one
/// asked for is not one the person may let an agent into (or not on this
/// shell, which is told the same, so a client learns nothing of the shell).
fn workspace(
    handle: &DesktopHandle,
    person: &str,
    asked: Option<&str>,
) -> Result<(String, String), String> {
    let Some(asked) = asked else {
        return handle
            .read(|tree| {
                tree.active_workspace().map(|workspace| {
                    (
                        workspace.id().to_string(),
                        tilo_session_core::desktop::names::workspace(&workspace.name),
                    )
                })
            })
            .ok_or_else(|| t("agent-environment-no-workspace"));
    };
    handle
        .read(|tree| {
            tree.workspaces
                .iter()
                .find(|workspace| workspace.id().to_string() == asked)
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
        })
        .ok_or_else(|| t("agent-environment-workspace-refused"))
}

/// An environment's socket asked for, waiting for the loop to say where its
/// programs work.
pub(super) struct Opening {
    request: Request,
    decide: tokio::sync::oneshot::Sender<Result<(String, String), String>>,
}

/// The loop's side of the environments' sockets: the sockets asked for.
pub(super) struct Sockets {
    asked: Receiver<Opening>,
    opener: Opener,
}

/// What a connection's thread opens an environment's socket with.
#[derive(Clone)]
pub(super) struct Opener {
    asks: Sender<Opening>,
    /// Where the environments' sockets are bound: beside the session's own.
    directory: Arc<Path>,
    open: Arc<AtomicUsize>,
    /// The sockets opened so far: each one's number.
    sockets: Arc<AtomicU64>,
}

impl Sockets {
    /// The sockets of environments, bound under `directory`. A socket left there
    /// by a session that ended is nobody's: this session's socket is bound, so
    /// none other of this login serves there.
    pub(super) fn new(directory: PathBuf) -> Self {
        if let Ok(entries) = std::fs::read_dir(&directory) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path
                    .extension()
                    .is_some_and(|extension| extension == "sock")
                    && let Err(error) = std::fs::remove_file(&path)
                {
                    tracing::warn!(%error, path = %path.display(), "an ended session's environment socket was not removed");
                }
            }
        }
        let (asks, asked) = std::sync::mpsc::channel();
        Self {
            asked,
            opener: Opener {
                asks,
                directory: directory.into(),
                open: Arc::new(AtomicUsize::new(0)),
                sockets: Arc::new(AtomicU64::new(0)),
            },
        }
    }

    pub(super) fn opener(&self) -> Opener {
        self.opener.clone()
    }

    /// Say where each environment asking for a socket works: the workspace its
    /// `ush` named, when the person may let an agent into it, else the one in
    /// front of them.
    pub(super) fn follow(&self, handle: &DesktopHandle, person: &str) {
        while let Ok(opening) = self.asked.try_recv() {
            let answer = workspace(handle, person, opening.request.workspace.as_deref());
            let _ = opening.decide.send(answer);
        }
    }
}

/// The environment `request` named asks, on `stream` from `owner`, for a
/// socket of its own: open it, and keep it open until `stream` closes. Runs on
/// a thread of its own for the environment's life.
pub(super) fn open(mut stream: UnixStream, request: Request, owner: u32, entrance: Entrance) {
    let opener = entrance.environments.clone();
    if opener.open.fetch_add(1, Ordering::Relaxed) >= MAX_ENVIRONMENTS {
        opener.open.fetch_sub(1, Ordering::Relaxed);
        answer(
            &mut stream,
            &Reply::Refused {
                reason: "the session serves as many environments' sockets as it takes".to_owned(),
            },
        );
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("tilo-agent-environment".into())
        .spawn(move || {
            let opener = entrance.environments.clone();
            keep_open(stream, &request, owner, &entrance);
            opener.open.fetch_sub(1, Ordering::Relaxed);
        });
    if let Err(error) = spawned {
        opener.open.fetch_sub(1, Ordering::Relaxed);
        tracing::warn!(%error, "an environment's socket could not be opened");
    }
}

/// Open `request`'s socket, take its connections, and remove it once `stream` closes.
fn keep_open(mut stream: UnixStream, request: &Request, owner: u32, entrance: &Entrance) {
    let opener = &entrance.environments;
    let (workspace, _) = match where_it_works(&stream, request, opener, entrance) {
        Ok(found) => found,
        Err(reason) => {
            tracing::info!(environment = %request.environment, %reason, "an environment's socket is refused");
            answer(&mut stream, &Reply::Refused { reason });
            return;
        }
    };
    let path = opener.directory.join(format!(
        "{:016x}.sock",
        uuid::Uuid::new_v4().as_u64_pair().0
    ));
    let listener = match crate::sockets::bind_private(&path).and_then(|listener| {
        listener.set_nonblocking(true)?;
        Ok(listener)
    }) {
        Ok(listener) => listener,
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "an environment's socket could not be bound");
            answer(
                &mut stream,
                &Reply::Refused {
                    reason: "the session could not open a socket for this environment".to_owned(),
                },
            );
            return;
        }
    };
    let socket = opener
        .sockets
        .fetch_add(1, Ordering::Relaxed)
        .saturating_add(1);
    let environment = Arc::new(Environment {
        id: request.environment.clone(),
        name: request.name.clone(),
        workspace: workspace.clone(),
        socket,
        owner,
        owner_start: start_time(owner),
    });
    tracing::info!(
        environment = %environment.id,
        %workspace,
        path = %path.display(),
        "an environment's socket is open"
    );
    answer(
        &mut stream,
        &Reply::Opened {
            path: path.clone(),
            workspace,
        },
    );
    serve(&stream, &listener, &environment, entrance);
    drop(listener);
    if let Err(error) = std::fs::remove_file(&path) {
        tracing::warn!(%error, path = %path.display(), "an ended environment's socket was not removed");
    }
    // The agents that came in at it end with it.
    if entrance.sessions.stop_environment(socket) {
        (entrance.wake)();
    }
    tracing::info!(environment = %environment.id, "an environment's socket is closed");
}

/// Where the environment `request` names works, as the loop decides on its
/// pass; the reason when it may not have a socket, or `stream`, its lease,
/// closed while it waited.
fn where_it_works(
    stream: &UnixStream,
    request: &Request,
    opener: &Opener,
    entrance: &Entrance,
) -> Result<(String, String), String> {
    let (decide, mut decided) = tokio::sync::oneshot::channel();
    opener
        .asks
        .send(Opening {
            request: request.clone(),
            decide,
        })
        .map_err(|_| "this session is ending".to_owned())?;
    (entrance.wake)();
    let asked = std::time::Instant::now();
    loop {
        match decided.try_recv() {
            Ok(answer) => return answer,
            Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                return Err("this session is ending".to_owned());
            }
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {}
        }
        if asked.elapsed() > WAIT || !tilo_mcp::session_api::client_connected(stream) {
            return Err("the environment left before its socket opened".to_owned());
        }
        std::thread::sleep(ASK_EVERY);
    }
}

/// Write `reply` on the lease.
fn answer(stream: &mut UnixStream, reply: &Reply) {
    if let Err(error) = stream.write_all(&reply.line()) {
        // Its closed lease closes any socket it was given.
        tracing::info!(%error, "an environment left before its answer");
    }
}

/// Take `environment`'s socket `listener`'s connections until `lease` closes:
/// each process of the environment that connects is taken in as its agent;
/// anything else is refused.
fn serve(
    lease: &UnixStream,
    listener: &UnixListener,
    environment: &Arc<Environment>,
    entrance: &Entrance,
) {
    let mut ended = [0_u8; 64];
    loop {
        let mut fds = [
            libc::pollfd {
                fd: lease.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: two live pollfds, for descriptors this thread keeps open for
        // the whole call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            tracing::warn!(%error, "an environment's socket stopped waiting");
            return;
        }
        let [lease_ready, socket_ready] = fds;
        if lease_ready.revents != 0 {
            // The lease says nothing more: anything but its end is ignored.
            match (&*lease).read(&mut ended) {
                Ok(0) => return,
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    tracing::info!(%error, environment = %environment.id, "an environment's lease failed, so its socket closes");
                    return;
                }
            }
        }
        if socket_ready.revents != 0 {
            accept(listener, environment, entrance);
        }
    }
}

/// Accept what is waiting at `environment`'s socket.
fn accept(listener: &UnixListener, environment: &Arc<Environment>, entrance: &Entrance) {
    loop {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                tracing::warn!(%error, "accepting at an environment's socket failed");
                return;
            }
        };
        let admitted = super::identify(&stream).and_then(|facts| {
            let pid = facts.pid.ok_or(PeerRefusal::Unidentified)?;
            environment_decision(facts.uid, pid, environment)?;
            facts.process().ok_or(PeerRefusal::Unidentified)
        });
        match admitted {
            // A program inside an environment is an agent of the environment, or nothing.
            Ok(program) => {
                let (environment, entrance) = (Arc::clone(environment), entrance.clone());
                let started = std::thread::Builder::new()
                    .name("tilo-agent-entering".into())
                    .spawn(move || {
                        if let Ok(first) = super::first_line(&stream) {
                            entrance.arrive(stream, &first, program, Some(environment));
                        }
                    });
                if let Err(error) = started {
                    tracing::warn!(%error, "an environment's socket could not take a connection");
                }
            }
            Err(refusal) => {
                tracing::info!(?refusal, environment = %environment.id, "a connection to an environment's socket is refused");
                super::refuse(stream, refusal.message());
            }
        }
    }
}

/// Decide one connection at `environment`'s socket from its peer's facts: this
/// session's account, in a process of that environment.
pub(super) fn environment_decision(
    peer_uid: u32,
    pid: u32,
    environment: &Environment,
) -> Result<(), PeerRefusal> {
    if peer_uid != rustix::process::geteuid().as_raw() {
        return Err(PeerRefusal::OtherAccount);
    }
    if !environment.contains(pid) {
        return Err(PeerRefusal::OutsideEnvironment);
    }
    Ok(())
}

/// Whether `pid` descends from `ancestor`, by the parents `/proc` names: a
/// process is not its own descendant.
fn descends_from(pid: u32, ancestor: u32) -> bool {
    /// Deeper than any guest's process tree, and short of a loop.
    const DEPTH: usize = 128;
    let mut current = pid;
    for _ in 0..DEPTH {
        let Some(parent) = parent_of(current) else {
            return false;
        };
        if parent == ancestor {
            return true;
        }
        if parent <= 1 || parent == current {
            return false;
        }
        current = parent;
    }
    false
}

/// The fields of `/proc/<pid>/stat` after its command: the state first.
fn stat_fields(pid: u32) -> Option<Vec<String>> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command is parenthesised and may contain spaces and parentheses.
    let rest = stat.rsplit_once(") ")?.1;
    Some(rest.split_whitespace().map(str::to_owned).collect())
}

/// The process that started `pid`.
fn parent_of(pid: u32) -> Option<u32> {
    tilo_failure::ignored!(
        "a stat field that is no number names no parent",
        stat_fields(pid)?.get(1)?.parse().ok()
    )
}

/// When `pid` started, in clock ticks since boot: what tells it from a later
/// process given the same number.
fn start_time(pid: u32) -> Option<u64> {
    tilo_failure::ignored!(
        "a stat field that is no number names no process start",
        stat_fields(pid)?.get(19)?.parse().ok()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(owner: u32) -> Environment {
        Environment {
            id: "Dev.Box".into(),
            name: "Dev box".into(),
            workspace: "w1".into(),
            socket: 1,
            owner,
            owner_start: start_time(owner),
        }
    }

    #[test]
    fn only_a_descendant_of_the_environments_holder_is_inside_it() {
        use tilo_test_env::SpawnUnderEnvLock as _;
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn_locked()
            .expect("a child process");
        let own = std::process::id();
        assert!(environment(own).contains(child.id()), "a child is inside");
        assert!(!environment(own).contains(own), "the owner itself is not");
        assert!(
            !environment(child.id()).contains(own),
            "nor is the process that started the owner"
        );
        let peer = rustix::process::geteuid().as_raw();
        assert_eq!(
            environment_decision(peer, child.id(), &environment(own)),
            Ok(())
        );
        assert_eq!(
            environment_decision(peer, own, &environment(child.id())),
            Err(PeerRefusal::OutsideEnvironment)
        );
        let other = rustix::process::geteuid().as_raw().saturating_add(1);
        assert_eq!(
            environment_decision(other, child.id(), &environment(own)),
            Err(PeerRefusal::OtherAccount)
        );
        let _ = child.kill();
        let _ = child.wait();
        let gone = Environment {
            owner_start: Some(0),
            ..environment(own)
        };
        assert!(
            !gone.contains(std::process::id()),
            "an owner whose start differs is another process given the same number"
        );
    }
}
