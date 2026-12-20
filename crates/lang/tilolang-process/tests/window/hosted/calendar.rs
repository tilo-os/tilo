//! A new event's page: it shows as it will stay from its first frame, and the title it draws
//! takes the keys a person types in it.

use super::*;

/// The calendar, whose New event opens a page of the event it just made.
const CALENDAR: &str = "so.tilo.calendar";

/// The shell presses the control `name` of the window's content, as the session presses the
/// control a walk names: over the window's own host connection, never through its pointer, after
/// the input the window last received (the serial the session names with a press).
fn press_from_the_shell(session: &mut Session, name: &str) {
    session.deliver_host_message(
        ui::floating_surface::FloatingSurfaceHostMessage::PressTarget {
            name: name.to_owned(),
            role: format!("{:?}", ui::accesskit::Role::Button),
            identity: None,
            action: ui::window_targets::TargetAction::Activate,
            after_input: Some(INPUT.with(std::cell::Cell::get)),
            press: Some(1),
        },
    );
}

/// The accessibility node of the text field the event's title is typed in: the page's first
/// text input.
fn title_field(session: &mut Session) -> ui::accesskit::NodeId {
    let (id, _) = session
        .window
        .a11y()
        .into_iter()
        .find(|(_, node)| node.role() == ui::accesskit::Role::TextInput)
        .unwrap_or_else(|| panic!("the new event's page draws its title field"));
    id
}

/// What the title field holds, as assistive technology reads it.
fn title_value(session: &mut Session) -> String {
    let id = title_field(session);
    session
        .window
        .a11y()
        .into_iter()
        .find(|(node, _)| *node == id)
        .and_then(|(_, node)| node.value().map(str::to_owned))
        .unwrap_or_default()
}

/// The title the person sees and the scheduled event the workspace keeps agree after reopening.
#[test]
fn a_new_events_title_takes_the_keys_typed_after_a_click_in_it() {
    use tilolang_tilo::runtime::Value;

    let route = RouteSpec::app(CALENDAR, uuid::Uuid::new_v4());
    let bus = Rc::new(tilolang_process::testing::Bus::default());
    let open = |tab| {
        let spec =
            Spec::new(CALENDAR, route.cluster_id.to_string(), tab, "ada").in_language("en-US");
        Session::on_bus_window(&bus, &route, spec, Window::live)
    };
    let mut session = open(1);
    for place in ["Week", "Day", "Month"] {
        session.window.press_named(place);
        session.settle();
    }
    session
        .instance_host()
        .runtime()
        .set_clock(|| "2026-11-24T09:40:00Z".to_owned());
    session.instance_host().runtime().set_zone(|| 0);
    press_from_the_shell(&mut session, "New event");
    session.settle();
    let title = title_field(&mut session);
    let bounds = session
        .window
        .a11y()
        .into_iter()
        .find(|(node, _)| *node == title)
        .and_then(|(_, node)| node.bounds())
        .expect("the title field stands drawn");
    session.window.click_at(
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    // The person types at once, before the window drew a frame between the click and the keys.
    session.window.type_text("Dentist");
    session.settle();
    assert_eq!(
        title_value(&mut session),
        "Dentist",
        "a new event's title holds what the person typed in it"
    );

    let edited = page_as_drawn(&mut session);
    assert!(!edited.is_empty());
    for &frame in &edited {
        assert_eq!(
            frame,
            (bounds.y0, false),
            "typing keeps the title in place and removes draft dismissal: {edited:?}"
        );
    }

    session.close();
    let reopened = open(2);
    let host = reopened.instance_host();
    let root = host.root_of(CALENDAR).expect("the calendar");
    let Value::List(events) = host.runtime().read(&root, "events").expect("events") else {
        panic!("the calendar lists its events");
    };
    let [Value::Ref(event)] = events.as_slice() else {
        panic!("one event survives reopening: {events:?}");
    };
    for (field, expected) in [
        ("title", "Dentist"),
        ("start", "2026-11-24T09:45:00"),
        ("end", "2026-11-24T10:45:00"),
        ("day", "2026-11-24"),
        ("end_day", "2026-11-24"),
        ("timezone", "floating"),
    ] {
        assert_eq!(
            host.runtime().read(&event.target, field).expect(field),
            Value::text(expected),
            "{field}"
        );
    }
    assert_eq!(
        host.runtime()
            .read(&event.target, "all_day")
            .expect("all day"),
        Value::Bool(false)
    );
}

/// The page a new event opens, as each frame draws it once the page is there: where it stands
/// the title field, and whether it draws the action for discarding an empty event.
fn page_as_drawn(session: &mut Session) -> Vec<(f64, bool)> {
    let mut frames = Vec::new();
    for _ in 0..6 {
        session.settle_host();
        session.window.frame();
        let nodes = session.window.a11y();
        let frame = |name: &str| {
            nodes
                .iter()
                .find(|(_, node)| node.label().map(str::trim) == Some(name))
                .and_then(|(_, node)| node.bounds())
        };
        // The page, and not the list it opened from: a page is what offers the way back.
        if frame("Back").is_none() {
            continue;
        }
        let title = nodes
            .iter()
            .find(|(_, node)| node.role() == ui::accesskit::Role::TextInput)
            .and_then(|(_, node)| node.bounds())
            .map(|bounds| bounds.y0)
            .expect("the page draws its title field");
        frames.push((title, frame("Discard").is_some()));
    }
    frames
}

/// The page a new event opens shows as it will stay from its first frame.
#[test]
fn the_page_a_new_event_opens_stands_still_from_its_first_frame() {
    let mut session = Session::open(CALENDAR, "ada", Window::live);
    press_from_the_shell(&mut session, "New event");
    let frames = page_as_drawn(&mut session);
    assert!(!frames.is_empty(), "the page draws the title field");
    let settled = frames.last().copied();
    assert!(settled.is_some_and(|(_, discard)| discard), "{frames:?}");
    assert!(
        frames.iter().all(|frame| Some(*frame) == settled),
        "the page a new event opens stands still from its first frame: {frames:?}"
    );
}

/// The view a window of Calendar laid out at `size` draws for its week: the app's own tree, as
/// the window runs it.
fn a_weeks_tree(size: (u32, u32)) -> tilolang_runtime::UiNode {
    let mut session = Session::in_window(CALENDAR, "ada", size);
    let resource = format!("tl:{CALENDAR}:{}", root_id(&session, CALENDAR));
    session
        .invoke(None, None, &resource, "show-week", &serde_json::Map::new())
        .expect("the window goes to its week");
    session.settle();
    session
        .instance()
        .instance()
        .root_tree()
        .expect("the window draws its root")
}

/// The word a control of `kind` says in `prop`, for each of the tree's.
fn words_of(tree: &tilolang_runtime::UiNode, kind: &str, prop: &str) -> Vec<String> {
    tree.of_kind(kind)
        .into_iter()
        .filter_map(|node| node.props.get(prop))
        .filter_map(tilolang_runtime::Value::as_text)
        .map(str::to_owned)
        .collect()
}

/// A phone's week is the days it holds, one after another: a list reads where seven columns
/// leave a chip nothing of its title. Every day keeps its band, the band reads as the day it is
/// and not as a stored date, the day a person is on reads in the accent, and a day that holds
/// nothing says so.
#[test]
fn a_phones_week_reads_as_the_days_it_holds() {
    let tree = a_weeks_tree((390, 844));
    assert!(
        tree.of_kind("ui.Timeline").is_empty(),
        "a phone's week is no grid of seven columns"
    );
    let groups = words_of(&tree, "ui.ListItem", "group");
    assert_eq!(groups.len(), 7, "every day of the week stands: {groups:?}");
    assert!(
        groups.iter().all(|day| !day.starts_with("20")),
        "a band reads as the day a person knows: {groups:?}"
    );
    let dates = words_of(&tree, "ui.ListItem", "group_date");
    assert_eq!(
        dates.len(),
        7,
        "each band names the day it stands for, so today is found among them: {dates:?}"
    );
    // Each day describes the visible entries. A hidden calendar can
    // still hold plans, and one day's message cannot stand in for another.
    for day in tree.of_kind("ui.ListItem") {
        let quiet = day
            .of_kind("ui.Text")
            .into_iter()
            .filter(|text| {
                text.props
                    .get("value")
                    .and_then(tilolang_runtime::Value::as_text)
                    == Some("No entries shown")
                    && matches!(
                        text.props.get("secondary"),
                        Some(tilolang_runtime::Value::Bool(true))
                    )
            })
            .count();
        assert_eq!(quiet, 1, "empty day {:?}", day.props.get("group_date"));
    }
    assert!(
        !words_of(&tree, "ui.MenuButton", "label")
            .iter()
            .any(|words| words == "Jump"),
        "the period's two commands are the arrows already, so the phone's line holds"
    );
}

/// A desktop's week keeps the grid of its hours and its seven columns.
#[test]
fn a_windows_week_keeps_the_hours_of_its_days() {
    let tree = a_weeks_tree((1280, 800));
    assert!(
        !tree.of_kind("ui.Timeline").is_empty(),
        "a window's week is the timeline of its hours"
    );
    assert!(
        words_of(&tree, "ui.MenuButton", "label")
            .iter()
            .any(|words| words == "Jump"),
        "the window keeps its ways through the weeks"
    );
}

/// The press that makes an event hands its page the keyboard: the title takes the keys a person
/// types straight after it, without a click in the field first.
#[test]
fn a_new_events_title_takes_the_keys_typed_after_the_press_that_made_it() {
    let mut session = Session::open(CALENDAR, "ada", Window::live);
    press_from_the_shell(&mut session, "New event");
    session.settle();
    // The person types at once, as a person does whose press was New event.
    session.window.type_text("Walks walk");
    session.settle();
    assert_eq!(
        title_value(&mut session),
        "Walks walk",
        "the page a press opens holds the keyboard in its title"
    );
}
