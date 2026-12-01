//! Shortcuts' Add a step sheet: the block a person picks stands in the draft, and the sheet
//! closes on the write the pick made.

use super::*;

/// The app whose sheet a person picks a block from.
const SHORTCUTS: &str = "so.tilo.shortcuts";

/// The words the window draws, as its accessibility tree carries the ones it shows.
fn drawn(session: &mut Session) -> Vec<String> {
    session
        .window
        .a11y()
        .into_iter()
        .filter(|(_, node)| !node.is_hidden())
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect()
}

/// The accessibility node labelled `name` that stands drawn.
fn node(session: &mut Session, name: &str) -> ui::accesskit::NodeId {
    session
        .window
        .a11y()
        .into_iter()
        .find(|(_, node)| !node.is_hidden() && node.label().map(str::trim) == Some(name))
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("the window draws {name:?}: {:?}", drawn(session)))
}

/// A person picks If in the Add a step sheet: the step stands in the draft, and the sheet closes
/// on the write the pick made.
#[test]
fn picking_if_in_the_add_a_step_sheet_adds_the_step_and_closes_the_sheet() {
    let mut session = Session::open(SHORTCUTS, "ada", Window::live);
    session.settle();
    session.window.press_named("New shortcut");
    session.settle();
    session.window.press_named("Add step");
    session.settle();
    let if_row = node(&mut session, "If");
    session
        .window
        .a11y_action(if_row, &ui::a11y::Action::Activate);
    session.settle();
    let shown = drawn(&mut session);
    assert!(
        !shown.iter().any(|name| name == "Add a step"),
        "the sheet closes once the step is in the draft: {shown:?}"
    );
    assert!(
        shown.iter().any(|name| name == "Move up"),
        "the step stands in the draft with its own controls: {shown:?}"
    );
}
