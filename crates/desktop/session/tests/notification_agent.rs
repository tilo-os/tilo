//! A notification the person hands to their agent.
//!
//! The centre lists what the person was told, each row with the way to hand it to the agent they
//! keep in the workspace in front: the notification's title is what the agent is asked, and the
//! whole of it is the context it reads. The hand is the session's one send
//! (`session:send-to#send`), the same send a window's box and the canvas make, so it lands in
//! their conversation with the agent exactly as a message they typed does; a workspace that
//! keeps no agent gets a new one, as a send makes one.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use serde_json::{Map, Value, json};

/// The centre as `session:notifications` reads it now, once it lists a notice.
fn centre_notice(session: &mut tilo_session::Session) -> Value {
    crate::common::wait_for(session, "the notice in the centre", |session| {
        session.settle_services();
        session
            .read("session:notifications")
            .and_then(|centre| centre["notices"].as_array()?.first().cloned())
    })
}

/// The agents the workspace in front keeps, by name and id, as its own record of them reads now.
fn agents_held(session: &tilo_session::Session) -> Vec<(String, String)> {
    session.settle_services();
    let Some(reading) = session.read("workspace:tilo.workspace.agent") else {
        return Vec::new();
    };
    let mut held = Vec::new();
    agents_in(&reading, &mut held);
    held
}

/// Each agent `value` names, by name and id: the record's agents wherever it nests them.
fn agents_in(value: &Value, agents: &mut Vec<(String, String)>) {
    match value {
        Value::Object(fields) if fields.contains_key("acts_for") => {
            let text = |field: &str| fields.get(field).and_then(Value::as_str).map(str::to_owned);
            if let (Some(id), Some(name)) = (text("id"), text("name")) {
                agents.push((name, id));
            }
        }
        Value::Object(fields) => fields.values().for_each(|field| agents_in(field, agents)),
        Value::Array(items) => items.iter().for_each(|item| agents_in(item, agents)),
        _ => {}
    }
}

#[test]
fn a_notification_handed_to_a_live_agent_becomes_its_task() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = crate::common::seeded_session(root.path());

    // What the workspace keeps before the hand, so the one the hand makes is told apart.
    let before = agents_held(&session);

    // The person is told something, as an app's notification tells them.
    session
        .invoke(
            "session:notifications",
            "notify",
            &Map::from_iter([
                ("title".to_owned(), Value::String("Tea is ready".to_owned())),
                (
                    "body".to_owned(),
                    Value::String("Steeped four minutes".to_owned()),
                ),
                ("from".to_owned(), Value::String("Clocks".to_owned())),
            ]),
        )
        .unwrap_or_else(|error| panic!("notify: {error:?}"));
    let notice = centre_notice(&mut session);
    let number = notice["number"].as_u64().expect("the notice's number");

    // They hand it to their agent from its row.
    session
        .invoke(
            "session:notifications",
            "hand-to-agent",
            &Map::from_iter([("notification".to_owned(), json!(number))]),
        )
        .unwrap_or_else(|error| panic!("hand-to-agent: {error:?}"));

    // The hand is the one send: the notification's title asks, and the whole of it is what the
    // agent reads, sent to the agent it made, since the workspace kept none.
    let sent = crate::common::sent(&mut session, 0);
    assert_eq!(
        sent["text"], "Tea is ready\n\nSteeped four minutes",
        "{sent}"
    );
    let to = sent["to"].as_array().expect("whom it went to");
    assert_eq!(to.len(), 1, "one agent is asked: {sent}");
    assert_eq!(to[0]["kind"], "agent", "the agent the hand made: {sent}");
    assert_eq!(to[0]["name"], "Assistant", "{sent}");
    // The workspace keeps that agent now: the hand made a new one, as a send does where the
    // workspace kept none, and the send went to it.
    let held = crate::common::wait_for(&mut session, "the agent the hand made", |session| {
        let held = agents_held(session);
        (held.len() > before.len()).then_some(held)
    });
    assert_eq!(
        held.len(),
        before.len() + 1,
        "the hand kept one new agent, beside what the workspace kept: {held:?}"
    );
    let made: Vec<&str> = held
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| !before.iter().any(|(kept, _)| kept.as_str() == *name))
        .collect();
    assert_eq!(
        made,
        ["Assistant"],
        "the new agent is the one the send went to: {held:?}"
    );
}
