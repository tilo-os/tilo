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

fn named_part(key: &str, name: &str, children: Vec<UiNode>) -> UiNode {
    let mut node = UiNode::empty(PART, key);
    node.props.insert("name".to_owned(), Value::text(name));
    node.children = children;
    node
}

/// A list of `len` rows the app renders, each row as `row` makes it of its key and place.
fn list_of(len: usize, row: impl Fn(&str, usize) -> UiNode) -> Vec<ToUi> {
    // The list docked in the overview, as a list a window holds is, scrolls itself and builds
    // the rows it shows.
    let mut list = UiNode::empty(&kind("VirtualList"), "list");
    list.props.insert("in_column".to_owned(), Value::Bool(true));
    let mut docked = UiNode::empty(&kind("Docked"), "docked");
    docked.children.push(list);
    let mut shell = UiNode::empty(&kind("NavShell"), "shell");
    shell
        .children
        .push(named_part("shell#overview", "overview", vec![docked]));
    let keys = (0..len).map(|at| format!("rows/{at}")).collect::<Vec<_>>();
    let rows = keys
        .iter()
        .enumerate()
        .map(|(at, key)| row(key, at))
        .collect();
    vec![
        ToUi::Open {
            level: Level::Root,
            target: ResourceRef {
                id: ON.to_owned(),
                ty: "test.tasks".to_owned(),
            },
            tree: shell,
            front: None,
            capture_protected: false,
        },
        ToUi::Rows {
            level: Level::Root,
            list: "list".to_owned(),
            len: u32::try_from(len).expect("a list's length"),
            start: 0,
            keys,
            rows,
        },
        ToUi::Actions(catalogue(&[("rebind", "Rebind")])),
    ]
}

/// A plain row of a list, titled.
fn plain_row(key: &str, title: &str) -> UiNode {
    let mut item = UiNode::empty(&kind("ListItem"), key);
    let mut row = UiNode::empty(&kind("ListRow"), &format!("{key}#row"));
    row.props.insert("title".to_owned(), Value::text(title));
    item.children.push(row);
    item
}

/// A list of `len` rows, every row a plain one but the `hinted`th, which holds a key hint bound
/// to `rebind`.
fn long_list(len: usize, hinted: usize) -> Vec<ToUi> {
    list_of(len, |key, at| {
        if at != hinted {
            return plain_row(key, &format!("Row {at}"));
        }
        let mut item = UiNode::empty(&kind("ListItem"), key);
        let mut line = UiNode::empty("stack", &format!("{key}#line"));
        let mut held = hint("Change shortcut", "rebind");
        held.key = format!("{key}#hint");
        line.children.push(held);
        item.children.push(line);
        item
    })
}

/// A row a list builds only once it scrolls into view runs the action bound in it, and is
/// listed once, as a control built with the window is.
#[test]
fn a_row_scrolled_into_view_runs_the_action_bound_in_it() {
    let (mut app, mut harness) = shown(&long_list(400, 300));
    assert_eq!(
        listed(&mut harness, "rebind"),
        0,
        "the row stands far below what the window shows, so nothing built it yet"
    );
    // Each turn of the wheel glides the list to its place over the frames after it: the hint is
    // clicked once the list stands still with the hint in view, as a person clicks it.
    let hint = |harness: &ui::headless::Driver| harness.targets().get("rows/300#hint").copied();
    let still = |harness: &mut ui::headless::Driver| {
        let mut was = None;
        for _ in 0..1000 {
            harness.idle();
            let now = hint(harness);
            if now == was {
                return now;
            }
            was = now;
        }
        panic!("the list stands still after a turn of the wheel");
    };
    harness.send(&tilo_ui_base::synthetic_input::cursor_moved(640.0, 400.0));
    let mut stands = None;
    for _ in 0..400 {
        stands = still(&mut harness).filter(|at| at.y0 >= 0.0 && at.y1 <= 800.0);
        if stands.is_some() {
            break;
        }
        harness.scroll(0.0, -1.0);
    }
    assert!(stands.is_some(), "the row scrolls into view");
    assert_eq!(
        listed(&mut harness, "rebind"),
        1,
        "the row's action is listed once"
    );
    harness
        .click_named("rows/300#hint")
        .expect("the hint stands in its row");
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert!(
        ran(&told, "rebind"),
        "the row's hint runs its action: {told:?}"
    );
}

/// A command of a row's menu bound to an action is the row's control: the row lists it once, and
/// choosing it from the menu the row opens runs it. The menu is read anew as it opens, and its
/// command still runs where the host drains the row's controls.
#[test]
fn a_command_of_a_rows_menu_runs_the_action_bound_to_it() {
    let (mut app, mut harness) = shown(&list_of(3, |key, at| {
        let mut item = plain_row(key, &format!("Row {at}"));
        let mut command = UiNode::empty(&kind("MenuItem"), &format!("{key}#rebind"));
        command
            .props
            .insert("label".to_owned(), Value::text("Rebind the row"));
        let command = running(command, "choose", "rebind");
        item.children
            .push(named_part(&format!("{key}#menu"), "menu", vec![command]));
        item
    }));
    let rows = tilo_ui_base::widget::controls::action_control_bindings(drawn_window(&mut harness))
        .into_iter()
        .filter(|binding| {
            matches!(&binding.kind, tilo_ui_base::widget::ControlBindingKind::Action(address)
                if address.resource == ON && address.action == "rebind")
        })
        .map(|binding| binding.control_id)
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        ["rows/0/rebind", "rows/1/rebind", "rows/2/rebind"],
        "each row lists its command once"
    );
    let row = harness
        .a11y_node_named("Row 1")
        .and_then(|node| harness.a11y_node(node))
        .and_then(|node| node.bounds())
        .expect("the second row stands");
    harness.right_click_at(f64::midpoint(row.x0, row.x1), f64::midpoint(row.y0, row.y1));
    harness.relayout();
    let command = harness
        .a11y_node_named("Rebind the row")
        .and_then(|node| harness.a11y_node(node))
        .and_then(|node| node.bounds())
        .expect("the row's menu opens with its command");
    harness.click_at(
        f64::midpoint(command.x0, command.x1),
        f64::midpoint(command.y0, command.y1),
    );
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(
        told.iter()
            .filter(|message| matches!(message, ToApp::Invoke { address, .. }
                if address.resource == ON && address.action == "rebind"))
            .count(),
        1,
        "choosing the command runs its action once: {told:?}"
    );
}

/// A key a row answers, its press bound to an action, runs the action: the list reads the row's
/// keys anew as the key is pressed, and the press reaches the host where the row's own action
/// stands, listed once.
#[test]
fn a_rows_key_bound_to_an_action_runs_it() {
    let (mut app, mut harness) = shown(&list_of(3, |key, at| {
        let mut item = plain_row(key, &format!("Row {at}"));
        item.props
            .insert("keys".to_owned(), Value::List(vec![Value::text("s")]));
        running(item, "shortcut", "rebind")
    }));
    let rows = tilo_ui_base::widget::controls::action_control_bindings(drawn_window(&mut harness))
        .into_iter()
        .filter(|binding| {
            matches!(&binding.kind, tilo_ui_base::widget::ControlBindingKind::Action(address)
                if address.resource == ON && address.action == "rebind")
        })
        .map(|binding| binding.control_id)
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        ["rows/0/rebind", "rows/1/rebind", "rows/2/rebind"],
        "each row lists the action its key runs, once"
    );
    let row = harness
        .a11y_node_named("Row 1")
        .and_then(|node| harness.a11y_node(node))
        .and_then(|node| node.bounds())
        .expect("the second row stands");
    harness.click_at(f64::midpoint(row.x0, row.x1), f64::midpoint(row.y0, row.y1));
    drawn_window(&mut harness).flush();
    sent(&mut app);
    harness.key("s");
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(
        told.iter()
            .filter(|message| matches!(message, ToApp::Invoke { address, .. }
                if address.resource == ON && address.action == "rebind"))
            .count(),
        1,
        "the row's key runs its action once: {told:?}"
    );
}
