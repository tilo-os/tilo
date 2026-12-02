//! A library row opens what the list answers for it when the shell presses it by the words the
//! window lists, as a walk does. A row of a list answers no activation of its own: the list's
//! `on activate` is where a view says what opening one of its rows does, and a view that says it
//! on the item's row instead leaves the press selecting the row.

use super::*;

/// The Hex Editor, whose library row opens the buffer it stands for.
const HEX: &str = "so.tilo.hex-editor";

/// Diff & Merge, whose library row opens the comparison it stands for.
const DIFFMERGE: &str = "so.tilo.diffmerge";

/// The shell presses the control `name` the window's content lists as `role`, as the session
/// presses the control a walk names: over the window's own host connection, never through its
/// pointer.
fn press_from_the_shell(session: &mut Session, name: &str, role: ui::accesskit::Role) {
    let message = ui::floating_surface::FloatingSurfaceHostMessage::PressTarget {
        name: name.to_owned(),
        role: format!("{role:?}"),
        identity: None,
        action: ui::window_targets::TargetAction::Activate,
        after_input: None,
        // The serial the compositor issues the window for the person's press, as the session
        // names it with every press it makes for them.
        press: Some(1),
    };
    match &mut session.window {
        Window::Harness(window) => window.app_mut().test_deliver_host_message(message),
        Window::Live(app) => app.test_deliver_host_message(message),
    }
}

/// The role the window lists the list row `name` under: the one the shell names a press with.
/// A view's title may say the same words as a row of it, so the row is the one asked for.
fn row_role(session: &mut Session, name: &str) -> ui::accesskit::Role {
    let shown = session.window.a11y();
    if let Some((_, node)) = shown.iter().find(|(_, node)| {
        node.role() == ui::accesskit::Role::ListItem && node.label().map(str::trim) == Some(name)
    }) {
        return node.role();
    }
    let listed: Vec<String> = shown
        .into_iter()
        .filter_map(|(_, node)| {
            node.label()
                .map(|label| format!("{:?}: {}", node.role(), label.trim()))
        })
        .collect();
    panic!("the window lists no row {name:?}: {listed:?}");
}

/// Every label the window's tree says to a reader.
fn said(session: &mut Session) -> Vec<String> {
    session
        .window
        .a11y()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
        .collect()
}

/// Whether the window shows a page of its own beside the library: the buffer it opened.
fn on_a_page(session: &Session) -> bool {
    session.instance().instance().detail_tree().is_some()
}

/// A Hex Editor with one empty buffer its library lists.
fn with_a_buffer() -> Session {
    let mut session = Session::open(HEX, "ada", Window::live);
    press_from_the_shell(&mut session, "New empty file", ui::accesskit::Role::Button);
    session.settle();
    assert!(
        said(&mut session).iter().any(|said| said == "Untitled.bin"),
        "the library lists the empty buffer"
    );
    assert!(
        !on_a_page(&session),
        "an empty buffer starts on the library, not on its page"
    );
    session
}

/// The shell presses the buffer its library lists: the buffer opens, its page shown beside it.
#[test]
fn the_shells_press_of_a_library_row_opens_its_buffer() {
    let mut session = with_a_buffer();
    let role = row_role(&mut session, "Untitled.bin");
    press_from_the_shell(&mut session, "Untitled.bin", role);
    session.settle();
    assert!(
        on_a_page(&session),
        "pressing the row opened the buffer's page"
    );
}

/// A screen reader activating the same node runs what the row opens, as a person's press on the
/// row itself does.
#[test]
fn activating_the_library_row_opens_its_buffer() {
    let mut session = with_a_buffer();
    let node = session
        .window
        .node_named("Untitled.bin")
        .expect("the library lists the empty buffer")
        .0;
    session
        .window
        .a11y_action(node, &ui::a11y::Action::Activate);
    session.settle();
    assert!(
        on_a_page(&session),
        "activating the row opened the buffer's page"
    );
}

/// The name of a list row the window draws, and the role the shell presses it by: what the
/// sample load left the library holding, whatever the sample engine named the comparison.
fn a_row(session: &mut Session) -> (String, ui::accesskit::Role) {
    let shown = session.window.a11y();
    if let Some((_, node)) = shown
        .iter()
        .find(|(_, node)| node.role() == ui::accesskit::Role::ListItem && node.bounds().is_some())
        && let Some(label) = node.label()
    {
        return (label.trim().to_owned(), node.role());
    }
    let listed: Vec<String> = shown
        .into_iter()
        .filter_map(|(_, node)| {
            node.label()
                .map(|label| format!("{:?}: {}", node.role(), label.trim()))
        })
        .collect();
    panic!("the window draws no list row: {listed:?}");
}

/// Diff & Merge's library row opens the comparison it stands for, as a person pressing it does.
#[test]
fn the_shells_press_of_a_comparison_opens_it() {
    let mut session = Session::open(DIFFMERGE, "ada", Window::live);
    press_from_the_shell(&mut session, "Load sample", ui::accesskit::Role::Button);
    session.settle();
    assert!(!on_a_page(&session), "the sample loads into the library");
    let (name, role) = a_row(&mut session);
    press_from_the_shell(&mut session, &name, role);
    session.settle();
    assert!(
        on_a_page(&session),
        "pressing the row opened the comparison's page"
    );
}

/// Where the list row `name` stands in the window: where a person's pointer lands on it.
fn row_where(session: &mut Session, name: &str) -> (f64, f64) {
    session
        .window
        .a11y()
        .into_iter()
        .find_map(|(_, node)| {
            (node.role() == ui::accesskit::Role::ListItem
                && node.label().map(str::trim) == Some(name))
            .then(|| node.bounds())
            .flatten()
        })
        .map_or_else(
            || panic!("the window draws no row {name:?}"),
            |rect| (rect.x0.midpoint(rect.x1), rect.y0.midpoint(rect.y1)),
        )
}

/// A person's single click on a library row opens its buffer, as a click on a file in Files
/// opens it: the walk that presses rows presses them with the pointer.
#[test]
fn a_pointer_click_on_a_library_row_opens_its_buffer() {
    let mut session = with_a_buffer();
    let (x, y) = row_where(&mut session, "Untitled.bin");
    session.window.click_at(x, y);
    session.settle();
    assert!(
        on_a_page(&session),
        "one click on the row opened the buffer's page"
    );
}
