//! Coding agents in confined environments: each environment `ush` opens asks the session for a
//! socket of its own, and a program inside it is served there as an agent of that environment,
//! working in the environment's workspace rather than the one in front of the person. Every
//! connection the person lets in is shown as an agent session of its workspace, named by the
//! client's label, with the environment it came in by beside it. The person's yes covers the one
//! run of the program they were asked about; an agent key the person gave lets every run that
//! presents it in.
//!
//! The environments here are this test's own processes, as `ush` is the person's: a process asks
//! for the socket through the production request ([`runtime_portal::environment_socket`]) and keeps
//! its lease, and the programs inside it are processes it starts. A program outside that process
//! tree, the test itself or a program of another environment, is refused at the socket.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use runtime_portal::environment_socket::{self, Request};
use serde_json::{Map, Value, json};
use tilo_compositor::OutputConfig;
use tilo_desktop_model::WorkspaceId;
use tilo_session::{AppSocket, Options, Session};
use tilo_session_core::desktop::verbs::CHROME_RESOURCE;
use tilo_test_env::DiesWithTheTest as _;
use tilo_test_env::SpawnUnderEnvLock as _;

use crate::common::{
    HEIGHT, WIDTH, allowed_for, on_its_daemon_with, person_answers, person_asked, private_home,
    wait_for,
};

/// The label the clients here give themselves.
const CLIENT: &str = "Claude Code";

/// One session at a time in this process: sessions started side by side in one test process wait
/// on each other, so these take turns.
static ONE_SESSION: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// What this test's own processes are, when it starts itself as one of them.
const ROLE: &str = "TILO_TEST_AGENT_SESSION_ROLE";

/// A process of this test's, started as the role [`ROLE`] names: an environment keeping its
/// socket, or a program inside one. Run as a test of its own, it does nothing.
#[test]
fn program() {
    match std::env::var(ROLE).as_deref() {
        Ok("environment") => environment(),
        Ok("client") => client(),
        _ => {}
    }
}

/// An environment, as `ush` opens one: ask the session for its socket, say where it is, start the
/// program inside it, and keep the lease until told to end (this process's input closes).
fn environment() {
    let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let socket = PathBuf::from(var("SOCKET").expect("the session's socket"));
    let request = Request::new(
        &var("ENVIRONMENT").expect("the environment"),
        &var("ENVIRONMENT_NAME").expect("its name"),
        var("ENVIRONMENT_WORKSPACE").as_deref(),
    );
    let lease = match environment_socket::open(&socket, &request) {
        Ok(lease) => lease,
        Err(error) => {
            say("REFUSED", &error.to_string());
            ended();
            return;
        }
    };
    say("SOCKET", &lease.path().display().to_string());
    let target = match var("CLIENT_TARGET").as_deref() {
        None => {
            ended();
            return;
        }
        Some("own") => lease.path().to_path_buf(),
        Some(other) => PathBuf::from(other),
    };
    let mut inside = start("client", &[("TARGET", target.display().to_string())], true);
    inside.wait().expect("the program inside ends");
    drop(lease);
}

/// A coding agent's program: connect to `TARGET`, introduce itself as `CLIENT_NAME` (asking for
/// `ASK_WORKSPACE`, when named), say what the socket answered, and stay until told to end.
fn client() {
    let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let target = var("TARGET").expect("where to connect");
    let stream = match UnixStream::connect(&target) {
        Ok(stream) => stream,
        Err(error) => {
            say("UNREACHABLE", &error.to_string());
            ended();
            return;
        }
    };
    let workspace = var("ASK_WORKSPACE");
    let answers = introduce(
        &stream,
        &var("CLIENT_NAME").unwrap_or_else(|| CLIENT.to_owned()),
        workspace.as_deref(),
        var("KEY").as_deref(),
    );
    for answer in answers {
        say("ANSWER", &answer.to_string());
    }
    ended();
}

/// Introduce a client named `name` on `stream`, asking for `workspace` and presenting the agent
/// key `key`, and list what it may do once it is served. The answers it read.
fn introduce(
    stream: &UnixStream,
    name: &str,
    workspace: Option<&str>,
    key: Option<&str>,
) -> Vec<Value> {
    stream
        .set_read_timeout(Some(tilo_test_env::hang_bound()))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut capabilities = json!({});
    if let Some(workspace) = workspace {
        capabilities["experimental"]["so.tilo"]["workspace"] = json!(workspace);
    }
    if let Some(key) = key {
        capabilities["experimental"]["so.tilo"]["key"] = json!(key);
    }
    let mut read = Vec::new();
    for ask in [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": capabilities,
                "clientInfo": {"name": name, "version": "2.1"}
            }
        }),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
    ] {
        // A socket that refuses closes at once, and can close before this ask reaches it: the
        // write then fails, and the reason it gave is already on the connection. What the socket
        // answered is read either way, so a refusal that came early is still the answer.
        let asked = writer.write_all(format!("{ask}\n").as_bytes()).is_ok();
        let Some(id) = ask.get("id") else {
            continue;
        };
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return read,
                Ok(_) => {
                    let answer: Value = serde_json::from_str(&line).unwrap();
                    let refused = answer.get("error").is_some();
                    // The daemon may say something of its own that answers no ask: only this
                    // ask's answer, or why it is refused, is what the client read.
                    if !refused && answer.get("id") != Some(id) {
                        continue;
                    }
                    read.push(answer);
                    if refused || !asked {
                        return read;
                    }
                    break;
                }
            }
        }
    }
    read
}

/// One line for the test that started this process: `what`, then the rest.
fn say(what: &str, rest: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{what} {rest}").unwrap();
    out.flush().unwrap();
}

/// Wait until the test closes this process's input.
fn ended() {
    let mut rest = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut rest);
}

/// This test's program started as `role`, with `vars`; its output this process's own when
/// `inherit`, else read by the test.
fn start(role: &str, vars: &[(&str, String)], inherit: bool) -> Child {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "agent_environments::program",
            "--nocapture",
            "--test-threads",
            "1",
            "-q",
        ])
        .env(ROLE, role)
        .stderr(Stdio::inherit())
        // The environment's program ends with the test, however the test ends: a program the
        // test's own output reaches must not outlive the run either.
        .dies_with_the_test();
    for (name, value) in vars {
        command.env(name, value);
    }
    if inherit {
        command.stdin(Stdio::inherit()).stdout(Stdio::inherit());
    } else {
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
    }
    command.spawn_locked().unwrap()
}

/// A headless session on a device daemon of its own, with the login's agent socket at `root` and
/// the person's side of its questions. Two workspaces are the person's: Studio, where the
/// environments here work, and Garden, in front.
fn session(root: &Path) -> (Session, tilo_service::AskReceiver, PathBuf) {
    session_keyed(root, None)
}

/// [`session`], started with the agent key the person gives at `key`, when it names one.
fn session_keyed(
    root: &Path,
    key: Option<PathBuf>,
) -> (Session, tilo_service::AskReceiver, PathBuf) {
    let socket = root.join("agent.sock");
    let (asks, questions) = person_asked();
    let mut session = on_its_daemon_with(
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
        |_device| Options {
            asks: Some((asks, questions.clone())),
            collab: false,
            state: Some(root.join("state")),
            test_control: Some(root.join("test-control.sock")),
            app_socket: AppSocket::At(root.join("app_wire.sock")),
            agent_socket: Some(socket.clone()),
            agent_key: key.clone(),
            ..Options::default()
        },
    );
    wait_for(&mut session, "a workspace in front", |session| {
        session.handle().read(|tree| {
            tree.active_workspace()
                .map(tilo_desktop_model::Workspace::id)
        })
    });
    make_workspace(&mut session, "Studio");
    make_workspace(&mut session, "Garden");
    (session, questions, socket)
}

/// Make a workspace the person's, called `name`, and wait until this shell shows it.
fn make_workspace(session: &mut Session, name: &str) {
    let arguments = Map::from_iter([("name".to_owned(), json!(name))]);
    session
        .invoke(CHROME_RESOURCE, "new-workspace", &arguments)
        .expect("the session makes a workspace");
    wait_for(session, format!("the workspace “{name}”"), |session| {
        workspace_named(session, name)
    });
}

/// The id of the workspace this shell shows as `name`, once the person is its member: the
/// workspace's own policy has reached this shell.
fn workspace_named(session: &Session, name: &str) -> Option<String> {
    session.handle().read(|tree| {
        tree.workspaces
            .iter()
            .find(|workspace| {
                tilo_session_core::desktop::names::workspace(&workspace.name) == name
                    && workspace.policy.owner().is_some()
            })
            .map(|workspace| workspace.id().to_string())
    })
}

/// An environment of this test's: the process keeping its socket, and what it and the program
/// inside it said.
struct Environment {
    child: Child,
    said: mpsc::Receiver<(String, String)>,
}

impl Environment {
    /// Open the environment `id` at `socket`, called `name`, working in `workspace` (`None` for the
    /// workspace in front), with a program inside it connecting to `target` (`own`, its own socket,
    /// or another's path; none when `None`), asking for `asked`.
    fn open(
        socket: &Path,
        id: &str,
        name: &str,
        workspace: Option<&str>,
        client: Option<(&str, &str)>,
    ) -> Self {
        Self::asking(socket, id, name, workspace, client, None)
    }

    /// [`Self::open`], its program presenting the agent key `key`.
    fn keyed(socket: &Path, id: &str, name: &str, workspace: Option<&str>, key: &str) -> Self {
        Self::with(
            socket,
            (id, name, workspace),
            Some((CLIENT, "own")),
            None,
            Some(key),
        )
    }

    fn asking(
        socket: &Path,
        id: &str,
        name: &str,
        workspace: Option<&str>,
        client: Option<(&str, &str)>,
        asked: Option<&str>,
    ) -> Self {
        Self::with(socket, (id, name, workspace), client, asked, None)
    }

    fn with(
        socket: &Path,
        (id, name, workspace): (&str, &str, Option<&str>),
        client: Option<(&str, &str)>,
        asked: Option<&str>,
        key: Option<&str>,
    ) -> Self {
        let mut vars = vec![
            ("SOCKET", socket.display().to_string()),
            ("ENVIRONMENT", id.to_owned()),
            ("ENVIRONMENT_NAME", name.to_owned()),
            (
                "ENVIRONMENT_WORKSPACE",
                workspace.unwrap_or_default().to_owned(),
            ),
            ("ASK_WORKSPACE", asked.unwrap_or_default().to_owned()),
            ("KEY", key.unwrap_or_default().to_owned()),
        ];
        if let Some((name, target)) = client {
            vars.push(("CLIENT_NAME", name.to_owned()));
            vars.push(("CLIENT_TARGET", target.to_owned()));
        }
        let mut child = start("environment", &vars, false);
        let stdout = child.stdout.take().unwrap();
        let (tell, said) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Some((what, rest)) = line.split_once(' ')
                    && matches!(what, "SOCKET" | "REFUSED" | "ANSWER" | "UNREACHABLE")
                {
                    let _ = tell.send((what.to_owned(), rest.to_owned()));
                }
            }
        });
        Self { child, said }
    }

    /// The next thing it says, while the session runs.
    #[track_caller]
    fn next(&self, session: &mut Session) -> (String, String) {
        wait_for(session, "the environment to say something", |_| {
            self.said.try_recv().ok()
        })
    }

    /// Where its socket is.
    #[track_caller]
    fn socket(&self, session: &mut Session) -> PathBuf {
        let (what, rest) = self.next(session);
        assert_eq!(what, "SOCKET", "the environment's socket opened: {rest}");
        PathBuf::from(rest)
    }

    /// The next answer its program read.
    #[track_caller]
    fn answer(&self, session: &mut Session) -> Value {
        let (what, rest) = self.next(session);
        assert_eq!(what, "ANSWER", "the program was answered: {rest}");
        serde_json::from_str(&rest).unwrap()
    }

    /// What it or its program said, if anything yet.
    fn next_said(&self) -> Option<String> {
        self.said
            .try_recv()
            .ok()
            .map(|(what, rest)| format!("{what} {rest}"))
    }

    /// End it, and its program: what ending the environment does.
    fn end(mut self) {
        drop(self.child.stdin.take());
        self.child.wait().expect("the environment ends");
    }
}

/// A program of the person's login, outside every environment, at `socket`: its answers, read
/// while the session runs, and its leaving.
struct Program {
    answers: mpsc::Receiver<Vec<Value>>,
    leave: mpsc::Sender<()>,
    ended: std::thread::JoinHandle<()>,
}

impl Program {
    fn connect(socket: &Path, workspace: Option<&str>) -> Self {
        let socket = socket.to_path_buf();
        let workspace = workspace.map(str::to_owned);
        let (tell, answers) = mpsc::channel();
        let (leave, staying) = mpsc::channel::<()>();
        let ended = std::thread::spawn(move || {
            let stream = UnixStream::connect(&socket).expect("the socket");
            let read = introduce(&stream, CLIENT, workspace.as_deref(), None);
            let _ = tell.send(read);
            let _ = staying.recv_timeout(tilo_test_env::hang_bound());
        });
        Self {
            answers,
            leave,
            ended,
        }
    }

    #[track_caller]
    fn answers(&self, session: &mut Session) -> Vec<Value> {
        wait_for(session, "the program's answers", |_| {
            self.answers.try_recv().ok()
        })
    }

    fn end(self) {
        let _ = self.leave.send(());
        let _ = self.ended.join();
    }

    /// What it was answered, if anything yet.
    fn next_answer(&self) -> Option<String> {
        self.answers
            .try_recv()
            .ok()
            .map(|answers| format!("{answers:?}"))
    }
}

/// A client started as its own program at `program`, connecting to `target`: what it was answered,
/// and its leaving.
struct Client {
    child: Child,
    answers: mpsc::Receiver<Value>,
}

impl Client {
    /// Start `program` as a client introducing itself as `name`, connecting to `target`.
    fn start(program: &Path, target: &Path, name: &str) -> Self {
        let vars = [
            ("TARGET", target.display().to_string()),
            ("CLIENT_NAME", name.to_owned()),
        ];
        let mut command = Command::new(program);
        command
            .args([
                "--exact",
                "agent_environments::program",
                "--nocapture",
                "--test-threads",
                "1",
                "-q",
            ])
            .env(ROLE, "client")
            .stderr(Stdio::inherit())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .dies_with_the_test();
        for (name, value) in &vars {
            command.env(name, value);
        }
        let mut child = command.spawn_locked().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tell, answers) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Some(("ANSWER", rest)) = line.split_once(' ') {
                    let _ = tell.send(serde_json::from_str(rest).unwrap());
                }
            }
        });
        Self { child, answers }
    }

    /// Its next answer, while the session runs.
    #[track_caller]
    fn answer(&self, session: &mut Session) -> Value {
        wait_for(session, "the program's answer", |_| {
            self.answers.try_recv().ok()
        })
    }

    fn end(mut self) {
        drop(self.child.stdin.take());
        self.child.wait().expect("the program ends");
    }

    /// What it was answered, if anything yet.
    fn next_answer(&self) -> Option<String> {
        self.answers
            .try_recv()
            .ok()
            .map(|answer| answer.to_string())
    }
}

/// The message a refused client read.
fn refusal(answer: &Value) -> Option<&str> {
    answer.pointer("/error/message").and_then(Value::as_str)
}

/// This test's own program, as the kernel names it to the session.
fn program_path() -> PathBuf {
    std::fs::canonicalize(std::env::current_exe().expect("this test's program"))
        .expect("the program's path")
}

/// The question the person is asked, unless the program was answered first: what it was told is
/// then the failure, rather than a wait that runs out.
#[track_caller]
fn asked_unless(
    session: &mut Session,
    questions: &tilo_service::AskReceiver,
    told: &mut dyn FnMut() -> Option<String>,
) -> tilo_service::Question {
    enum First {
        Asked(tilo_service::Question),
        Told(String),
    }
    let first = wait_for(
        session,
        "the person's question or the program's answer",
        |_| {
            if let Some(told) = told() {
                return Some(First::Told(told));
            }
            let pending = questions.pending();
            (pending.len() == 1)
                .then(|| First::Asked(pending.into_iter().next().expect("exactly one waits")))
        },
    );
    match first {
        First::Asked(question) => question,
        First::Told(told) => panic!("the program was answered before the person was asked: {told}"),
    }
}

/// The person allows the question up for this session: the first answer that lasts beyond one
/// connection.
#[track_caller]
fn allow_for_the_session(session: &mut Session) {
    person_answers(session, allowed_for(1));
}

/// The person declines the question asked under `handle`.
#[track_caller]
fn decline(
    session: &mut Session,
    questions: &tilo_service::AskReceiver,
    shown: &tilo_service::Question,
) {
    assert!(questions.decline(&shown.handle), "the question waits");
    session.step(Duration::from_millis(1)).expect("step");
}

/// The agent sessions at the person's agent socket, as their shell lists them: each one's id, how
/// the shell names it, the workspace it works in, and the environment it came in by (empty for a
/// program of the session's own socket).
fn agent_sessions(session: &Session) -> Vec<(String, String, String, String)> {
    session
        .read("session:agents")
        .and_then(|agents| agents.get("sessions").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|agent| {
            let text = |field: &str| agent[field].as_str().unwrap_or_default().to_owned();
            (
                text("key"),
                text("name"),
                text("doing"),
                text("environment"),
            )
        })
        .collect()
}

/// The sessions the shell calls `name`, from the environment `environment` (empty for a program
/// of the session's own socket): every connection of one client is called the same.
fn sessions_named(
    session: &Session,
    name: &str,
    environment: &str,
) -> Vec<(String, String, String, String)> {
    agent_sessions(session)
        .into_iter()
        .filter(|(_, shown, _, from)| shown.as_str() == name && from.as_str() == environment)
        .collect()
}

/// Wait until a session the shell calls `name` is here, from `environment` (empty for a program
/// of the session's own socket), and say how.
#[track_caller]
fn session_for(
    session: &mut Session,
    name: &str,
    environment: &str,
) -> (String, String, String, String) {
    wait_for(session, format!("{name} at the shell"), |session| {
        sessions_named(session, name, environment)
            .into_iter()
            .next()
    })
}

/// An agent in an environment works in that environment's workspace, not the one in front of
/// the person, and asking for another is refused. Its socket goes when the environment ends,
/// and so does the agent it let in.
#[test]
fn an_agent_in_an_environment_works_in_its_workspace_alone() {
    let _one = ONE_SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let (mut session, questions, socket) = session(root.path());
    let studio = workspace_named(&session, "Studio").expect("Studio is the person's");
    let garden = workspace_named(&session, "Garden").expect("Garden is the person's");

    let dev = Environment::open(
        &socket,
        &format!("{studio}/dev"),
        "Env dev",
        Some(studio.as_str()),
        Some((CLIENT, "own")),
    );
    let path = dev.socket(&mut session);
    assert!(
        path.starts_with(root.path().join("environments")),
        "the environment's socket is beside the session's: {}",
        path.display()
    );
    assert!(
        path.exists(),
        "the socket is there while the environment is"
    );

    let shown = asked_unless(&mut session, &questions, &mut || dev.next_said());
    assert_eq!(shown.kind, "session.api-program", "{shown:?}");
    assert_eq!(
        shown.details["program"],
        json!(program_path().display().to_string()),
        "the person is asked about the program that connected: {shown:?}"
    );
    assert!(
        shown.label.contains("in the environment “Env dev”"),
        "who asks, and from which environment: {}",
        shown.label
    );
    allow_for_the_session(&mut session);
    let initialized = dev.answer(&mut session);
    assert!(
        initialized.pointer("/result/serverInfo").is_some(),
        "the program is served: {initialized}"
    );
    let listed = dev.answer(&mut session);
    assert!(
        listed.get("error").is_none(),
        "it reaches the tools the daemon serves: {listed}"
    );
    let (dev_session, _, doing, environment) = session_for(&mut session, CLIENT, "Env dev");
    assert_eq!(
        doing, "Studio",
        "the shell shows the agent, from its environment, working in Studio"
    );
    assert_eq!(
        environment, "Env dev",
        "the shell says the environment it came in by beside its name"
    );

    // A program in an environment works in its environment's workspace only: asking for another
    // is refused before the person is asked anything.
    let elsewhere = Environment::asking(
        &socket,
        &format!("{studio}/dev-2"),
        "Env dev-2",
        Some(studio.as_str()),
        Some((CLIENT, "own")),
        Some(garden.as_str()),
    );
    elsewhere.socket(&mut session);
    let refused = elsewhere.answer(&mut session);
    assert_eq!(
        refusal(&refused),
        Some("A program in an environment works in that environment’s workspace only."),
        "{refused}"
    );
    assert!(questions.pending().is_empty(), "nothing was asked");
    elsewhere.end();

    dev.end();
    wait_for(&mut session, "the environment's socket to go", |session| {
        (!path.exists()
            && !agent_sessions(session)
                .iter()
                .any(|(key, ..)| *key == dev_session))
        .then_some(())
    });
}

/// An environment's socket serves the programs inside that environment and nothing else: not a
/// program of the login outside it, and not one inside another environment.
#[test]
fn an_environments_socket_serves_its_own_programs_alone() {
    let _one = ONE_SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let (mut session, questions, socket) = session(root.path());
    let studio = workspace_named(&session, "Studio").expect("Studio is the person's");

    let dev = Environment::open(
        &socket,
        &format!("{studio}/dev"),
        "Env dev",
        Some(studio.as_str()),
        None,
    );
    let path = dev.socket(&mut session);

    // The test itself is a program of this login, and outside the environment.
    let outside = Program::connect(&path, None);
    let read = outside.answers(&mut session);
    assert_eq!(
        read.first().and_then(refusal),
        Some("this socket serves only programs inside the environment it belongs to"),
        "{read:?}"
    );
    outside.end();

    // A program inside another environment reaches for it.
    let first_socket = path.display().to_string();
    let other = Environment::open(
        &socket,
        &format!("{studio}/other"),
        "Env other",
        Some(studio.as_str()),
        Some((CLIENT, first_socket.as_str())),
    );
    other.socket(&mut session);
    let refused = other.answer(&mut session);
    assert_eq!(
        refusal(&refused),
        Some("this socket serves only programs inside the environment it belongs to"),
        "{refused}"
    );
    assert!(
        questions.pending().is_empty(),
        "nobody was asked about either"
    );

    other.end();
    dev.end();
}

/// The person's yes to a program covers the run they were asked about: another run of it in the
/// same environment is asked about again, as the same program in another environment or outside
/// every environment is, and a yes outside covers no environment either. What lets every run of
/// it in is an agent key the person gave: a run presenting it is admitted without asking.
#[test]
fn a_yes_covers_one_run_and_an_agent_key_lets_its_runs_in() {
    let _one = ONE_SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let key_file = root.path().join("agent.key");
    let (mut session, questions, socket) = session_keyed(root.path(), Some(key_file.clone()));
    let studio = workspace_named(&session, "Studio").expect("Studio is the person's");

    let first = Environment::open(
        &socket,
        &format!("{studio}/dev"),
        "Env dev",
        Some(studio.as_str()),
        Some((CLIENT, "own")),
    );
    first.socket(&mut session);
    asked_unless(&mut session, &questions, &mut || first.next_said());
    allow_for_the_session(&mut session);
    assert!(
        first.answer(&mut session).get("result").is_some(),
        "let in as the person said"
    );
    session_for(&mut session, CLIENT, "Env dev");

    let again = Environment::open(
        &socket,
        &format!("{studio}/dev"),
        "Env dev",
        Some(studio.as_str()),
        Some((CLIENT, "own")),
    );
    again.socket(&mut session);
    let shown = asked_unless(&mut session, &questions, &mut || again.next_said());
    assert!(
        shown.label.contains("in the environment “Env dev”"),
        "another run in the same environment is asked about again: {}",
        shown.label
    );
    allow_for_the_session(&mut session);
    assert!(
        again.answer(&mut session).get("result").is_some(),
        "let in as the person said"
    );
    wait_for(
        &mut session,
        "the second session in the environment",
        |session| (sessions_named(session, CLIENT, "Env dev").len() == 2).then_some(()),
    );

    // The same program in another environment was not covered by that yes.
    let other = Environment::open(
        &socket,
        &format!("{studio}/other"),
        "Env other",
        Some(studio.as_str()),
        Some((CLIENT, "own")),
    );
    other.socket(&mut session);
    let shown = asked_unless(&mut session, &questions, &mut || other.next_said());
    decline(&mut session, &questions, &shown);
    assert_eq!(
        refusal(&other.answer(&mut session)),
        Some("You didn’t let this program act as you.")
    );

    // Nor was a program of the session's own socket, in the workspace in front.
    let host = Program::connect(&socket, None);
    let shown = asked_unless(&mut session, &questions, &mut || host.next_answer());
    decline(&mut session, &questions, &shown);
    let read = host.answers(&mut session);
    assert_eq!(
        read.first().and_then(refusal),
        Some("You didn’t let this program act as you."),
        "{read:?}"
    );
    host.end();

    // A yes outside is kept for the session too, and still covers no environment.
    let host = Program::connect(&socket, None);
    let shown = asked_unless(&mut session, &questions, &mut || host.next_answer());
    assert!(
        !shown.label.contains("in the environment"),
        "the program outside every environment is asked about as itself: {}",
        shown.label
    );
    allow_for_the_session(&mut session);
    assert!(
        host.answers(&mut session)
            .first()
            .and_then(|answer| answer.get("result"))
            .is_some(),
        "let in as the person said"
    );
    let third = Environment::open(
        &socket,
        &format!("{studio}/third"),
        "Env third",
        Some(studio.as_str()),
        Some((CLIENT, "own")),
    );
    third.socket(&mut session);
    let shown = asked_unless(&mut session, &questions, &mut || third.next_said());
    assert!(
        shown.label.contains("in the environment “Env third”"),
        "the yes outside did not cover the environment: {}",
        shown.label
    );
    decline(&mut session, &questions, &shown);
    assert_eq!(
        refusal(&third.answer(&mut session)),
        Some("You didn’t let this program act as you.")
    );

    // A run presenting the agent key the person gave is let in without asking, once their root
    // certified it.
    let key = std::fs::read_to_string(&key_file).expect("the session made the key");
    let keyed = wait_for(&mut session, "the key's run let in", |session| {
        let keyed = Environment::keyed(
            &socket,
            &format!("{studio}/dev"),
            "Env dev",
            Some(studio.as_str()),
            key.trim(),
        );
        keyed.socket(session);
        let answer = keyed.answer(session);
        if answer.get("result").is_some() {
            return Some(keyed);
        }
        assert!(answer.to_string().contains("not certified"), "{answer}");
        keyed.end();
        None
    });
    assert!(
        questions.pending().is_empty(),
        "nobody is asked about a key's run: {:?}",
        questions.pending()
    );

    keyed.end();
    third.end();
    other.end();
    again.end();
    first.end();
    host.end();
}

/// Two executables with the same file name at different paths are two agents: the agent is the
/// program, so the workspace lists each of them, however alike the two are called.
#[test]
fn two_programs_of_one_name_are_two_agents() {
    let _one = ONE_SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let (mut session, questions, socket) = session(root.path());

    let first = copy_named(root.path(), "one", "agent");
    let second = copy_named(root.path(), "two", "agent");
    assert_eq!(
        first.file_name(),
        second.file_name(),
        "two executables of one name"
    );
    assert_ne!(first, second, "at two paths");

    let one = Client::start(&first, &socket, CLIENT);
    let shown = asked_unless(&mut session, &questions, &mut || one.next_answer());
    assert_eq!(
        shown.details["program"],
        json!(first.display().to_string()),
        "the person is asked about the first program"
    );
    allow_for_the_session(&mut session);
    let served = one.answer(&mut session);
    assert!(served.pointer("/result/serverInfo").is_some(), "{served}");

    let two = Client::start(&second, &socket, CLIENT);
    let shown = asked_unless(&mut session, &questions, &mut || two.next_answer());
    assert_eq!(
        shown.details["program"],
        json!(second.display().to_string()),
        "the person is asked about the second program, which is another"
    );
    allow_for_the_session(&mut session);
    let served = two.answer(&mut session);
    assert!(served.pointer("/result/serverInfo").is_some(), "{served}");

    let agents = agents_tab(&mut session, |session| {
        let agents = session
            .workspace_settings()
            .map(|settings| settings.settings().agents.agents)
            .unwrap_or_default();
        (agents.iter().filter(|agent| agent.name == CLIENT).count() == 2).then_some(agents)
    });
    let listed: Vec<_> = agents
        .into_iter()
        .filter(|agent| agent.name == CLIENT)
        .collect();
    assert_eq!(listed.len(), 2, "two agents, one for each program");
    assert_ne!(listed[0].key, listed[1].key, "two agents: {listed:?}");
    assert_eq!(
        listed[0].status, "Added by you",
        "kept by the person who let them in"
    );

    two.end();
    one.end();
}

/// A copy of this test's program at `<root>/<dir>/<name>`.
fn copy_named(root: &Path, dir: &str, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = root.join(dir);
    std::fs::create_dir_all(&dir).expect("a directory for a program");
    let path = dir.join(name);
    std::fs::copy(std::env::current_exe().expect("this test"), &path)
        .expect("a copy of this test's program");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("the copy runs");
    std::fs::canonicalize(&path).expect("the copy's path")
}

/// A program of the login may ask for a workspace by id: it is asked about there, and refused
/// one the person may not let an agent into, as one that is not on the shell at all.
#[test]
fn a_program_asks_for_a_workspace_the_person_may_grant() {
    let _one = ONE_SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let (mut session, questions, socket) = session(root.path());
    let studio = workspace_named(&session, "Studio").expect("Studio is the person's");
    let garden = workspace_named(&session, "Garden").expect("Garden is the person's");

    let studio_program = Program::connect(&socket, Some(studio.as_str()));
    let shown = asked_unless(&mut session, &questions, &mut || {
        studio_program.next_answer()
    });
    assert_eq!(
        shown.details["program"],
        json!(program_path().display().to_string()),
        "the person is asked about the program that asked, for the workspace it named: {shown:?}"
    );
    allow_for_the_session(&mut session);
    assert!(
        studio_program
            .answers(&mut session)
            .first()
            .and_then(|answer| answer.get("result"))
            .is_some(),
        "served where it asked"
    );
    let (_, _, doing, _) = session_for(&mut session, CLIENT, "");
    assert_eq!(doing, "Studio", "where it asked, not Garden in front");

    // A workspace on this shell the person is no member of, and one that is not here at all.
    let elsewhere = add_workspace(&mut session, "Elsewhere", "someone-else");
    assert_ne!(elsewhere, garden);
    for workspace in [elsewhere.as_str(), "00000000-0000-4000-8000-000000000000"] {
        let refused = Program::connect(&socket, Some(workspace));
        let read = refused.answers(&mut session);
        assert_eq!(
            read.first().and_then(refusal),
            Some("You can’t let an agent work in that workspace from here."),
            "{workspace}: {read:?}"
        );
        assert!(questions.pending().is_empty(), "nobody was asked");
        refused.end();
    }
    studio_program.end();
}

/// Add a workspace called `name`, owned by `owner`, to the shell the session shows.
fn add_workspace(session: &mut Session, name: &str, owner: &str) -> String {
    let mut tree = session.handle().read(Clone::clone);
    let id = WorkspaceId::new();
    let mut workspace = tilo_desktop_model::Workspace::new(id, name.to_owned());
    workspace.policy.set_owner(owner);
    tree.workspaces.push(workspace);
    session.handle().replace_tree(tree);
    session.step(Duration::from_millis(1)).expect("step");
    id.to_string()
}

/// The Agents tab of the workspace in front, opened as a person opens it, and what it lists once
/// `done` is true: the tab reads the workspace's record through the device's daemon, so the wait
/// belongs to the session's own passes.
#[track_caller]
fn agents_tab<T>(session: &mut Session, mut done: impl FnMut(&Session) -> Option<T>) -> T {
    session
        .invoke(
            CHROME_RESOURCE,
            "workspace-settings",
            &serde_json::Map::new(),
        )
        .expect("open workspace settings");
    session.step(Duration::from_millis(1)).expect("step");
    press(session, "show-tab", json!({"tab": "agents"}));
    crate::common::wait_for(session, "the workspace's agents", |session| done(session))
}

/// Press `effect` on the sheet publishing it, as the person would.
#[track_caller]
fn press(session: &mut Session, effect: &str, args: Value) {
    let Value::Object(args) = args else {
        panic!("not an object: {args}");
    };
    let sheet = wait_for(
        session,
        format!("the sheet publishing {effect}"),
        |session| crate::common::publisher(session, effect),
    );
    session.invoke(&sheet, effect, &args).expect("press");
    session.step(Duration::from_millis(1)).expect("step");
}
