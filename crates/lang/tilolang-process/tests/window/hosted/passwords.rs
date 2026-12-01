//! A vault with nothing in it: one empty state, one way to start it. The list column keeps the
//! entry that adds an item and no state of its own; the body's state says what is kept here and
//! offers the one control that starts it. At a phone's width, where one column shows, that state
//! is the screen the window opens on, not an empty list beside it.

use tilo_app_window::{UiNode, Value};

use super::{Session, find};

const PASSWORDS: &str = "so.tilo.passwords";
const SENTENCE: &str = "Logins, secure notes, Wi-Fi passwords and API keys you save are kept here.";

/// The shell the window composed of what its app sent.
fn composed(session: &mut Session) -> UiNode {
    session
        .hosted()
        .view()
        .and_then(tilo_app_window::AppWindow::composed)
        .cloned()
        .expect("the window composed its shell")
}

fn text(node: &UiNode, prop: &str) -> Option<String> {
    match node.props.get(prop) {
        Some(Value::Text(value)) => Some(value.clone()),
        _ => None,
    }
}

/// Every empty state the shell's part `part` holds, however deep.
fn part_states(shell: &UiNode, part: &str) -> Vec<UiNode> {
    fn walk(node: &UiNode, out: &mut Vec<UiNode>) {
        if node.kind == tilo_app_window::adapter::kind("EmptyState") {
            out.push(node.clone());
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    for child in shell.children.iter().filter(|child| {
        child.kind == tilo_app_window::adapter::PART
            && child.props.get("name") == Some(&Value::text(part))
    }) {
        walk(child, &mut out);
    }
    out
}

/// The button labelled `label` the shell's part `part` holds, however deep.
fn bar_buttons(shell: &UiNode, part: &str) -> Vec<String> {
    let mut buttons = Vec::new();
    let nodes: Vec<&UiNode> = shell
        .children
        .iter()
        .filter(|child| {
            child.kind == tilo_app_window::adapter::PART
                && child.props.get("name") == Some(&Value::text(part))
        })
        .flat_map(|child| child.children.iter())
        .collect();
    for node in nodes {
        for button in node.of_kind("ui.Button") {
            if let Some(label) = text(button, "label") {
                buttons.push(label);
            }
        }
    }
    buttons
}

/// The window's one way to start the first item: at a laptop's width the body's state says what
/// is kept here and offers the control that starts it; at a phone's width the same state stands
/// in the list. The bar does not repeat the control.
fn one_offer(session: &mut Session, width: u32) {
    let shell = composed(session);
    // The column a person sees: the body beside the list, or the list alone.
    let shown = if width < 500 { "overview" } else { "content" };
    let held = part_states(&shell, shown);
    let offering: Vec<String> = held
        .iter()
        .filter_map(|state| text(state, "action"))
        .filter(|action| action == "New item")
        .collect();
    let bar = bar_buttons(&shell, "actions");
    let bar_overview = bar_buttons(&shell, "overview_actions");
    let total = offering.len()
        + bar.iter().filter(|label| *label == "New item").count()
        + bar_overview
            .iter()
            .filter(|label| *label == "New item")
            .count();
    assert_eq!(
        total,
        1,
        "at {width} px the window offers New item once: {} empty-state offers in {shown}, bar \
         {bar:?} and {bar_overview:?}",
        offering.len()
    );
    assert!(
        held.iter()
            .filter_map(|state| text(state, "message"))
            .any(|message| message == SENTENCE),
        "the empty state says what the vault keeps: {held:?}"
    );
    assert!(
        held.iter()
            .filter_map(|state| text(state, "hint"))
            .any(|hint| hint == "Import passwords"),
        "the empty state offers the way to import passwords: {held:?}"
    );
    if width < 500 {
        // One column shows: it is the list pane, with its own header, and the state is its body.
        assert_eq!(
            text(&shell, "pane").as_deref(),
            Some("overview"),
            "a phone's width fronts the list, not the detail"
        );
        assert!(
            find(&shell, &|node| node.kind == tilo_app_window::adapter::PART
                && node.props.get("name") == Some(&Value::text("overview")))
            .is_some(),
            "the list column is still the places' and the entry's"
        );
    }
}

#[test]
fn a_vault_with_nothing_in_it_offers_one_way_to_start_it() {
    let _settled = ui::motion::testing::settled();
    for width in [1280u32, 390] {
        let mut session = Session::in_window(PASSWORDS, "ada", (width, 800));
        session.settle();
        one_offer(&mut session, width);
    }
}
