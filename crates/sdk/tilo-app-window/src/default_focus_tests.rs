//! The keyboard across a window whose content changes: a control the view marks as its default
//! takes the keyboard when the tree that shows it arrives and nothing in the window had it, while
//! a control the person is still in keeps it.

use super::*;
use crate::{Binding, Value};
use tilo_render_protocol::patch::local;

fn window() -> (local::End, AppWindow) {
    let (app, end) = local::pair();
    (app, AppWindow::new(Box::new(end), Vec::new()))
}

fn send(app: &mut local::End, batch: &[ToUi]) {
    app.send(wire::encode_batch(batch).expect("encodes"))
        .expect("sends");
}

fn doc() -> ResourceRef {
    ResourceRef {
        id: "doc".to_owned(),
        ty: "notes.Note".to_owned(),
    }
}

fn drawn(page: &[ToUi]) -> (local::End, ui::headless::Driver) {
    let (mut app, mut window) = window();
    send(&mut app, page);
    window.receive();
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (900, 700));
    harness.relayout();
    (app, harness)
}

fn window_of(harness: &mut ui::headless::Driver) -> &mut AppWindow {
    harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<AppWindow>())
        .expect("the window")
}

fn fired(app: &mut local::End) -> Vec<ToApp> {
    let mut out = Vec::new();
    while let Some(batch) = app.recv().expect("receives") {
        out.extend(wire::decode_batch::<ToApp>(&batch).expect("a batch"));
    }
    out.into_iter()
        .filter(|message| matches!(message, ToApp::Fire { .. }))
        .collect()
}

fn button(key: &str, label: &str, default: bool) -> UiNode {
    let mut button = UiNode::empty("ui.Button", key);
    button.props.insert("label".to_owned(), Value::text(label));
    if default {
        button
            .props
            .insert("default_focus".to_owned(), Value::Bool(true));
    }
    button
        .events
        .insert("press".to_owned(), wire::Event::default());
    button
}

fn page(key: &str, children: Vec<UiNode>) -> Vec<ToUi> {
    let mut root = UiNode::empty("stack", key);
    root.children = children;
    vec![ToUi::Open {
        level: Level::Root,
        target: doc(),
        tree: root,
        front: None,
        capture_protected: false,
    }]
}

/// A field the window shows, bound to the document's one field.
fn field() -> UiNode {
    let mut control = UiNode::empty("ui.TextInput", "form.name");
    control.binding = Some(Binding {
        field: Some(("doc/notes:a".to_owned(), "field".to_owned())),
        kind: Some("notes.Note".to_owned()),
        name: "Name".to_owned(),
    });
    control
        .props
        .insert("bind".to_owned(), Value::text("value"));
    control
}

/// The keyboard's place in the window, by the key of the control it is on.
fn focused(harness: &mut ui::headless::Driver) -> Option<String> {
    window_of(harness).focused_control()
}

/// Press Enter, and let the window report what the control it answered did.
fn press_enter(harness: &mut ui::headless::Driver) {
    harness.key("Enter");
    window_of(harness).flush();
}

/// A step whose control the person pressed is replaced by the next step's: the keyboard the
/// replaced control held has nowhere to stay, and the next step's default control takes it, so
/// Return presses it without a Tab first.
#[test]
fn a_swap_that_brings_in_a_default_control_puts_the_keyboard_on_it() {
    let (mut app, mut harness) = drawn(&page(
        "setup",
        vec![button("setup.next", "Continue", false)],
    ));
    assert!(
        harness.tab(false).is_some(),
        "the step's control takes the keyboard"
    );
    assert_eq!(focused(&mut harness).as_deref(), Some("setup.next"));

    send(
        &mut app,
        &page(
            "setup",
            vec![button("setup.ready", "Continue to desktop", true)],
        ),
    );
    window_of(&mut harness).receive();
    harness.relayout();
    harness.relayout();

    assert_eq!(
        focused(&mut harness).as_deref(),
        Some("setup.ready"),
        "the default control the next step brought in takes the keyboard"
    );
    assert_eq!(
        harness
            .focused_access_node()
            .and_then(|node| node.name)
            .as_deref(),
        Some("Continue to desktop"),
        "assistive technology hears the default control has the keyboard"
    );
    press_enter(&mut harness);
    assert_eq!(
        fired(&mut app),
        [ToApp::Fire {
            level: Level::Root,
            key: "setup.ready".to_owned(),
            event: "press".to_owned(),
            value: None,
            gesture: None,
        }],
        "Return presses the default control the step brought in"
    );
}

/// The window itself held the keyboard, as when the person never put it on a control: the default
/// control the tree brings in takes it.
#[test]
fn a_swap_that_brings_in_a_default_control_takes_the_keyboard_from_the_window() {
    let (mut app, mut harness) = drawn(&page(
        "setup",
        vec![button("setup.next", "Continue", false)],
    ));
    assert_eq!(focused(&mut harness), None, "no control has the keyboard");

    send(
        &mut app,
        &page(
            "setup",
            vec![button("setup.ready", "Continue to desktop", true)],
        ),
    );
    window_of(&mut harness).receive();
    harness.relayout();
    harness.relayout();

    assert_eq!(
        focused(&mut harness).as_deref(),
        Some("setup.ready"),
        "the default control takes the keyboard the window held"
    );
    press_enter(&mut harness);
    assert_eq!(
        fired(&mut app).len(),
        1,
        "Return presses the default control"
    );
}

/// A field the person is in survives the swap that brings a default control in, and keeps the
/// keyboard: what they type next is still the field's.
#[test]
fn a_swap_that_keeps_the_focused_field_leaves_the_keyboard_there() {
    let (mut app, mut harness) = drawn(&page("setup", vec![field()]));
    assert!(harness.tab(false).is_some(), "the field takes the keyboard");
    assert_eq!(focused(&mut harness).as_deref(), Some("form.name"));

    send(
        &mut app,
        &page(
            "setup",
            vec![field(), button("setup.ready", "Continue to desktop", true)],
        ),
    );
    window_of(&mut harness).receive();
    harness.relayout();
    harness.relayout();

    assert_eq!(
        focused(&mut harness).as_deref(),
        Some("form.name"),
        "the field the person is in keeps the keyboard, not the default the tree brought in"
    );
}

/// A window that opens puts the keyboard on its default control, as before.
#[test]
fn an_opening_window_puts_the_keyboard_on_its_default_control() {
    let (_app, mut harness) = drawn(&page("setup", vec![button("setup.one", "Continue", true)]));
    harness.send(&ui::winit::event::WindowEvent::Focused(true));
    harness.relayout();

    assert_eq!(
        focused(&mut harness).as_deref(),
        Some("setup.one"),
        "the window's default control has the keyboard"
    );
}
