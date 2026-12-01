//! An action a view binds to any event of a control runs through the action API, whichever way the
//! control fires the event: a press of its own, a handler it keeps, or a container it stands in.

use super::*;
use crate::adapter::{PART, kind};
use tilo_render_protocol::patch::local;

const ON: &str = "tl:test.tasks:root-Workspace";

fn window() -> (local::End, AppWindow) {
    let (app, end) = local::pair();
    (app, AppWindow::new(Box::new(end), Vec::new()))
}

fn send(app: &mut local::End, batch: &[ToUi]) {
    app.send(wire::encode_batch(batch).expect("encodes"))
        .expect("sends");
}

fn sent(app: &mut local::End) -> Vec<ToApp> {
    let mut out = Vec::new();
    while let Some(batch) = app.recv().expect("receives") {
        out.extend(wire::decode_batch::<ToApp>(&batch).expect("a batch"));
    }
    out
}

fn drawn_window(harness: &mut ui::headless::Driver) -> &mut AppWindow {
    harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<AppWindow>())
        .expect("the window")
}

/// `node` with its event `event` running the app's action `action`.
fn running(mut node: UiNode, event: &str, action: &str) -> UiNode {
    node.events.insert(
        event.to_owned(),
        wire::Event {
            invokes: Some(crate::Invocation {
                resource: ON.to_owned(),
                key: None,
                action: action.to_owned(),
                press: None,
                whole: false,
            }),
            ..wire::Event::default()
        },
    );
    node
}

fn button(label: &str, action: &str) -> UiNode {
    let mut node = UiNode::empty(&kind("Button"), &format!("page#{action}"));
    node.props.insert("label".to_owned(), Value::text(label));
    running(node, "press", action)
}

fn hint(label: &str, action: &str) -> UiNode {
    let mut node = UiNode::empty(&kind("InputHint"), &format!("page#{action}"));
    node.props.insert(
        "keys".to_owned(),
        Value::List(vec![Value::text("Ctrl"), Value::text("K")]),
    );
    node.props.insert("label".to_owned(), Value::text(label));
    running(node, "press", action)
}

fn chip(name: &str, action: &str) -> UiNode {
    let mut node = UiNode::empty(&kind("BarChip"), &format!("page#{action}"));
    node.props.insert("name".to_owned(), Value::text(name));
    running(node, "press", action)
}

/// A window showing `controls` in its content, and the catalogue publishing `actions`.
fn page(controls: Vec<UiNode>, actions: &[(&str, &str)]) -> Vec<ToUi> {
    let part = |name: &str, children: Vec<UiNode>| {
        let mut node = UiNode::empty(PART, &format!("shell#{name}"));
        node.props.insert("name".to_owned(), Value::text(name));
        node.children = children;
        node
    };
    let mut column = UiNode::empty("stack", "page");
    column.children = controls;
    let mut shell = UiNode::empty(&kind("NavShell"), "shell");
    shell
        .children
        .extend([part("overview", Vec::new()), part("content", vec![column])]);
    let mut target = ResourceRef {
        id: ON.to_owned(),
        ty: "test.tasks".to_owned(),
    };
    target.id = ON.to_owned();
    vec![
        ToUi::Open {
            level: Level::Root,
            target,
            tree: shell,
            front: None,
            capture_protected: false,
        },
        ToUi::Actions(catalogue(actions)),
    ]
}

fn catalogue(actions: &[(&str, &str)]) -> Vec<u8> {
    use tilo_actions::{ActionKind, ActionSpec, OperationKind, ResourceSpec};
    let mut spec = ResourceSpec::new(ON, "test.tasks", "Tasks");
    for (id, label) in actions {
        let mut action = ActionSpec::operation(
            *id,
            *label,
            OperationKind::Effect,
            "test.create",
            &serde_json::json!({}),
        )
        .expect("a test action");
        // An undoable step that runs at once: the window binds the control to it, where an
        // effect's press is handed to the app as the view's own event.
        action.type_mut().contract.kind = ActionKind::Undoable;
        spec = spec.with_action(action);
    }
    crate::catalogue::whole(&tilo_actions::api::survey(&[spec]))
}

fn shown(batch: &[ToUi]) -> (local::End, ui::headless::Driver) {
    let (mut app, mut window) = window();
    send(&mut app, batch);
    window.receive();
    assert!(window.failed().is_none(), "{:?}", window.failed());
    let mut harness = ui::headless::Driver::new(ui::State::new(), Box::new(window), (1280, 800));
    harness.relayout();
    sent(&mut app);
    (app, harness)
}

/// Click the control `name` with the pointer, and what the app heard of it. A pointer reaches the
/// widget's own press; an assistive technology's press is answered by the control's identity.
fn press(app: &mut local::End, harness: &mut ui::headless::Driver, name: &str) -> Vec<ToApp> {
    harness.relayout();
    let node = harness
        .a11y_node_named(name)
        .unwrap_or_else(|| panic!("the window draws {name:?}"));
    let bounds = harness
        .a11y_node(node)
        .and_then(|node| node.bounds())
        .unwrap_or_else(|| panic!("{name:?} stands somewhere"));
    harness.click_at(
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    drawn_window(harness).flush();
    sent(app)
}

fn ran(told: &[ToApp], action: &str) -> bool {
    told.iter().any(|message| {
        matches!(message, ToApp::Invoke { address, .. }
            if address.resource == ON && address.action == action)
    })
}

/// Each control's bound action runs through the API when the person presses it: a button that
/// holds its action, a key hint that stands in a pressable container, and a chip that keeps its
/// press as a handler.
#[test]
fn every_control_runs_the_action_bound_to_its_press() {
    let actions = [("new", "New"), ("rebind", "Rebind"), ("filter", "Filter")];
    let (mut app, mut harness) = shown(&page(
        vec![
            button("New note", "new"),
            hint("Change shortcut", "rebind"),
            chip("Open filter", "filter"),
        ],
        &actions,
    ));
    for (name, action) in [
        ("New note", "new"),
        ("Change shortcut", "rebind"),
        ("Open filter", "filter"),
    ] {
        let told = press(&mut app, &mut harness, name);
        assert!(ran(&told, action), "{name:?} runs {action:?}: {told:?}");
    }
}

fn checkbox(label: &str, action: &str) -> UiNode {
    let mut node = UiNode::empty(&kind("Checkbox"), &format!("page#{action}"));
    node.props.insert("label".to_owned(), Value::text(label));
    running(node, "check", action)
}

fn row(title: &str, action: &str) -> UiNode {
    let mut node = UiNode::empty(&kind("ListRow"), &format!("page#{action}"));
    node.props.insert("title".to_owned(), Value::text(title));
    running(node, "check", action)
}

/// How many controls the window lists to an agent for `action`.
fn listed(harness: &mut ui::headless::Driver, action: &str) -> usize {
    tilo_ui_base::widget::controls::action_control_bindings(drawn_window(harness))
        .iter()
        .filter(|binding| {
            matches!(&binding.kind, tilo_ui_base::widget::ControlBindingKind::Action(address)
                if address.resource == ON && address.action == action)
        })
        .count()
}

/// Each action bound to a control's event is one control to an agent: a control that holds the
/// binding its event carries lists it, and the window lists the actions of the rest, once.
#[test]
fn each_bound_action_is_listed_once() {
    let actions = [
        ("new", "New"),
        ("mark", "Mark"),
        ("tick", "Tick"),
        ("rebind", "Rebind"),
        ("filter", "Filter"),
    ];
    let (mut app, mut harness) = shown(&page(
        vec![
            button("New note", "new"),
            checkbox("Mark done", "mark"),
            row("First", "tick"),
            hint("Change shortcut", "rebind"),
            chip("Open filter", "filter"),
        ],
        &actions,
    ));
    for (action, _) in actions {
        assert_eq!(listed(&mut harness, action), 1, "{action:?} is listed once");
    }
    let told = press(&mut app, &mut harness, "Mark done");
    assert!(ran(&told, "mark"), "the checkbox runs its action: {told:?}");
}

/// A control whose props are taken in place with another action runs the new one, and lists it
/// in the old one's place.
#[test]
fn a_control_taken_in_place_runs_its_new_action() {
    let actions = [("rebind", "Rebind"), ("reset", "Reset")];
    let (mut app, mut harness) = shown(&page(vec![hint("Change shortcut", "rebind")], &actions));
    let mut moved = hint("Change shortcut", "rebind");
    moved.events.clear();
    let moved = running(moved, "press", "reset");
    send(&mut app, &page(vec![moved], &actions));
    drawn_window(&mut harness).receive();
    harness.relayout();
    sent(&mut app);
    assert_eq!(listed(&mut harness, "rebind"), 0, "the old action is gone");
    assert_eq!(
        listed(&mut harness, "reset"),
        1,
        "the new one is listed once"
    );
    let told = press(&mut app, &mut harness, "Change shortcut");
    assert!(ran(&told, "reset"), "the new action runs: {told:?}");
    assert!(!ran(&told, "rebind"), "the old one does not: {told:?}");
}

/// An action an event runs reaches the app as the invocation a button's press of it is, so the
/// app records the one history entry for either.
#[test]
fn an_event_runs_its_action_as_a_button_press_does() {
    let invoked = |control: UiNode, name: &str| {
        let (mut app, mut harness) = shown(&page(vec![control], &[("new", "New")]));
        press(&mut app, &mut harness, name)
            .into_iter()
            .filter(|message| matches!(message, ToApp::Invoke { .. }))
            .collect::<Vec<_>>()
    };
    let by_button = invoked(button("New note", "new"), "New note");
    let by_hint = invoked(hint("New note", "new"), "New note");
    assert_eq!(by_button.len(), 1, "{by_button:?}");
    assert_eq!(
        by_hint, by_button,
        "the same invocation, whichever control ran it"
    );
}
