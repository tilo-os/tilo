//! A new event's page: it shows as it will stay from its first frame, and the title it draws
//! takes the keys a person types in it.

use super::*;

/// The calendar, whose New event opens a page of the event it just made.
const CALENDAR: &str = "so.tilo.calendar";

/// The shell presses the control `name` of the window's content, as the session presses the
/// control a walk names: over the window's own host connection, never through its pointer, after
/// the input the window last received (the serial the session names with a press).
fn press_from_the_shell(session: &mut Session, name: &str) {
    let after_input = Some(INPUT.with(std::cell::Cell::get));
    let message = ui::floating_surface::FloatingSurfaceHostMessage::PressTarget {
        name: name.to_owned(),
        role: format!("{:?}", ui::accesskit::Role::Button),
        identity: None,
        action: ui::window_targets::TargetAction::Activate,
        after_input,
    };
    match &mut session.window {
        Window::Harness(window) => window.app_mut().test_deliver_host_message(message),
        Window::Live(app) => app.test_deliver_host_message(message),
    }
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

/// New event, a press in the title, and the title typed: the field holds the words.
#[test]
fn a_new_events_title_takes_the_keys_typed_after_a_click_in_it() {
    let mut session = Session::open(CALENDAR, "ada", Window::live);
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
}

/// The page a new event opens, as each frame draws it once the page is there: where it stands
/// the title field, and whether it draws the banner that says the event is still empty.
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
        let emptied = frame("This event is still empty").is_some();
        frames.push((title, emptied));
    }
    frames
}

/// The page a new event opens shows as it will stay from its first frame: the banner it comes
/// with stands there too, so nothing a person aims at moves as the page appears.
#[test]
fn the_page_a_new_event_opens_stands_still_from_its_first_frame() {
    let mut session = Session::open(CALENDAR, "ada", Window::live);
    press_from_the_shell(&mut session, "New event");
    let frames = page_as_drawn(&mut session);
    assert!(!frames.is_empty(), "the page draws the title field");
    let settled = frames.last().copied();
    assert!(
        frames.iter().all(|frame| Some(*frame) == settled),
        "the page a new event opens stands still from its first frame: {frames:?}"
    );
}
