//! `tilo do settings/appearance#set-mode dark` sets one setting by its path through the session's
//! control socket, as a script sets any, and a process outside the session sets its own
//! preference at its app's address the same way.

use std::sync::mpsc;
use std::time::Duration;

use tilo_control::client::ControlSocket;
use tilo_control::front::{self, Spelling};

/// The appearance section, as the settings service publishes it.
const APPEARANCE: &str = "settings/appearance";

/// A session with the settings service, answering its control socket at `socket`, once it
/// offers its settings.
fn settings_session(root: &std::path::Path, socket: &std::path::Path) -> tilo_session::Session {
    let mut session = crate::common::headless(tilo_session::Options {
        services: vec![Box::new(settings_sections::service::SettingsService::new())],
        test_control: Some(socket.to_owned()),
        ..crate::common::api_options(root)
    });
    // The session offers its settings on a pass of its own; `tilo do` then finds them.
    for _ in 0..4 {
        session.step(Duration::from_millis(1)).expect("a pass");
    }
    session
}

/// The field `field` of `resource` as the session reads it, once it reads `wanted`.
fn reads(
    session: &mut tilo_session::Session,
    resource: &str,
    field: &str,
    wanted: &serde_json::Value,
) {
    let read = crate::common::wait_for(session, "the setting to change", |session| {
        session.settle_services();
        let read = session.read(resource)?.get(field).cloned()?;
        (read == *wanted).then_some(read)
    });
    assert_eq!(read, *wanted, "{resource}.{field}");
}

/// A settings section's action `verb` on `resource` with `args`, run through the session's
/// control socket at `socket` as `tilo do` and a process outside the session run one: what it
/// answered. The command and the session take turns, so it runs on its own thread while this one
/// steps.
fn run_at(
    session: &mut tilo_session::Session,
    socket: &std::path::Path,
    (resource, verb): (&str, &str),
    args: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let (done, answered) = mpsc::channel();
    let socket = socket.to_owned();
    let target = tilo_actions::remote::RemoteActionTarget {
        provider: tilo_actions::remote::settings_resources::PROVIDER.to_owned(),
        address: tilo_actions::ActionAddress::new(resource, verb),
    };
    let verb = verb.to_owned();
    std::thread::spawn(move || {
        let sockets = [ControlSocket::Named(socket)];
        let answer = front::call_target(&sockets, target, &verb, &args, &Spelling::tilo());
        done.send(answer).expect("the test listens");
    });
    crate::common::wait_for(session, "the setting's action to answer", |_| {
        answered.try_recv().ok()
    })
}

/// `tilo do` runs a settings section's action by its path, as a script runs any: the person's
/// appearance by its switch or its setter, a label read as the value it stands for, and one of
/// the device's settings, each set as the session reads it. Nothing is asked.
#[test]
fn tilo_do_sets_a_persons_setting_and_a_devices_by_their_paths() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = settings_session(root.path(), &socket);
    let power = session
        .resources()
        .into_iter()
        .map(|resource| resource.id.as_str().to_owned())
        .find(|id| id.starts_with("devices/") && id.ends_with("/settings/power"))
        .expect("the session publishes the device's power settings");
    for (resource, verb, args, field, wanted) in [
        (
            APPEARANCE,
            "set-dark-mode",
            serde_json::json!({"on": false}),
            "mode",
            serde_json::json!("light"),
        ),
        (
            APPEARANCE,
            "set-mode",
            serde_json::json!({"value": "dark"}),
            "mode",
            serde_json::json!("dark"),
        ),
        (
            power.as_str(),
            "set-lock-minutes",
            serde_json::json!({"value": 12}),
            "lock_minutes",
            serde_json::json!(12),
        ),
    ] {
        let answer = run_at(&mut session, &socket, (resource, verb), args);
        assert!(
            answer.is_ok(),
            "{resource}#{verb} runs, asking nothing: {answer:?}"
        );
        reads(&mut session, resource, field, &wanted);
    }
}

/// A process outside the session (the on-screen keyboard keeping its size) sets its own
/// preference as `settings_store::outside` does: the setter at its app's address, run through the
/// control socket.
#[test]
fn a_process_outside_sets_its_own_preference_through_the_control_socket() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = settings_session(root.path(), &socket);
    let answer = run_at(
        &mut session,
        &socket,
        ("settings/apps/so.tilo.osk", "set-size"),
        serde_json::json!({"value": "large"}),
    );
    assert!(answer.is_ok(), "the keyboard's size is set: {answer:?}");
    reads(
        &mut session,
        "settings/apps/so.tilo.osk",
        "size",
        &serde_json::json!("large"),
    );
}

/// The mean luminance of a frame's pixels, 0 to 255.
fn luminance(frame: &tilo_compositor::Screenshot) -> f64 {
    let (sum, count) = frame
        .rgba
        .chunks_exact(4)
        .fold((0.0, 0.0_f64), |(sum, count), pixel| {
            let lit = 0.2126 * f64::from(pixel[0])
                + 0.7152 * f64::from(pixel[1])
                + 0.0722 * f64::from(pixel[2]);
            (sum + lit, count + 1.0)
        });
    sum / count.max(1.0)
}

/// The person's appearance is changed by its own action wherever it is called from, and by
/// whoever the workspace's grants let: a program of the person's sets the mode through Tilo's API
/// as `tilo do settings/appearance#set-mode` does, the section reads it and the shell that reads
/// the section is drawn in it; an agent they let in at their login's agent socket, as `tilo mcp`
/// connects, finds the same action but waits for its person's answer before it changes Settings,
/// and until they give it the mode stays as it was.
#[test]
fn the_appearance_is_set_by_its_action_and_an_agent_without_the_grant_waits_for_its_person() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = crate::common::api_session(root.path(), |device| {
        let mut services = crate::common::seeded_apps_of(device);
        services.push(Box::new(settings_sections::service::SettingsService::new()));
        services
    });
    crate::common::kept_in_workspace(&mut session);
    let api = crate::common::Api::open(&mut session, root.path());
    let set = |session: &mut tilo_session::Session, mode: &str| {
        let answer = api
            .send(
                &format!("resources/{APPEARANCE}/actions/set-mode"),
                Some(serde_json::json!({"value": mode})),
            )
            .answer(session);
        assert!(
            answer.is_ok(),
            "the person's program sets {mode}: {answer:?}"
        );
        reads(session, APPEARANCE, "mode", &serde_json::json!(mode));
        for _ in 0..120 {
            session.step(Duration::from_millis(16)).expect("a pass");
        }
        session
            .compositor()
            .screenshot("HEADLESS-1")
            .expect("the session draws its display")
    };
    let dark = set(&mut session, "dark");

    // This test's own program, which the person says yes to, as `tilo mcp` is.
    let mut agent = crate::common::Agent::admitted(&mut session, &root.path().join("agent.sock"));
    let invocation = tilo_actions::InvocationId::new().0.to_string();
    let said = agent_sets_mode(&mut agent, &mut session, "light", &invocation);
    assert!(
        said.starts_with("asked:"),
        "an agent the person has not let change Settings waits for their answer: {said}"
    );
    for _ in 0..60 {
        session.step(Duration::from_millis(16)).expect("a pass");
    }
    session.settle_services();
    assert_eq!(
        session
            .read(APPEARANCE)
            .and_then(|read| read.get("mode").cloned()),
        Some(serde_json::json!("dark")),
        "the unanswered call changed nothing"
    );

    let light = set(&mut session, "light");
    let (dark, light) = (luminance(&dark), luminance(&light));
    assert!(
        light > dark + 40.0,
        "the shell is drawn light once the mode is: dark {dark:.0}, light {light:.0}"
    );
}

/// Where [`an_approved_program_starts_an_agent`] finds the session's sockets, when this test's
/// program is started as it.
const PROGRAM_AT: &str = "TILO_TEST_APPROVED_PROGRAM_AT";

/// A session that takes Tilo's API and offers the person's settings, its seeded apps kept in the
/// workspace in front.
fn appearance_session(root: &std::path::Path) -> tilo_session::Session {
    let mut session = crate::common::api_session(root, |device| {
        let mut services = crate::common::seeded_apps_of(device);
        services.push(Box::new(settings_sections::service::SettingsService::new()));
        services
    });
    crate::common::kept_in_workspace(&mut session);
    session
}

/// What `agent` is told calling the tool `tool` with `arguments`.
fn agent_told(
    agent: &mut crate::common::Agent,
    session: &mut tilo_session::Session,
    tool: &str,
    arguments: &serde_json::Value,
) -> String {
    let reply = agent.ask(
        session,
        "tools/call",
        &serde_json::json!({"name": tool, "arguments": arguments}),
    );
    reply["result"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .collect()
}

/// What `agent` is told setting the appearance's mode to `mode` with `tilo_do`, as the call
/// `invocation`.
fn agent_sets_mode(
    agent: &mut crate::common::Agent,
    session: &mut tilo_session::Session,
    mode: &str,
    invocation: &str,
) -> String {
    let arguments = serde_json::json!({"path": format!("{APPEARANCE}#set-mode"),
        "args": {"value": mode}, "invocation_id": invocation});
    agent_told(agent, session, "tilo_do", &arguments)
}

/// The person answers the question the shell shows in front of them by pressing `answer`, once it
/// stands there.
fn person_presses(session: &mut tilo_session::Session, answer: &str) {
    crate::common::wait_for(session, "the agent's question on the shell", |session| {
        session.settle_services();
        session
            .step(std::time::Duration::from_millis(16))
            .expect("step");
        crate::common::on_screen_at(session, answer, crate::common::WIDTH, crate::common::HEIGHT)
    });
    crate::common::press(session, answer);
}

/// An agent the person lets in on its card, from the program they already said yes to at Tilo's
/// API, looks at this device's settings and asks before it changes one: Access lists it as one
/// that looks, its `set-mode` waits for the person on the shell, their no refuses it in words, and
/// their yes lets it land.
#[test]
fn an_agent_let_in_on_its_card_asks_its_person_before_it_changes_the_appearance() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = appearance_session(root.path());
    let api = crate::common::Api::open(&mut session, root.path());
    let answer = api
        .send(
            &format!("resources/{APPEARANCE}/actions/set-mode"),
            Some(serde_json::json!({"value": "dark"})),
        )
        .answer(&mut session);
    assert!(answer.is_ok(), "the person's program sets dark: {answer:?}");
    reads(&mut session, APPEARANCE, "mode", &serde_json::json!("dark"));

    // The same program's agent, which the person lets in on its card.
    let mut agent = crate::common::Agent::admitted(&mut session, &root.path().join("agent.sock"));
    let row = crate::common::wait_for(
        &mut session,
        "the agent on this device in Access",
        |session| {
            session.settle_services();
            let rows = session.read("workspace/access")?["agent_devices"].clone();
            let rows = rows.as_array()?;
            assert!(rows.len() <= 1, "one agent of the person's here: {rows:?}");
            rows.first().cloned()
        },
    );
    assert!(
        row["looks"] == true && row["allowed"] == false && row["can_change"] == true,
        "Access says the agent looks at this device and asks before changing it: {row}"
    );

    // The person says no: the agent hears it in words, and the mode stands.
    let declined = tilo_actions::InvocationId::new().0.to_string();
    let asked = agent_sets_mode(&mut agent, &mut session, "light", &declined);
    assert!(
        asked.starts_with("asked:"),
        "the change waits for the person: {asked}"
    );
    person_presses(&mut session, "Don't allow");
    let status = serde_json::json!({"invocation_id": declined});
    let refused = crate::common::wait_for(&mut session, "the agent to hear the no", |session| {
        let followed = agent_told(&mut agent, session, "tilo_status", &status);
        (!followed.starts_with("asked") && !followed.starts_with("pending")).then_some(followed)
    });
    assert!(
        refused == format!("cancelled: {}", tilo_actions::remote::asked::DECLINED),
        "the person's no reaches the agent in words: {refused}"
    );
    reads(&mut session, APPEARANCE, "mode", &serde_json::json!("dark"));

    // The person says yes: the change lands.
    let allowed = tilo_actions::InvocationId::new().0.to_string();
    let asked = agent_sets_mode(&mut agent, &mut session, "light", &allowed);
    assert!(
        asked.starts_with("asked:"),
        "each change waits for the person: {asked}"
    );
    let approve = |session: &tilo_session::Session| {
        session
            .controls()
            .into_iter()
            .find(|control| {
                control
                    .identity
                    .as_deref()
                    .is_some_and(|identity| identity.ends_with("\u{1f}approve\u{1f}resolve"))
            })
            .map(|control| control.rect)
            .filter(|&rect| {
                crate::common::on_display(rect, crate::common::WIDTH, crate::common::HEIGHT)
            })
    };
    crate::common::wait_for(
        &mut session,
        "the agent's question on the shell",
        |session| {
            session.settle_services();
            session
                .step(std::time::Duration::from_millis(16))
                .expect("step");
            approve(session)
        },
    );
    crate::common::press_where(&mut session, "the question's yes", approve);
    reads(
        &mut session,
        APPEARANCE,
        "mode",
        &serde_json::json!("light"),
    );
}

/// A program the person said yes to at Tilo's API acts as them there, and an agent it starts is
/// still put to them on the agent's own card: they say no, the agent is refused in words, and
/// nothing it would send is served.
#[test]
fn an_agent_inside_a_program_the_person_let_in_is_asked_about_and_refused_when_they_say_no() {
    use tilo_test_env::SpawnUnderEnvLock as _;
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = appearance_session(root.path());
    let workspace = crate::common::wait_for(&mut session, "the workspace in front", |session| {
        session.workspace_in_front()
    });
    let program = crate::common::helpers::program_copy(root.path(), "approved-program");
    let mut running = std::process::Command::new(&program)
        .args([
            "--exact",
            "do_action::an_approved_program_starts_an_agent",
            "--nocapture",
            "--test-threads",
            "1",
            "-q",
        ])
        .env(PROGRAM_AT, root.path())
        .env("TILO_TEST_WORKSPACE", &workspace)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn_locked()
        .expect("the program starts");
    let asked = |session: &mut tilo_session::Session, agent: bool| {
        crate::common::wait_for(session, "the person to be asked", |_| {
            crate::common::person_asked_now()
                .into_iter()
                .find(|question| {
                    question.details["program"] == serde_json::json!(program.display().to_string())
                        && question.details.get("agent").is_some() == agent
                })
        })
    };
    let at_api = asked(&mut session, false);
    assert!(
        crate::common::person_answers_to(&at_api.handle, crate::common::allowed_for(1)),
        "the program's card waits for the person"
    );
    let card = asked(&mut session, true);
    assert_eq!(card.kind, "session.api-program", "{card:?}");
    assert!(
        card.details["presets"]
            .as_array()
            .is_some_and(|presets| !presets.is_empty()),
        "the agent's card offers what it may join as: {card:?}"
    );
    assert!(crate::common::person_declines(&card.handle));
    crate::common::until(&mut session, "the program to be answered", |_| {
        running.try_wait().expect("the program runs").is_some()
    });
    let ran = running.wait_with_output().expect("the program's output");
    let said = String::from_utf8_lossy(&ran.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("answered ").map(str::to_owned))
        .unwrap_or_else(|| {
            panic!(
                "the program says what it was answered: {}",
                String::from_utf8_lossy(&ran.stderr)
            )
        });
    let answer: serde_json::Value = serde_json::from_str(&said).expect("a JSON-RPC answer");
    assert!(
        answer.get("result").is_none(),
        "nothing is served: {answer}"
    );
    assert_eq!(
        answer
            .pointer("/error/message")
            .and_then(serde_json::Value::as_str),
        Some(english("api-program-declined").as_str()),
        "it is refused in words: {answer}"
    );
}

/// A program of the person's that works through Tilo's API and then starts an agent at the
/// login's agent socket, saying what the agent was answered. Started from a copy of this test's
/// program by
/// [`an_agent_inside_a_program_the_person_let_in_is_asked_about_and_refused_when_they_say_no`];
/// run on its own it asks nothing.
#[test]
fn an_approved_program_starts_an_agent() {
    use std::io::{BufRead as _, Write as _};
    let Some(root) = std::env::var_os(PROGRAM_AT).map(std::path::PathBuf::from) else {
        return;
    };
    let workspace = std::env::var("TILO_TEST_WORKSPACE").expect("the workspace it works in");
    let listed = crate::common::api_request(
        &root.join("api.sock"),
        "GET",
        &format!("/v1/workspaces/{workspace}/resources?path="),
        None,
    );
    assert!(listed.is_ok(), "the person let the program in: {listed:?}");
    let stream =
        std::os::unix::net::UnixStream::connect(root.join("agent.sock")).expect("the agent socket");
    stream
        .set_read_timeout(Some(tilo_test_env::hang_bound()))
        .expect("the agent waits for the person");
    let introduced = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "an agent", "version": "test"}
        }
    });
    (&stream)
        .write_all(format!("{introduced}\n").as_bytes())
        .expect("the socket reads");
    let mut line = String::new();
    std::io::BufReader::new(&stream)
        .read_line(&mut line)
        .expect("an answer");
    println!("answered {}", line.trim());
}

/// The session's own words for `key`, as its English catalogue writes them.
fn english(key: &str) -> String {
    include_str!("../locales/en-US.ftl")
        .lines()
        .find_map(|line| line.strip_prefix(key)?.trim_start().strip_prefix('='))
        .map_or_else(
            || panic!("the session's catalogue says {key}"),
            |words| words.trim().to_owned(),
        )
}

/// Where [`a_program_let_in_as_an_agent_asks_at_tilos_api`] finds the session's sockets, when this
/// test's program is started as it.
const AGENT_FIRST_AT: &str = "TILO_TEST_AGENT_FIRST_AT";

/// A program the person lets in as an agent on its card is still not the person at Tilo's API:
/// the same process asking there next is put to them on the program's own card, and their no
/// refuses it in words. Their yes to the agent let nothing act as them.
#[test]
fn a_program_let_in_as_an_agent_is_asked_about_at_tilos_api() {
    use tilo_test_env::SpawnUnderEnvLock as _;
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = appearance_session(root.path());
    let workspace = crate::common::wait_for(&mut session, "the workspace in front", |session| {
        session.workspace_in_front()
    });
    let program = crate::common::helpers::program_copy(root.path(), "agent-first");
    let mut running = std::process::Command::new(&program)
        .args([
            "--exact",
            "do_action::a_program_let_in_as_an_agent_asks_at_tilos_api",
            "--nocapture",
            "--test-threads",
            "1",
            "-q",
        ])
        .env(AGENT_FIRST_AT, root.path())
        .env("TILO_TEST_WORKSPACE", &workspace)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn_locked()
        .expect("the program starts");
    let asked = |session: &mut tilo_session::Session, agent: bool| {
        crate::common::wait_for(session, "the person to be asked", |_| {
            crate::common::person_asked_now()
                .into_iter()
                .find(|question| {
                    question.details["program"] == serde_json::json!(program.display().to_string())
                        && question.details.get("agent").is_some() == agent
                })
        })
    };
    // The person lets the agent in, as the first of what it may join as.
    let card = asked(&mut session, true);
    assert!(
        crate::common::person_answers_to(
            &card.handle,
            tilo_service::Answer {
                choice: Some(0),
                ..tilo_service::Answer::default()
            }
        ),
        "the agent's card waits for the person"
    );
    // The same process at Tilo's API is a program the person is asked about, and they say no.
    let at_api = asked(&mut session, false);
    assert_eq!(at_api.kind, "session.api-program", "{at_api:?}");
    assert!(crate::common::person_declines(&at_api.handle));
    crate::common::until(&mut session, "the program to be answered", |_| {
        running.try_wait().expect("the program runs").is_some()
    });
    let ran = running.wait_with_output().expect("the program's output");
    let said = |what: &str| {
        String::from_utf8_lossy(&ran.stdout)
            .lines()
            .find_map(|line| line.strip_prefix(what).map(str::to_owned))
            .unwrap_or_else(|| {
                panic!(
                    "the program says what it was answered at {what}: {}",
                    String::from_utf8_lossy(&ran.stderr)
                )
            })
    };
    let agent: serde_json::Value = serde_json::from_str(&said("agent ")).expect("JSON-RPC");
    assert!(
        agent.pointer("/result/serverInfo").is_some(),
        "the person let the agent in: {agent}"
    );
    let api = said("api ");
    assert!(
        api.starts_with("refused") && api.contains(&english("api-program-declined")),
        "Tilo's API serves nothing the person did not let act as them: {api}"
    );
}

/// A program of the person's that connects as an agent at the login's agent socket, then asks at
/// Tilo's API, saying what each answered. Started from a copy of this test's program by
/// [`a_program_let_in_as_an_agent_is_asked_about_at_tilos_api`]; run on its own it asks nothing.
#[test]
fn a_program_let_in_as_an_agent_asks_at_tilos_api() {
    use std::io::{BufRead as _, Write as _};
    let Some(root) = std::env::var_os(AGENT_FIRST_AT).map(std::path::PathBuf::from) else {
        return;
    };
    let workspace = std::env::var("TILO_TEST_WORKSPACE").expect("the workspace it works in");
    let stream =
        std::os::unix::net::UnixStream::connect(root.join("agent.sock")).expect("the agent socket");
    stream
        .set_read_timeout(Some(tilo_test_env::hang_bound()))
        .expect("the agent waits for the person");
    let introduced = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "an agent", "version": "test"}
        }
    });
    (&stream)
        .write_all(format!("{introduced}\n").as_bytes())
        .expect("the socket reads");
    let mut line = String::new();
    std::io::BufReader::new(&stream)
        .read_line(&mut line)
        .expect("an answer");
    println!("agent {}", line.trim());
    let listed = crate::common::api_request(
        &root.join("api.sock"),
        "GET",
        &format!("/v1/workspaces/{workspace}/resources?path="),
        None,
    );
    match listed {
        Ok(_) => println!("api served"),
        Err(why) => println!("api refused {why}"),
    }
}
