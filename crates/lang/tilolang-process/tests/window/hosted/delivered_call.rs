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

/// The labels the window's assistive-technology tree shows.
fn labels(session: &mut Session) -> Vec<String> {
    session
        .window
        .a11y()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect()
}

// USER REQUIREMENT: a call nobody pressed does not make what opens after it the person's press.
#[test]
fn a_link_opened_after_a_call_nobody_pressed_is_not_the_persons_press() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::new(HANDMADE, "ada");
    session.settle();
    // The person pressed, and their yes on it waits.
    let button = session.window.node_named("New book").expect("New book").0;
    session
        .window
        .a11y_action(button, &ui::a11y::Action::Activate);
    session.settle();
    let root = format!("tl:{HANDMADE}:{}", root_id(&session, HANDMADE));
    // A link the system hands over while that yes still waits: opening it is no press either.
    let mut link = serde_json::Map::new();
    link.insert("link".to_owned(), "shelf:Harbor".into());
    session
        .invoke(
            None,
            None,
            &root,
            collab_types::app_actions::OPEN_LINK,
            &link,
        )
        .expect("the link opens while the yes waits");
    session.settle();
    let texts = labels(&mut session);
    assert!(
        texts.iter().any(|text| text == "Wiped"),
        "the link runs as no press: {texts:?}"
    );
    assert_eq!(session.allow_asked(), 1, "the press is asked");
    let new_book = crate::change_marks::action_id(&mut session, &root, "New book");
    session
        .invoke(None, None, &root, &new_book, &serde_json::Map::new())
        .expect("the book is made");
    session.settle();
    link.insert("link".to_owned(), "shelf:Lighthouse".into());
    session
        .invoke(
            None,
            None,
            &root,
            collab_types::app_actions::OPEN_LINK,
            &link,
        )
        .expect("the link opens");
    session.settle();
    let texts = labels(&mut session);
    assert!(
        texts.iter().any(|text| text == "Lighthouse"),
        "the window shows the pin the link names: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "Wiped"),
        "opening it ran as no press, never waiting on a yes for a press nobody made: {texts:?}"
    );
    // Two more links, handed over in one frame with no press: both open, the second in front.
    let actor = ui::tilo_actions::Actor::Member(ui::tilo_actions::MemberId::person("ada"));
    for link in ["shelf:Beacon", "shelf:Compass"] {
        let id = session.invoked;
        session.invoked += 1;
        session
            .inbox()
            .borrow_mut()
            .push_back(collaboration::CollabEvent::Invocation {
                role: None,
                id,
                invocation: ui::tilo_actions::InvocationId::new(),
                resource: root.clone(),
                action: collab_types::app_actions::OPEN_LINK.to_owned(),
                argument: Some(format!(
                    "{}{}",
                    ui::tilo_actions::ARGUMENTS_JSON_PREFIX,
                    serde_json::json!({ "link": link })
                )),
                actor: actor.clone(),
                context: None,
            });
    }
    session.settle();
    let texts = labels(&mut session);
    assert!(
        texts.iter().any(|text| text == "Compass"),
        "the second open's page came to the front: {texts:?}"
    );
    let host = session.instance_host();
    let shelf = host.root_of(HANDMADE).expect("the shelf");
    let tilolang_tilo::runtime::Value::List(pins) =
        host.runtime().read(&shelf, "pins").expect("the pins")
    else {
        panic!("the shelf lists its pins");
    };
    for pin in &pins {
        let tilolang_tilo::runtime::Value::Ref(pin) = pin else {
            continue;
        };
        assert!(
            matches!(
                host.runtime().read(&pin.target, "wiped"),
                Ok(tilolang_tilo::runtime::Value::Bool(true))
            ),
            "every open ran what opening a pin does, so none was dropped"
        );
    }
}

/// The address the app publishes the shelf's pin `field` under, and whether opening it wiped it.
fn pin(session: &Session, field: &str) -> (String, bool) {
    let host = session.instance_host();
    let shelf = host.root_of(HANDMADE).expect("the shelf");
    let tilolang_tilo::runtime::Value::Ref(pin) = host.runtime().read(&shelf, field).expect("pin")
    else {
        panic!("the shelf holds {field}");
    };
    let wiped = host.runtime().read(&pin.target, "wiped");
    let wiped = matches!(wiped, Ok(tilolang_tilo::runtime::Value::Bool(true)));
    (format!("tl:{HANDMADE}:{}", pin.target.id_string()), wiped)
}

/// Open `address` as an agent does, after the person pressed New book in the window: what the
/// open runs is nobody's press, so the pin it reaches is wiped without asking anyone.
fn agent_opens_after_a_press(session: &mut Session, address: &str) {
    session.window.press_named("New book");
    session.settle();
    session
        .invoke(None, None, address, "open", &serde_json::Map::new())
        .expect("the agent's open");
    session.settle();
    assert!(
        pin(session, "first_pin").1,
        "opening the pin ran as no press"
    );
    assert_eq!(
        session.allow_asked(),
        0,
        "nobody is asked about a press they never made"
    );
}

// USER REQUIREMENT: an agent's open after the person pressed is no press of theirs.
#[test]
fn an_agents_open_after_a_press_is_not_the_persons_press() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::new(HANDMADE, "ada");
    session.stage("two pins");
    session.settle();
    let (beacon, _) = pin(&session, "first_pin");
    agent_opens_after_a_press(&mut session, &beacon);
}

// USER REQUIREMENT: what an agent's open leads the view to open is no press of the person's.
#[test]
fn what_an_agents_open_leads_to_is_not_the_persons_press() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::new(HANDMADE, "ada");
    session.stage("a signpost");
    session.settle();
    let host = session.instance_host();
    let shelf = host.root_of(HANDMADE).expect("the shelf");
    let books = host.runtime().read(&shelf, "books").expect("the books");
    let tilolang_tilo::runtime::Value::List(books) = books else {
        panic!("the shelf lists its books");
    };
    let Some(tilolang_tilo::runtime::Value::Ref(signpost)) = books.first() else {
        panic!("the signpost is on the shelf");
    };
    let signpost = format!("tl:{HANDMADE}:{}", signpost.target.id_string());
    agent_opens_after_a_press(&mut session, &signpost);
}
