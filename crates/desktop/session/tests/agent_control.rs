//! The login's agent socket, on a session that is the shell of its device's daemon. An agent
//! program the person said yes to is handed to the daemon and served there over MCP; one nobody
//! said yes to is refused in words and answered nothing. The control protocol a program speaks
//! for the session's pointer, keys and frames is served there to a program inside an app this
//! session started, and to nothing else: an agent the person let in is no exception, so no tool
//! acts through pixels or synthetic input.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Map, Value, json};
use tilo_session::Session;
use tilo_test_env::SpawnUnderEnvLock as _;

use crate::common::{
    Agent, HEIGHT, WIDTH, control, kept_in_workspace, on_its_daemon_with, on_screen_at,
    person_asked, person_asked_now, private_home, seeded_apps_of, seeded_session, until, wait_for,
};

/// Where [`agent_program`] connects, when this test's program is started as it.
const PROGRAM_AT: &str = "TILO_TEST_AGENT_PROGRAM_AT";

/// A program that speaks the control protocol is served nothing here, whether or not the person
/// let it in: an agent reads and acts through the actions a resource publishes, never through the
/// session's pointer, keys or a picture of its screen.
#[test]
fn a_control_connection_is_refused_even_from_an_admitted_agent() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("agent.sock");
    let mut session = seeded_session(root.path());

    refused_control(&mut session, &socket, "before the person let anything in");

    // This test's own program, which the person says yes to, is served by the daemon.
    let _agent = Agent::admitted(&mut session, &socket);

    refused_control(&mut session, &socket, "with the agent let in");
}

/// An agent program of the person's login that nobody said yes to acts as no one: being local
/// grants nothing. It is put to the person by the program it is, on the same sheet as a program at
/// Tilo's API, and when no yes comes it is refused in words before anything it sends is served.
#[test]
fn an_agent_program_nobody_confirmed_is_refused_and_acts_as_no_one() {
    let answer = declined_program("agent_control::agent_program", None);
    assert!(
        answer.get("result").is_none(),
        "nothing is served to a program nobody said yes to: {answer}"
    );
    assert_eq!(
        answer.pointer("/error/message").and_then(Value::as_str),
        Some("You didn’t let this program act as you."),
        "it is refused in words: {answer}"
    );
}

/// A forward asks about the actual connecting program before a remote device
/// is looked up. A refusal belongs to the client waiting for its forward reply.
#[test]
fn a_program_needs_the_persons_consent_before_forwarding() {
    let reply = declined_program("agent_control::forwarding_program", Some("Build box"));
    assert_eq!(reply["answer"], "refused");
    assert!(
        reply["reason"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
    );
}

fn disposable_program(root: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let program = root.join("unconfirmed-agent");
    std::fs::copy(std::env::current_exe().expect("this test"), &program)
        .expect("a copy of this test's program");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
        .expect("the copy runs");
    std::fs::canonicalize(&program).expect("the copy's path")
}

fn asking_program(program: &Path, test: &str, socket: &Path) -> std::process::Child {
    std::process::Command::new(program)
        .args(["--exact", test, "--nocapture", "--test-threads", "1", "-q"])
        .env(PROGRAM_AT, socket)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn_locked()
        .expect("the program starts")
}

/// A closed local client and a closed forward are both withdrawn, even
/// though each left an entire unread introduction on the session's socket.
#[test]
fn only_the_program_still_waiting_keeps_its_approval_card() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("agent.sock");
    let program = disposable_program(root.path());
    // A program can ask at login, before the person has opened any apps.
    let mut session = crate::common::api_session(root.path(), |_| Vec::new());
    let mut local = asking_program(&program, "agent_control::agent_program", &socket);
    let mut remote = asking_program(&program, "agent_control::forwarding_program", &socket);
    until(&mut session, "one card for each process", |_| {
        person_asked_now().len() == 2
    });
    let old = person_asked_now();
    for child in [&mut local, &mut remote] {
        child.kill().expect("the unapproved child still runs");
        child.wait().expect("the child was reaped");
    }
    until(
        &mut session,
        "the two unanswered cards to disappear",
        |_| person_asked_now().is_empty(),
    );
    let mut fresh = asking_program(&program, "agent_control::forwarding_program", &socket);
    let question = crate::common::person_asked_next(&mut session);
    for withdrawn in old {
        assert_ne!(withdrawn.handle, question.handle);
        assert!(!crate::common::person_declines(&withdrawn.handle));
    }
    assert!(crate::common::person_declines(&question.handle));
    until(
        &mut session,
        "the fresh request to receive the person's answer",
        |_| fresh.try_wait().unwrap().is_some(),
    );
    let response = fresh.wait_with_output().unwrap();
    assert!(response.status.success(), "{response:?}");
    assert!(person_asked_now().is_empty());
}

fn declined_program(test: &str, destination: Option<&str>) -> Value {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("agent.sock");
    let program = disposable_program(root.path());
    let mut session = crate::common::api_session(root.path(), |_| Vec::new());

    let mut connecting = asking_program(&program, test, &socket);
    // Whatever the person is asked about it, they do not say yes.
    let mut asked = false;
    until(&mut session, "the program to be answered", |_| {
        for question in crate::common::person_asked_now() {
            assert_eq!(question.kind, "session.api-program", "{question:?}");
            assert_eq!(
                question.details["program"],
                json!(program.display().to_string()),
                "the person is asked about the program that connected: {question:?}"
            );
            if let Some(destination) = destination {
                assert_eq!(question.details["agent"], "unconfirmed-agent");
                assert!(
                    question.details["workspace"]
                        .as_str()
                        .is_some_and(|label| label.ends_with(destination)),
                    "the person sees where the program wants to work"
                );
            }
            asked = true;
            crate::common::person_declines(&question.handle);
        }
        connecting.try_wait().expect("the program runs").is_some()
    });
    let ran = connecting.wait_with_output().expect("the program's output");
    let said = String::from_utf8_lossy(&ran.stdout)
        .lines()
        .find(|line| line.starts_with("answered "))
        .map_or_else(
            || {
                panic!(
                    "the program says what it was answered: {}",
                    String::from_utf8_lossy(&ran.stderr)
                )
            },
            str::to_owned,
        );
    assert!(asked, "the person was asked about the executable first");
    serde_json::from_str(said.trim_start_matches("answered "))
        .expect("a refusal in the client's protocol")
}

/// A client the person lets in is their agent member for that program: the workspace lists it,
/// so the person's Agents tab shows it by the label the client gave itself, and a second
/// connection of the same program is the same agent.
#[test]
fn an_admitted_client_is_an_agent_member_people_find() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("agent.sock");
    let mut session = seeded_session(root.path());

    let first = Client::connect(&socket, "Claude Code");
    let served = first.answer(&mut session);
    assert!(served.pointer("/result/serverInfo").is_some(), "{served}");

    let listed = agents_tab(&mut session, |session| {
        let listed = session
            .workspace_settings()
            .map(|settings| settings.settings().agents.agents)
            .unwrap_or_default();
        listed.into_iter().find(|agent| agent.name == "Claude Code")
    });
    assert!(!listed.key.is_empty(), "the workspace names it: {listed:?}");
    assert_ne!(
        listed.key, "claude-code",
        "the agent is the program, and its key is made from the program's path"
    );
    assert_eq!(
        listed.status, "Added by you",
        "kept by the person who let it in"
    );
    let key = listed.key;

    // Another connection of the same program is the same agent, under the same key.
    let second = Client::connect(&socket, "Claude Code");
    let served = second.answer(&mut session);
    assert!(served.pointer("/result/serverInfo").is_some(), "{served}");
    let listed = agents_tab(&mut session, |session| {
        let listed: Vec<_> = session
            .workspace_settings()
            .map(|settings| settings.settings().agents.agents)
            .unwrap_or_default()
            .into_iter()
            .filter(|agent| agent.name == "Claude Code")
            .collect();
        (listed.len() == 1).then_some(listed)
    });
    assert_eq!(
        listed[0].key, key,
        "two connections of one program are one agent"
    );

    second.end();
    first.end();
}

/// The agent key the person started the session with lets the agent presenting it in as the key's
/// own agent, with no question put to them, acting with what an agent is granted and nothing more.
/// Once they take the key back, its open connection is refused at its next call, and a new
/// connection with it at once, in words.
#[test]
fn an_agent_key_lets_its_agent_in_unasked_until_the_person_takes_it_back() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("agent.sock");
    let key_file = root.path().join("agent.key");
    let mut daemon = None;
    // No one says yes to anything here: a question the session asked would stay unanswered.
    let mut session = on_its_daemon_with(
        &[tilo_compositor::OutputConfig::new(
            "HEADLESS-1",
            WIDTH,
            HEIGHT,
        )],
        |device| {
            let sockets = device.daemon.native_socket().parent().expect("its sockets");
            daemon = Some(tilo_api::daemon::DaemonPlace::at(
                sockets,
                device.profile.path(),
            ));
            tilo_session::Options {
                services: seeded_apps_of(device),
                state: Some(root.path().join("state")),
                asks: Some(person_asked()),
                // The socket the launcher hands a session's apps: a real session is started
                // with one, and the seeded apps' records reach the workspace through it.
                app_socket: tilo_session::AppSocket::At(root.path().join("app_wire.sock")),
                agent_socket: Some(socket.clone()),
                agent_key: Some(key_file.clone()),
                ..tilo_session::Options::default()
            }
        },
    );
    kept_in_workspace(&mut session);
    let daemon = daemon.expect("the device's daemon");
    let key = std::fs::read_to_string(&key_file).expect("the session made the key");
    let key = key.trim().to_owned();
    assert!(
        key.starts_with(tilo_mcp::session_api::AGENT_KEY_PREFIX),
        "{key}"
    );

    // Until the person's root certified it, the key is refused saying so; then it is let in.
    let mut agent = wait_for(&mut session, "the key's agent let in", |session| {
        let agent = Agent::presenting(&socket, Some(&key));
        let answer = agent.answer(session);
        if answer.pointer("/result/serverInfo").is_some() {
            return Some(agent);
        }
        let said = answer.to_string();
        assert!(
            said.contains("not one of this person's") || said.contains("not certified"),
            "{answer}"
        );
        None
    });
    assert!(
        person_asked_now().is_empty(),
        "nobody is asked about a key's agent: {:?}",
        person_asked_now()
    );
    agent.initialized(&mut session);
    let call = |session: &mut Session, agent: &mut Agent, tool: &str, arguments: Value| {
        agent.ask(
            session,
            "tools/call",
            &json!({"name": tool, "arguments": arguments}),
        )
    };
    // It reads the workspace's notes, as an agent of the person's may.
    let listed = call(
        &mut session,
        &mut agent,
        "tilo_ls",
        json!({"path": "notes"}),
    );
    assert_eq!(
        listed.pointer("/result/isError"),
        Some(&json!(false)),
        "{listed}"
    );
    assert!(listed.to_string().contains("Q3 plan"), "{listed}");
    // Taking a device of the person's back is theirs alone: its grant does not reach it.
    let outside = call(
        &mut session,
        &mut agent,
        "tilo_do",
        json!({"path": "devices#revoke", "args": {"device": hex::encode([7u8; 32])}}),
    );
    assert_eq!(
        outside.pointer("/result/isError"),
        Some(&json!(true)),
        "{outside}"
    );
    assert!(outside.to_string().contains("not_permitted"), "{outside}");

    let public =
        ed25519_dalek::SigningKey::from_bytes(&tilo_mcp::session_api::agent_key_seed(&key))
            .verifying_key()
            .to_bytes();
    // The person takes the key back, as they take back any key of theirs: asked from a program
    // of their login (this test), it waits for their yes on the card their session shows.
    let (revoked, settled) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = revoked.send(daemon.act_followed(
            tilo_device_identity::login::REVOKE,
            json!({"device": hex::encode(public)}),
        ));
    });
    // The question reaches them whatever workspace is in front: the bell says it waits, and its
    // card answers it.
    let bell = "Notifications, 1 question waiting";
    wait_for(
        &mut session,
        "the bell saying a question waits",
        |session| on_screen_at(session, bell, WIDTH, HEIGHT).map(|_| ()),
    );
    crate::common::press(&mut session, bell);
    wait_for(
        &mut session,
        "the card asking about the key's revoke",
        |session| on_screen_at(session, "Revoke a device", WIDTH, HEIGHT).map(|_| ()),
    );
    crate::common::press(&mut session, "Revoke a device");
    wait_for(&mut session, "the key taken back", |_| {
        settled.try_recv().ok()
    })
    .expect("the person revokes the key");
    let refused = call(
        &mut session,
        &mut agent,
        "tilo_ls",
        json!({"path": "notes"}),
    );
    assert!(
        refused.pointer("/result/isError") == Some(&json!(true)) || refused.get("error").is_some(),
        "its next call is refused: {refused}"
    );
    assert!(refused.to_string().contains("revoked"), "{refused}");
    let again = Agent::presenting(&socket, Some(&key));
    let answer = again.answer(&mut session);
    assert!(answer.get("result").is_none(), "{answer}");
    assert!(
        answer
            .pointer("/error/message")
            .and_then(Value::as_str)
            .is_some_and(|said| said.contains("revoked")),
        "a new connection with it is refused, saying why: {answer}"
    );
}

/// A box that sends a message lists the workspace's agents and the people here: the client the
/// person let in is an agent they can message, once, and the person at this session is a
/// recipient of their own workspace.
#[test]
fn a_send_lists_the_workspaces_agents_and_people() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("agent.sock");
    let mut session = seeded_session(root.path());
    let program = Client::connect(&socket, "Claude Code");
    let served = program.answer(&mut session);
    assert!(served.pointer("/result/serverInfo").is_some(), "{served}");

    // The admission reaches the workspace's members after the program is served: the send lists
    // the agent once it is one.
    let recipients = wait_for(
        &mut session,
        "the admitted client among the send's recipients",
        |session| {
            let reading = session.read("session:send-to")?;
            let recipients = reading.get("recipients")?.as_array()?.clone();
            recipients
                .iter()
                .any(|recipient| recipient["name"] == "Claude Code" && recipient["kind"] == "agent")
                .then_some(recipients)
        },
    );
    let mut seen: Vec<(Value, Value)> = Vec::new();
    for recipient in &recipients {
        let key = (recipient["kind"].clone(), recipient["id"].clone());
        assert!(!seen.contains(&key), "one row each: {recipients:?}");
        seen.push(key);
    }
    program.end();
}

/// An admitted connection is an agent session the shell lists on its card, by the client's label
/// and the workspace it works in, and the card's Stop ends it: the client reads its connection
/// close and the card goes.
#[test]
fn the_agents_card_lists_a_session_and_stopping_it_ends_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("agent.sock");
    let mut session = seeded_session(root.path());

    let client = Client::connect(&socket, "Claude Code");
    let served = client.answer(&mut session);
    assert!(served.pointer("/result/serverInfo").is_some(), "{served}");

    let card = wait_for(&mut session, "the agent session's card", |session| {
        let sessions = session
            .read("session:agents")?
            .get("sessions")?
            .as_array()?
            .clone();
        sessions
            .into_iter()
            .find(|agent| agent["name"] == "Claude Code")
    });
    let key = card["key"].as_str().expect("the session's id").to_owned();
    assert!(!key.is_empty(), "the card names the session: {card}");
    let doing = card["doing"]
        .as_str()
        .expect("the workspace it works in")
        .to_owned();
    assert!(!doing.is_empty(), "the card says its workspace: {card}");
    assert_eq!(
        card["state"].as_str(),
        Some("running"),
        "it is running: {card}"
    );

    // The card's Stop, as `session:agents` publishes it: the session ends, the client's
    // connection closes, and the card leaves the list.
    let mut stop = Map::new();
    stop.insert("agent".to_owned(), json!(key.clone()));
    session
        .invoke("session:agents", "stop-agent", &stop)
        .expect("the person's Stop");
    client.ended(&mut session);
    wait_for(&mut session, "the card to go", |session| {
        let sessions = session
            .read("session:agents")
            .and_then(|agents| agents.get("sessions").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        (!sessions
            .into_iter()
            .any(|agent| agent["key"].as_str() == Some(key.as_str())))
        .then_some(())
    });
    client.end();
}

/// An agent program of this login: it introduces itself at the agent socket and says what came
/// back. Started from a copy of this test's program by
/// [`an_agent_program_nobody_confirmed_is_refused_and_acts_as_no_one`]; run on its own it asks
/// nothing.
#[test]
fn agent_program() {
    program_answer(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "an agent", "version": "test"}
        }
    }));
}

#[test]
fn forwarding_program() {
    program_answer(&json!({"forward":{"device":"Build box"}}));
}

fn program_answer(introduced: &Value) {
    let Some(socket) = std::env::var_os(PROGRAM_AT) else {
        return;
    };
    let stream = UnixStream::connect(socket).expect("the agent socket");
    stream
        .set_read_timeout(Some(tilo_test_env::hang_bound()))
        .expect("the program waits for the person");
    (&stream)
        .write_all(format!("{introduced}\n").as_bytes())
        .expect("the socket reads");
    let mut line = String::new();
    BufReader::new(&stream)
        .read_line(&mut line)
        .expect("an answer");
    println!("answered {}", line.trim());
}

/// A client of the person's at the agent socket: it introduces itself as `name`, reads its answer,
/// and then reads until the connection closes, so a test can see the session end it.
struct Client {
    answers: mpsc::Receiver<Value>,
    closed: mpsc::Receiver<()>,
    leave: mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

impl Client {
    /// Connect to `socket` and introduce itself as `name`.
    fn connect(socket: &Path, name: &str) -> Self {
        let socket = socket.to_path_buf();
        let name = name.to_owned();
        let (tell, answers) = mpsc::channel();
        let (gone, closed) = mpsc::channel();
        let (leave, staying) = mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            let stream = UnixStream::connect(&socket).expect("the agent socket");
            stream
                .set_read_timeout(Some(tilo_test_env::hang_bound()))
                .expect("the client waits for the person");
            let introduced = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": name, "version": "2.1"}
                }
            });
            (&stream)
                .write_all(format!("{introduced}\n").as_bytes())
                .expect("the socket reads");
            let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
            let mut line = String::new();
            reader.read_line(&mut line).expect("an answer");
            let answer: Value = serde_json::from_str(&line).expect("a JSON-RPC answer");
            let _ = tell.send(answer);
            // It stays reading, as an editor does, so the session's Stop is seen as the end of
            // its connection.
            let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        let _ = gone.send(());
                        return;
                    }
                    Ok(_) => {}
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        if staying.try_recv().is_ok() {
                            return;
                        }
                    }
                    Err(_) => {
                        let _ = gone.send(());
                        return;
                    }
                }
            }
        });
        Self {
            answers,
            closed,
            leave,
            thread,
        }
    }

    /// The answer to its introduction, running the session until it is in.
    #[track_caller]
    fn answer(&self, session: &mut Session) -> Value {
        wait_for(session, "the server's answer", |_| {
            self.answers.try_recv().ok()
        })
    }

    /// Wait until the session ended its connection.
    #[track_caller]
    fn ended(&self, session: &mut Session) {
        wait_for(session, "the client's connection to end", |_| {
            self.closed.try_recv().ok()
        });
    }

    /// End the client's connection, as closing its editor does.
    fn end(self) {
        let _ = self.leave.send(());
        let _ = self.thread.join();
    }
}

/// The Agents tab of the workspace in front, opened as a person opens it, and what it lists once
/// `done` is true: the tab reads the workspace's record through the device's daemon, so the wait
/// belongs to the session's own passes.
#[track_caller]
fn agents_tab<T>(session: &mut Session, mut done: impl FnMut(&Session) -> Option<T>) -> T {
    session
        .invoke(
            "desktop:chrome",
            "workspace-settings",
            &serde_json::Map::new(),
        )
        .expect("open workspace settings");
    session.step(Duration::from_millis(1)).expect("step");
    press(session, "show-tab", json!({"tab": "agents"}));
    wait_for(session, "the workspace's agents", |session| done(session))
}

use crate::common::helpers::press_sheet as press;

/// Ask for a state on the control protocol and read the refusal: it names the protocol as served to
/// a program inside an app this session started, and to nothing else.
#[track_caller]
fn refused_control(session: &mut Session, socket: &std::path::Path, when: &str) {
    for request in [
        json!({"op": "agent_place"}),
        json!({"op": "pointer_move", "x": 40.0, "y": 24.0}),
        json!({"op": "click_at", "x": 2.0, "y": 2.0}),
        json!({"op": "type", "text": "hello"}),
    ] {
        let refused = control(session, socket, &request);
        assert_eq!(
            refused.pointer("/error/code").and_then(Value::as_str),
            Some("not_allowed"),
            "{when}, the control protocol answers no `{}`: {refused}",
            request
                .get("op")
                .and_then(Value::as_str)
                .unwrap_or_default()
        );
        let message = refused
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        assert!(
            message.contains("a program running inside an app"),
            "it is told what the protocol is served to: {refused}"
        );
    }
}
