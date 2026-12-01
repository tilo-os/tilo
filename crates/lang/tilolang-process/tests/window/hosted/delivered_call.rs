//! A call a workspace's broker delivers to a hosted window: the app runs it, and the answer its
//! caller reads carries what the action made — the record as data, with its id, and the address
//! the app publishes it under.

use super::packages::{package, package_of};
use super::{HANDMADE, Session, root_id};
use tilo_actions::InvocationUpdate;
use ui::component_lifecycle::WindowTitle as _;
use ui::headless::Driver;

const CALENDAR: &str = "so.tilo.calendar";

// USER REQUIREMENT: an action that returns a record answers its caller with that record, so a
// caller reaches what it made — as the shots' plans seed a task and then check it off.
#[test]
fn a_delivered_call_answers_the_record_the_app_made() {
    let route = collaboration::RouteSpec::app(CALENDAR, uuid::Uuid::new_v4());
    let spec =
        tilolang_process::hosted::Spec::new(CALENDAR, route.cluster_id.to_string(), 1, "ada")
            .in_language("en-US");
    let window = tilolang_process::window::hosted::HostedWindow::in_process(
        spec,
        route,
        package(package_of(CALENDAR)),
        None,
    )
    .expect("the app's instance starts");
    let mut driver = Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    driver.connect_peer();
    let resource = format!("tl:{CALENDAR}:root-53uahg6d");
    let caller = tilo_actions::Actor::Member(tilo_actions::MemberId::person("ada"));
    let invocation = driver.deliver_call(
        &resource,
        "new_task",
        &serde_json::json!({ "title": "Collect feedback" }),
        caller,
        None,
    );
    assert!(
        driver.wait_until(std::time::Duration::from_secs(10), |driver| {
            driver
                .call_updates(invocation)
                .iter()
                .any(InvocationUpdate::is_terminal)
        }),
        "the app answers: {:?}",
        driver.call_updates(invocation)
    );
    let updates = driver.call_updates(invocation);
    let [InvocationUpdate::Succeeded { output, .. }] = updates.as_slice() else {
        panic!("the app succeeded: {updates:?}");
    };
    let value = output.value.clone().expect("the task as data");
    let id = value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("the task's id: {value}"));
    assert_eq!(
        output.resources,
        vec![format!("tl:{CALENDAR}:{id}")],
        "the record it made is named by the address the app publishes it under"
    );
}

/// A delivered action that answers several resources moves no window: the caller is answered with
/// both, and the window the app shows stays on the place it showed, as an agent's call does.
#[test]
fn a_delivered_call_that_answers_several_moves_no_window() {
    let mut session = Session::new(HANDMADE, "ada");
    let root = format!("tl:{HANDMADE}:{}", root_id(&session, HANDMADE));
    let pair = crate::change_marks::action_id(&mut session, &root, "New pair");
    let before = session.instance().instance().level_resources();
    let title = session.hosted().window_title().map(str::to_owned);
    let made = session
        .invoke(None, None, &root, &pair, &serde_json::Map::new())
        .expect("the pair is made");
    assert_eq!(
        made.resources.len(),
        2,
        "the answer names both books: {:?}",
        made.resources
    );
    session.settle();
    assert_eq!(
        session.hosted().window_title().map(str::to_owned),
        title,
        "the window stays where it was"
    );
    let shown = session.instance().instance().level_resources();
    for named in &made.resources {
        assert!(
            !shown.contains(named),
            "the call opened no page for {named}: {shown:?}"
        );
    }
    assert_eq!(shown, before, "the window shows the place it showed");
    // The window that ran the call showed the place itself: no second window was asked for.
    assert!(
        !session.sent.borrow().iter().any(|request| matches!(
            request,
            collaboration::CollabRequest::RemoteAction {
                message: tilo_actions::remote::RemoteActionMessage::Invoke(invoke),
                ..
            } if invoke.target.address.action == collab_types::app_actions::OPEN
        )),
        "the call was shown where it ran"
    );
}
