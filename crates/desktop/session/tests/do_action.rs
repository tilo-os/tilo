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
/// connects, finds the same action but is refused it until they let it change Settings, and the
/// mode stays as it was.
#[test]
fn the_appearance_is_set_by_its_action_and_an_agent_without_the_grant_is_refused() {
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
    let (said, failed) = {
        let reply = agent.ask(
            &mut session,
            "tools/call",
            &serde_json::json!({"name": "tilo_do", "arguments": {
                "path": format!("{APPEARANCE}#set-mode"), "args": {"value": "light"}}}),
        );
        let text: String = reply["result"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|part| part["text"].as_str())
            .collect();
        (text, reply["result"]["isError"] == true)
    };
    assert!(
        failed && said.contains("not_permitted"),
        "an agent the person has not let change Settings is refused: {said}"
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
        "the refused call changed nothing"
    );

    let light = set(&mut session, "light");
    let (dark, light) = (luminance(&dark), luminance(&light));
    assert!(
        light > dark + 40.0,
        "the shell is drawn light once the mode is: dark {dark:.0}, light {light:.0}"
    );
}
