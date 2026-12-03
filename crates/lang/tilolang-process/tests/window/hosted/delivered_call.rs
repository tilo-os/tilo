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

const PAIR: &str = "New pair";

/// The shelf's root and its "New pair": an action that is not the app's primary and answers both
/// books it puts on the shelf.
fn pair_of(session: &mut Session) -> (String, String) {
    let root = format!("tl:{HANDMADE}:{}", root_id(session, HANDMADE));
    let pair = crate::change_marks::action_id(session, &root, PAIR);
    (root, pair)
}

/// What the window shows: its title and the places of its page.
fn shown(session: &mut Session) -> (Option<String>, std::collections::BTreeSet<String>) {
    session.settle();
    let title = session.hosted().window_title().map(str::to_owned);
    (title, session.instance().instance().level_resources())
}

/// Assert the window shows the first of the books `made` names, and no page for the second: a
/// window shows one page, and a bulk answer opens no pile of them.
fn shows_the_first_book(session: &mut Session, made: &[String]) {
    let (title, places) = shown(session);
    assert_eq!(
        title.as_deref(),
        Some("One"),
        "the window shows the first book"
    );
    let [first, second] = made else {
        panic!("the answer names both books: {made:?}");
    };
    assert!(places.contains(first), "its page is the first: {places:?}");
    assert!(
        !places.contains(second),
        "and no page for the second: {places:?}"
    );
}

/// Press "New pair" where the window stands it: on the bar, or behind its More when the bar
/// folds it away, as a person reaches it.
fn press_pair(session: &mut Session) {
    let on_bar = session
        .window
        .node_named(PAIR)
        .is_some_and(|(_, node)| node.bounds().is_some());
    if !on_bar {
        session.window.press_named("More actions");
        session.settle();
    }
    session.window.press_named(PAIR);
    session.settle();
}

/// The books the window's app publishes, by title, with their addresses.
fn books(session: &mut Session) -> Vec<(String, String)> {
    let prefix = format!("tl:{HANDMADE}:");
    let resources = crate::change_marks::Driven::harness(session).resources();
    let mut books = crate::change_marks::flattened(&resources)
        .into_iter()
        .filter(|resource| resource.label == "One" || resource.label == "Two")
        .filter(|resource| resource.id.as_str().starts_with(&prefix))
        .map(|resource| (resource.label.clone(), resource.id.as_str().to_owned()))
        .collect::<Vec<_>>();
    books.sort();
    books
}

/// The titles of [`books`].
fn titles(session: &mut Session) -> Vec<String> {
    books(session).into_iter().map(|(title, _)| title).collect()
}

// USER REQUIREMENT: what a person's own press made comes up in front of them, and a press that
// makes several things shows the first rather than a pile of pages.
#[test]
fn pressing_new_pair_in_the_window_shows_the_first_book() {
    // The menu the press opens stands where it rests, so the press on its item lands there.
    let _settled = ui::motion::testing::settled();
    let mut session = Session::new(HANDMADE, "ada");
    session.settle();
    press_pair(&mut session);
    session.settle();
    let made = books(&mut session)
        .into_iter()
        .map(|(_, address)| address)
        .collect::<Vec<_>>();
    assert_eq!(
        titles(&mut session),
        ["One", "Two"],
        "the press put both books on the shelf"
    );
    shows_the_first_book(&mut session, &made);
}

// USER REQUIREMENT: the person's press on the system's surfaces (the shell's palette, a search
// hit's action) is theirs too: the window comes up on what it made, its first page alone.
#[test]
fn a_pressed_new_pair_delivered_from_the_system_shows_the_first_book() {
    let mut session = Session::new(HANDMADE, "ada");
    let (root, pair) = pair_of(&mut session);
    let pressed = ui::tilo_actions::ActionContext {
        pressed: true,
        ..ui::tilo_actions::ActionContext::default()
    };
    let made = session
        .invoke(None, Some(&pressed), &root, &pair, &serde_json::Map::new())
        .expect("the pair is made");
    shows_the_first_book(&mut session, &made.resources);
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
// USER REQUIREMENT: an agent's or a script's call never moves the window someone is looking at:
// it answers its caller what it made, and the person reading stays where they were.
#[test]
fn an_agents_new_pair_leaves_the_window_where_it_was() {
    let mut session = Session::new(HANDMADE, "ada");
    let (root, pair) = pair_of(&mut session);
    let before = shown(&mut session);
    let agent = ui::tilo_actions::ActionInvoker::agent("helper", "ada").acting_for("ada");
    let made = session
        .invoke(Some(agent), None, &root, &pair, &serde_json::Map::new())
        .expect("the agent's pair is made");
    assert_eq!(
        made.resources.len(),
        2,
        "the agent hears both books: {made:?}"
    );
    assert_eq!(
        titles(&mut session),
        ["One", "Two"],
        "both books are on the shelf"
    );
    let after = shown(&mut session);
    assert_eq!(after, before, "the window stays as it was");
    assert!(
        made.resources.iter().all(|book| !after.1.contains(book)),
        "no book of the agent's opened: {after:?}"
    );
}

/// The window's title before and after "New pair" is delivered to the window itself (its app
/// running in the window's own process) as `actor` with `context`, as the host that admitted
/// the call attests it, and what the call answered.
fn pair_delivered_to_the_window(
    actor: tilo_actions::Actor,
    context: Option<tilo_actions::ActionContext>,
) -> (Option<String>, Option<String>, tilo_actions::ActionOutput) {
    use tilolang_process::window::hosted::HostedWindow;
    let route = collaboration::RouteSpec::app(HANDMADE, uuid::Uuid::new_v4());
    let spec =
        tilolang_process::hosted::Spec::new(HANDMADE, route.cluster_id.to_string(), 1, "ada")
            .in_language("en-US");
    let window = HostedWindow::in_process(spec, route, package(package_of(HANDMADE)), None)
        .expect("the app's instance starts");
    let mut driver = Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    driver.connect_peer();
    let root_prefix = format!("tl:{HANDMADE}:root-");
    let root_of = |driver: &Driver| {
        crate::change_marks::flattened(&driver.resources())
            .into_iter()
            .find(|resource| resource.id.as_str().starts_with(&root_prefix))
            .map(|resource| {
                let pair = resource
                    .actions
                    .iter()
                    .find(|action| action.label == PAIR)
                    .map(|action| action.id.clone());
                (resource.id.as_str().to_owned(), pair)
            })
    };
    assert!(
        driver.wait_until(std::time::Duration::from_secs(10), |driver| {
            root_of(driver).is_some_and(|(_, pair)| pair.is_some())
        }),
        "the shelf publishes its New pair"
    );
    let (root, pair) = root_of(&driver).expect("the shelf");
    let pair = pair.expect("its New pair");
    let title = |driver: &Driver| {
        driver
            .root_widget()
            .as_any()
            .and_then(|any| any.downcast_ref::<HostedWindow>())
            .expect("the window is the hosted window")
            .window_title()
            .map(str::to_owned)
    };
    let before = title(&driver);
    let invocation = driver.deliver_call(&root, &pair, &serde_json::json!({}), actor, context);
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
    let output = output.clone();
    assert_eq!(
        output.resources.len(),
        2,
        "the caller hears both books: {output:?}"
    );
    driver.settle();
    (before, title(&driver), output)
}

// USER REQUIREMENT: a call delivered to the window itself (its app running in the window's own
// process) keeps the same rule as one its workspace's host delivers: a call no press made leaves
// the window as it was. A window with no workspace runs only its person's calls (an agent's is
// refused there), so the call is the person's, made without a press: a script's or a tool's.
#[test]
fn an_unpressed_new_pair_delivered_to_the_window_leaves_it_where_it_was() {
    let person = tilo_actions::Actor::Member(tilo_actions::MemberId::person("ada"));
    let (before, after, _) = pair_delivered_to_the_window(person, None);
    assert_eq!(after, before, "the window stays as it was");
    assert_ne!(
        after.as_deref(),
        Some("One"),
        "no book the call made opened"
    );
}

// USER REQUIREMENT: the person's own press on the system's surfaces, delivered to the window
// itself, shows what it made as a press at the window does: the first book alone.
#[test]
fn a_pressed_new_pair_delivered_to_the_window_shows_the_first_book() {
    let person = tilo_actions::Actor::Member(tilo_actions::MemberId::person("ada"));
    let pressed = tilo_actions::ActionContext {
        pressed: true,
        ..tilo_actions::ActionContext::default()
    };
    let (before, after, _) = pair_delivered_to_the_window(person, Some(pressed));
    assert_eq!(
        before.as_deref(),
        Some("Shelf"),
        "the window opened on the shelf"
    );
    assert_eq!(
        after.as_deref(),
        Some("One"),
        "the window shows the first book"
    );
}

// USER REQUIREMENT: the person's press of the app's own new control on the system's surfaces (the
// palette's "New book") opens the new item, as their press at the window does.
#[test]
fn a_pressed_new_book_delivered_from_the_system_opens_it() {
    let mut session = Session::new(HANDMADE, "ada");
    let root = format!("tl:{HANDMADE}:{}", root_id(&session, HANDMADE));
    let new_book = crate::change_marks::action_id(&mut session, &root, "New book");
    let pressed = ui::tilo_actions::ActionContext {
        pressed: true,
        ..ui::tilo_actions::ActionContext::default()
    };
    let made = session
        .invoke(
            None,
            Some(&pressed),
            &root,
            &new_book,
            &serde_json::Map::new(),
        )
        .expect("the book is made");
    let [book] = made.resources.as_slice() else {
        panic!("the answer names the book: {made:?}");
    };
    let (title, places) = shown(&mut session);
    assert_eq!(
        title.as_deref(),
        Some("Untitled"),
        "the window shows the new book"
    );
    assert!(
        places.contains(book),
        "its page is the new book: {places:?}"
    );
}

// USER REQUIREMENT: a press on the system's surfaces moves the window even after the person
// pressed and typed in it: it is a press of its own, not the window's last one.
#[test]
fn a_pressed_call_from_the_system_after_typing_in_the_window_opens_what_it_made() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::new(HANDMADE, "ada");
    session.settle();
    press_pair(&mut session);
    session.window.type_text("Notes on the first");
    session.settle();
    let root = format!("tl:{HANDMADE}:{}", root_id(&session, HANDMADE));
    let new_book = crate::change_marks::action_id(&mut session, &root, "New book");
    let pressed = ui::tilo_actions::ActionContext {
        pressed: true,
        ..ui::tilo_actions::ActionContext::default()
    };
    let made = session
        .invoke(
            None,
            Some(&pressed),
            &root,
            &new_book,
            &serde_json::Map::new(),
        )
        .expect("the book is made");
    let [book] = made.resources.as_slice() else {
        panic!("the answer names the book: {made:?}");
    };
    let (title, places) = shown(&mut session);
    assert_eq!(
        title.as_deref(),
        Some("Untitled"),
        "the window shows the new book"
    );
    assert!(
        places.contains(book),
        "its page is the new book: {places:?}"
    );
}

// USER REQUIREMENT: an agent's new item never moves the window someone is looking at.
#[test]
fn an_agents_new_book_leaves_the_window_where_it_was() {
    let mut session = Session::new(HANDMADE, "ada");
    let root = format!("tl:{HANDMADE}:{}", root_id(&session, HANDMADE));
    let new_book = crate::change_marks::action_id(&mut session, &root, "New book");
    let before = shown(&mut session);
    let agent = ui::tilo_actions::ActionInvoker::agent("helper", "ada").acting_for("ada");
    session
        .invoke(Some(agent), None, &root, &new_book, &serde_json::Map::new())
        .expect("the agent's book is made");
    assert_eq!(shown(&mut session), before, "the window stays as it was");
}
