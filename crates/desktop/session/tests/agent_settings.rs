//! An agent the person let into their workspace changes their settings only as far as they let it
//! use this device: until they do, its change of the appearance runs nowhere and the mode stays;
//! once they let it in Access, the same call sets it, as the person's own program does.

use std::time::Duration;

/// The appearance section, as the settings service publishes it.
const APPEARANCE: &str = "settings/appearance";

/// The appearance's mode as the session reads it now.
fn mode(session: &tilo_session::Session) -> Option<serde_json::Value> {
    session.settle_services();
    session.read(APPEARANCE)?.get("mode").cloned()
}

/// Run the session until the appearance's mode reads `wanted`.
fn reads_mode(session: &mut tilo_session::Session, wanted: &str) {
    let wanted = serde_json::json!(wanted);
    crate::common::wait_for(session, "the mode to change", |session| {
        (mode(session).as_ref() == Some(&wanted)).then_some(())
    });
}

/// What `agent` is told setting the appearance's mode to `mode` with `tilo_do`, as `tilo mcp`
/// calls it, and whether it is an error.
fn agent_sets_mode(
    agent: &mut crate::common::Agent,
    session: &mut tilo_session::Session,
    mode: &str,
) -> (String, bool) {
    let reply = agent.ask(
        session,
        "tools/call",
        &serde_json::json!({"name": "tilo_do", "arguments": {
            "path": format!("{APPEARANCE}#set-mode"), "args": {"value": mode}}}),
    );
    let said = reply["result"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .collect();
    (said, reply["result"]["isError"] == true)
}

/// The person's program sets the appearance through Tilo's API. An agent they let into the
/// workspace at their login's agent socket finds the same action, but until they let it use this
/// device its call changes nothing: it is refused, or waits for them, and the mode stays. Once
/// they let it use the device in Access, the same call sets the mode.
#[test]
fn an_agent_changes_the_appearance_only_once_its_person_lets_it_use_the_device() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = crate::common::api_session(root.path(), |device| {
        let mut services = crate::common::seeded_apps_of(device);
        services.push(Box::new(settings_sections::service::SettingsService::new()));
        services
    });
    crate::common::kept_in_workspace(&mut session);
    let api = crate::common::Api::open(&mut session, root.path());
    let answer = api
        .send(
            &format!("resources/{APPEARANCE}/actions/set-mode"),
            Some(serde_json::json!({"value": "dark"})),
        )
        .answer(&mut session);
    assert!(answer.is_ok(), "the person's program sets dark: {answer:?}");
    reads_mode(&mut session, "dark");

    // This test's own program, which the person says yes to, as `tilo mcp` is.
    let mut agent = crate::common::Agent::admitted(&mut session, &root.path().join("agent.sock"));
    let (said, failed) = agent_sets_mode(&mut agent, &mut session, "light");
    assert!(
        !failed && said.starts_with("asked:"),
        "an agent the person only lets look asks before it changes its settings: {said}"
    );
    for _ in 0..60 {
        session.step(Duration::from_millis(16)).expect("a pass");
    }
    assert_eq!(
        mode(&session),
        Some(serde_json::json!("dark")),
        "the agent's call changed nothing"
    );

    // The person lets the agent use this device, in Access.
    let row = crate::common::wait_for(&mut session, "the agent in Access", |session| {
        session.settle_services();
        let rows = session.read("workspace/access")?["agent_devices"].clone();
        rows.as_array()?.first().cloned()
    });
    let id = row["id"]
        .as_str()
        .expect("the agent's grant on this device");
    let mut arguments = serde_json::Map::new();
    arguments.insert("id".into(), serde_json::json!(id));
    arguments.insert("allowed".into(), serde_json::json!(true));
    session
        .invoke("workspace/access", "set-agent-device", &arguments)
        .expect("the person lets the agent use this device");
    crate::common::wait_for(
        &mut session,
        "Access to list the agent allowed",
        |session| {
            session.settle_services();
            let rows = session.read("workspace/access")?["agent_devices"].clone();
            (rows.as_array()?.first()?["allowed"] == true).then_some(())
        },
    );

    let (said, failed) = agent_sets_mode(&mut agent, &mut session, "light");
    assert!(
        !failed && !said.starts_with("asked:"),
        "the agent the person let use this device sets the mode: {said}"
    );
    reads_mode(&mut session, "light");
}
