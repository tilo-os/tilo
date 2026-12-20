//! What a window's catalogue offers of an app's actions: what it is called there and whether it
//! can run, as the document the app publishes now says it.

use super::*;

/// The address the window's catalogue publishes the action labelled `label` at, of a resource
/// `pick` takes: what the app offers on that resource now.
fn offered_at(
    session: &mut Session,
    label: &str,
    pick: &dyn Fn(&str) -> bool,
) -> ui::tilo_actions::ActionAddress {
    session
        .hosted()
        .view()
        .expect("the window is connected")
        .actions()
        .iter()
        .find(|action| action.action_label == label && pick(action.address.resource.as_str()))
        .unwrap_or_else(|| panic!("the app offers {label}"))
        .address
        .clone()
}

/// Deliver an invocation of `address` on the window's app, as another app's call or an agent's
/// reaches it: the app runs it as that caller's step and publishes what the document is now.
fn call(
    session: &mut Session,
    address: &ui::tilo_actions::ActionAddress,
    argument: Option<String>,
) {
    session.deliver(
        &ui::tilo_actions::MemberId::person("ada").into(),
        address.resource.clone(),
        address.action.clone(),
        argument,
        None,
    );
}

#[test]
fn a_task_checked_off_offers_reopen_and_the_finished_ones_can_be_cleared() {
    use ui::tilo_actions::Availability;
    use ui::winit::keyboard::NamedKey;
    let _settled = ui::motion::testing::settled();
    let mut session = Session::live_tasks();
    // A project's list folds the finished work under its foot: the task stays where the person
    // reads it once it is checked off, so what the window shows is unchanged and only the
    // document moved.
    choose(&mut session, "New project");
    session.settle();
    let (px, py) = shown_at(&mut session, "New project");
    session.window.click_at(px, py);
    session.settle();
    choose(&mut session, "New task");
    session.window.type_text("Water the plants");
    session.window.press_key(NamedKey::Enter);
    session.settle();
    // What the window's catalogue offers of the task's own action, and of the finished ones.
    let labels = |session: &mut Session| -> Vec<String> {
        session
            .hosted()
            .view()
            .expect("the window is connected")
            .actions()
            .iter()
            .map(|action| action.action_label.clone())
            .collect()
    };
    let clearing = |session: &mut Session| -> Availability {
        session
            .hosted()
            .view()
            .expect("the window is connected")
            .actions()
            .iter()
            .find(|action| action.action_label == "Delete finished tasks")
            .expect("the window offers to clear what is finished")
            .contract
            .availability
            .clone()
    };
    assert!(
        labels(&mut session).iter().any(|label| label == "Complete"),
        "the task is not finished yet"
    );
    assert!(
        matches!(clearing(&mut session), Availability::Unavailable { .. }),
        "nothing is finished yet"
    );

    // Checking it off at the app moves what the window offers of it, and whether the finished
    // ones can be cleared: both are the app's answer for the document as it is now.
    let complete = offered_at(&mut session, "Complete", &|resource| resource.contains('/'));
    call(&mut session, &complete, None);
    let now = labels(&mut session);
    assert!(
        now.iter().any(|label| label == "Reopen"),
        "the finished task is offered opened again: {now:?}"
    );
    assert!(
        !now.iter().any(|label| label == "Complete"),
        "the finished task is no longer offered finished: {now:?}"
    );
    assert_eq!(clearing(&mut session), Availability::Available);
    // Declining the offer leaves the finished task available for a fresh choice.
    choose_yes(&mut session, "Delete finished tasks");
    session.settle();
    assert_eq!(session.asked(), ["clear_done"]);
    assert_eq!(session.titles(), ["Water the plants"]);
    assert_eq!(session.decline_asked(), 1);
    assert!(session.asked().is_empty());
    assert!(task_in_workspace(&session, "Water the plants", true));
    assert_eq!(session.titles(), ["Water the plants"]);
    choose_yes(&mut session, "Delete finished tasks");
    assert_eq!(session.asked(), ["clear_done"]);
    assert_eq!(session.allow_asked(), 1);
    assert!(!task_in_workspace(&session, "Water the plants", false));
    assert!(session.titles().is_empty(), "{:?}", session.titles());
}

/// A person seated at the Poker table from their window is offered the way up, by the window's
/// control and by the catalogue an agent and the palette read: both are decided for the person
/// at the window, whose id is their key.
#[test]
fn a_seat_taken_at_the_window_offers_leaving_the_table() {
    use ui::tilo_actions::Availability;
    let _settled = ui::motion::testing::settled();
    let person = "c9f492a76c47c7cbe0281d39135c53f68826a275dd763343da2baff59926bb1a";
    let mut session = Session::open("so.tilo.poker", person, Window::live);
    let sit = session.identity_named("Take a seat");
    // Taking a seat is the person's action. Carry the first press serial as the shell does.
    assert!(
        session.window.app().press_window_control_pressed(
            &sit,
            ui::window_targets::TargetAction::Activate,
            Some(1),
        ),
        "the window takes the press"
    );
    session.settle();
    let leaving = session
        .hosted()
        .view()
        .expect("the window is connected")
        .actions()
        .iter()
        .find(|action| action.action_label == "Leave the table")
        .expect("the window offers leaving the table")
        .contract
        .availability
        .clone();
    assert_eq!(leaving, Availability::Available);
    let leave = session
        .window
        .node_named("Leave the table")
        .expect("seated, the window offers the way up")
        .1;
    assert!(
        leave.supports_action(ui::accesskit::Action::Click),
        "leaving is open to the person seated: {:?}",
        leave.description()
    );
}

/// The actions the host publishes on the document the window opens, by the resource and the
/// action: what an agent or a person reads of the document's own resource.
pub(super) fn document_actions(hosted: &Hosted) -> std::collections::BTreeSet<(String, String)> {
    hosted
        .published()
        .iter()
        .filter(|descriptor| descriptor.resource_kind.contains(".Document"))
        .map(|descriptor| {
            (
                descriptor.address.resource.clone(),
                descriptor.address.action.clone(),
            )
        })
        .collect()
}

/// Opening a Writer window offers the actions its document carries with the window's first
/// frame: a call of `read_content` made as the open is answered, as an agent or a person makes
/// one, finds it listed. The document itself is read off the frames that follow, so the first
/// frame does not wait for the store.
#[test]
fn a_window_offers_its_open_documents_actions_when_it_opens() {
    let _settled = ui::motion::testing::settled();
    let route = collaboration::RouteSpec::app("so.tilo.word-processor", uuid::Uuid::new_v4());
    let spec = Spec::new(
        "so.tilo.word-processor",
        route.cluster_id.to_string(),
        1,
        "ada",
    )
    .in_language("en-US");
    let bus = Rc::new(tilolang_process::testing::Bus::default());
    let mut session = Session::opened_on_bus(&bus, &route, spec);
    // What the opener does before the window's first frame runs: the root opens and what it
    // shows is offered.
    session.instance_mut().offer();
    let opened = document_actions(session.instance());
    let document = opened
        .iter()
        .find(|(_, action)| action == "read_content")
        .unwrap_or_else(|| panic!("the open document offers read_content as it opens: {opened:?}"));
    assert!(
        document.0.starts_with("tl:so.tilo.word-processor:"),
        "read_content is the document's own, not the package's: {document:?}"
    );
    // The window draws its first frame from what the host sent: the actions stand as they were
    // offered.
    let _ = session.window.frame();
    assert_eq!(
        document_actions(session.instance()),
        opened,
        "the first frame changes none of what was offered"
    );
    // The document the store answers for publishes the same actions: what was offered from the
    // declarations is what the document itself carries.
    session.settle();
    assert_eq!(
        document_actions(session.instance()),
        opened,
        "the document's actions stand as they were first offered"
    );
}
