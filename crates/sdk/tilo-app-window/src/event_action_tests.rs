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

/// Whose call each call of `action` is, as the window told the app.
fn press_named(told: &[ToApp], action: &str) -> Vec<wire::InvokedBy> {
    told.iter()
        .filter_map(|message| match message {
            ToApp::Invoke { address, by, .. } if address.action == action => Some(by.clone()),
            _ => None,
        })
        .collect()
}

/// One press that reaches two controls the window hands to its app (held input handed on): the
/// first call goes with the press, and the second is asked as the app's own, never sent as the
/// press used twice.
#[test]
fn a_press_the_window_hands_its_app_goes_with_one_call() {
    let mut batch = page(
        vec![button("New note", "new"), button("Rename", "rename")],
        &[],
    );
    // Effects: the window hands their presses to the app rather than binding the controls.
    let effect = |id: &str, label: &str| {
        tilo_actions::ActionSpec::operation(
            id,
            label,
            tilo_actions::OperationKind::Effect,
            "test.create",
            &serde_json::json!({}),
        )
        .expect("a test action")
    };
    let spec = tilo_actions::ResourceSpec::new(ON, "test.tasks", "Tasks")
        .with_action(effect("new", "New"))
        .with_action(effect("rename", "Rename"));
    batch.push(ToUi::Actions(crate::catalogue::whole(
        &tilo_actions::api::survey(&[spec]),
    )));
    let (mut app, mut harness) = shown(&batch);
    tilo_actions::remote::press_points::forget();
    tilo_ui_base::press::note(13);
    let told = press(&mut app, &mut harness, "New note");
    assert_eq!(press_named(&told, "new"), [wire::InvokedBy::Pressed(13)]);
    let told = press(&mut app, &mut harness, "Rename");
    assert_eq!(
        press_named(&told, "rename"),
        [wire::InvokedBy::Unproven],
        "the press went with the first call: {told:?}"
    );
    tilo_actions::remote::press_points::forget();
}

/// A call is the person's press only when the window was handling that press as the control
/// reported it: a click names the serial the compositor issued for it, and what is asked of the
/// window after that click's turn (a program acting on the control, an assistive technology's
/// press) names none, though the click is still the newest press the window handled.
#[test]
fn a_call_names_the_press_the_window_handled_and_no_later_one() {
    let (mut app, mut harness) = shown(&page(vec![button("New note", "new")], &[("new", "New")]));
    tilo_ui_base::press::note(9);
    let told = press(&mut app, &mut harness, "New note");
    assert_eq!(
        press_named(&told, "new"),
        [wire::InvokedBy::Pressed(9)],
        "the click's call names its press: {told:?}"
    );

    let control =
        tilo_ui_base::widget::controls::action_control_bindings(drawn_window(&mut harness))
            .into_iter()
            .find(|binding| {
                matches!(&binding.kind, tilo_ui_base::widget::ControlBindingKind::Action(address)
            if address.action == "new")
            })
            .expect("the button is listed")
            .control_id;
    drawn_window(&mut harness).act(UiEvent::Fire(control, "press".to_owned(), None, None));
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert!(
        told.iter()
            .any(|message| matches!(message, ToApp::Fire { .. } | ToApp::Invoke { .. })),
        "the act reached the app: {told:?}"
    );
    assert!(
        told.contains(&ToApp::Pressed(None)),
        "an act on the window outside the person's input names no press of theirs: {told:?}"
    );

    let node = harness
        .a11y_node_named("New note")
        .expect("the window draws the button");
    harness
        .perform_a11y_action(node, &tilo_ui_base::a11y::Action::Activate)
        .expect("the button takes a click");
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(
        press_named(&told, "new"),
        [wire::InvokedBy::Unproven],
        "an assistive technology's press names no press of the compositor's: {told:?}"
    );

    // The shell pressing the control for the person, with the serial the compositor issued
    // that window for it, names that press.
    harness
        .app_mut()
        .dispatch_a11y_action_pressed(node, &tilo_ui_base::a11y::Action::Activate, Some(11))
        .expect("the button takes the shell's press");
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(
        press_named(&told, "new"),
        [wire::InvokedBy::Pressed(11)],
        "the shell's press for the person names the serial issued for it: {told:?}"
    );
    tilo_ui_base::press::forget();
}

/// A window that hosts its app's instance sends what the person did as soon as the event is
/// handled, before the frame that runs what a control queued for it: the call that frame makes
/// is still the click's, and names its press.
#[test]
fn a_click_whose_call_runs_after_the_window_sent_its_input_names_its_press() {
    let (mut app, mut harness) = shown(&page(vec![button("New note", "new")], &[("new", "New")]));
    harness.relayout();
    let node = harness
        .a11y_node_named("New note")
        .expect("the window draws the button");
    let bounds = harness
        .a11y_node(node)
        .and_then(|node| node.bounds())
        .expect("the button stands somewhere");
    harness.set_coalesce_input_frames(true);
    tilo_ui_base::press::note(9);
    harness.press_and_hold_at(
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    harness.release_here();
    drawn_window(&mut harness).flush();
    harness.set_coalesce_input_frames(false);
    harness.poll_frame().expect("the frame lays out");
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(
        press_named(&told, "new"),
        [wire::InvokedBy::Pressed(9)],
        "the click's call names its press: {told:?}"
    );
    tilo_ui_base::press::forget();
}

/// A call the broker delivered to a window whose app runs elsewhere is refused there: the window
/// cannot tell that app who the call's caller is, so it never sends the call as anyone's.
#[test]
fn a_call_delivered_to_a_window_whose_app_runs_elsewhere_is_not_sent() {
    let (mut app, mut harness) = shown(&page(vec![button("New note", "new")], &[("new", "New")]));
    let scope = collaboration::invocation_scope::InvokerScope::delivered(
        tilo_actions::ActionInvoker::person("someone else"),
        tilo_actions::InvocationId::new(),
        None,
    );
    let told = press(&mut app, &mut harness, "New note");
    drop(scope);
    assert!(
        press_named(&told, "new").is_empty(),
        "the window sends the app no call for the delivered invocation: {told:?}"
    );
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

/// A row whose menu holds one command, bound to `rebind`.
fn menu_row(key: &str, at: usize) -> UiNode {
    let mut item = plain_row(key, &format!("Row {at}"));
    let mut command = UiNode::empty(&kind("MenuItem"), &format!("{key}#rebind"));
    command
        .props
        .insert("label".to_owned(), Value::text("Rebind the row"));
    let command = running(command, "choose", "rebind");
    item.children
        .push(named_part(&format!("{key}#menu"), "menu", vec![command]));
    item
}

/// The controls of the window listed as running `action`, by their ids.
fn listed_ids(harness: &mut ui::headless::Driver, action: &str) -> Vec<String> {
    tilo_ui_base::widget::controls::action_control_bindings(drawn_window(harness))
        .into_iter()
        .filter(|binding| {
            matches!(&binding.kind, tilo_ui_base::widget::ControlBindingKind::Action(address)
                if address.resource == ON && address.action == action)
        })
        .map(|binding| binding.control_id)
        .collect()
}

/// Where the window draws the node named `name`, when it does.
fn drawn_at(harness: &ui::headless::Driver, name: &str) -> Option<(f64, f64)> {
    let bounds = harness
        .a11y_node_named(name)
        .and_then(|node| harness.a11y_node(node))
        .and_then(|node| node.bounds())?;
    Some((
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    ))
}

/// How many of `told` invoke `action`.
fn invoked(told: &[ToApp], action: &str) -> usize {
    told.iter()
        .filter(|message| {
            matches!(message, ToApp::Invoke { address, .. }
            if address.resource == ON && address.action == action)
        })
        .count()
}

/// Open the menu of the row titled `row`.
fn open_menu(harness: &mut ui::headless::Driver, row: &str) {
    let (x, y) = drawn_at(harness, row).expect("the row stands");
    harness.right_click_at(x, y);
    harness.relayout();
}

/// A command of a row's menu bound to an action is the row's control: the row lists it once, and
/// choosing it from the menu the row opens runs it once.
#[test]
fn a_command_of_a_rows_menu_runs_the_action_bound_to_it() {
    let (mut app, mut harness) = shown(&list_of(3, menu_row));
    assert_eq!(
        listed_ids(&mut harness, "rebind"),
        ["rows/0/rebind", "rows/1/rebind", "rows/2/rebind"],
        "each row lists its command once"
    );
    open_menu(&mut harness, "Row 1");
    let (x, y) = drawn_at(&harness, "Rebind the row").expect("the menu opens with its command");
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(
        invoked(&told, "rebind"),
        1,
        "choosing it runs its action once: {told:?}"
    );
}

/// A command chosen from the menu of a row the app moved, or took away, while the menu stood
/// open runs its action once, through the queue the window drains: never twice, never silently
/// dropped. A menu the row took with it leaves nothing to choose.
#[test]
fn a_command_chosen_after_its_row_moved_or_went_runs_once() {
    let (mut app, mut harness) = shown(&list_of(3, menu_row));
    let change = |app: &mut local::End, harness: &mut ui::headless::Driver, change| {
        send(
            app,
            &[ToUi::RowsChanged {
                level: Level::Root,
                list: "list".to_owned(),
                len: 3,
                changes: vec![change],
            }],
        );
        drawn_window(harness).receive();
        harness.relayout();
    };
    open_menu(&mut harness, "Row 1");
    change(
        &mut app,
        &mut harness,
        wire::RowChange::Moved { from: 1, to: 2 },
    );
    let (x, y) = drawn_at(&harness, "Rebind the row").expect("the menu stands as its row moves");
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(
        invoked(&told, "rebind"),
        1,
        "the moved row's command runs once: {told:?}"
    );

    open_menu(&mut harness, "Row 0");
    send(
        &mut app,
        &[ToUi::RowsChanged {
            level: Level::Root,
            list: "list".to_owned(),
            len: 2,
            changes: vec![wire::RowChange::Removed { index: 0 }],
        }],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    // The menu stands with the row gone, or went with it: either way the command runs once if
    // chosen, for the app to refuse if its record went too, and nothing chosen runs nothing.
    let chosen = drawn_at(&harness, "Rebind the row");
    if let Some((x, y)) = chosen {
        harness.click_at(x, y);
        drawn_window(&mut harness).flush();
    }
    let told = sent(&mut app);
    assert_eq!(
        invoked(&told, "rebind"),
        usize::from(chosen.is_some()),
        "the gone row's command runs once when chosen: {told:?}"
    );
    assert!(
        drawn_window(&mut harness).failed().is_none(),
        "the window stands: {told:?}"
    );
}

/// A row's key handled by a call that passes the key on (`on shortcut(k): f(k)`) stays the view's
/// own event, carrying the key: the call takes an argument the press does not give, so the window
/// binds nothing and runs no action of its own.
#[test]
fn a_key_passed_on_to_the_view_reaches_it_with_the_key() {
    let (mut app, mut harness) = shown(&list_of(3, |key, at| {
        let mut item = plain_row(key, &format!("Row {at}"));
        item.props
            .insert("keys".to_owned(), Value::List(vec![Value::text("s")]));
        item.events
            .insert("shortcut".to_owned(), wire::Event::default());
        item
    }));
    assert!(listed_ids(&mut harness, "rebind").is_empty());
    let (x, y) = drawn_at(&harness, "Row 1").expect("the row stands");
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    sent(&mut app);
    harness.key("s");
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(invoked(&told, "rebind"), 0, "no action runs: {told:?}");
    assert!(
        told.iter().any(|message| matches!(message,
            ToApp::Fire { key, event, value: Some(Value::Text(pressed)), .. }
                if key.ends_with("rows/1") && event == "shortcut" && pressed == "s")),
        "the view hears its key: {told:?}"
    );
}

/// A key a row answers, its press bound to an action, runs the action: the list reads the row's
/// keys anew as the key is pressed, and the press reaches the host where the row's own action
/// stands, listed once.
#[test]
fn a_rows_key_bound_to_an_action_runs_it() {
    let (mut app, mut harness) = shown(&list_of(3, keyed_row));
    assert_eq!(
        listed_ids(&mut harness, "rebind"),
        ["rows/0/rebind", "rows/1/rebind", "rows/2/rebind"],
        "each row lists the action its key runs, once"
    );
    let (x, y) = drawn_at(&harness, "Row 1").expect("the row stands");
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    sent(&mut app);
    harness.key("s");
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(
        invoked(&told, "rebind"),
        1,
        "the row's key runs its action once: {told:?}"
    );
}

/// A row answering the key `s`, its press bound to `rebind`.
fn keyed_row(key: &str, at: usize) -> UiNode {
    let mut item = plain_row(key, &format!("Row {at}"));
    item.props
        .insert("keys".to_owned(), Value::List(vec![Value::text("s")]));
    running(item, "shortcut", "rebind")
}

/// The rows of a list of `len` the app renders at `range`, each answering a key bound to an
/// action.
fn keyed_rows(len: usize, range: std::ops::Range<usize>) -> ToUi {
    let range = range.start.min(len)..range.end.min(len);
    let keys: Vec<String> = range.clone().map(|at| format!("rows/{at}")).collect();
    let rows = keys
        .iter()
        .zip(range.clone())
        .map(|(key, at)| keyed_row(key, at))
        .collect();
    ToUi::Rows {
        level: Level::Root,
        list: "list".to_owned(),
        len: u32::try_from(len).expect("a list's length"),
        start: u32::try_from(range.start).expect("a row's place"),
        keys,
        rows,
    }
}

/// The rows the window holds anything of an event for.
fn rows_held(harness: &mut ui::headless::Driver) -> Vec<String> {
    drawn_window(harness)
        .reconciler
        .borrow()
        .adapter()
        .held_keys()
        .into_iter()
        .filter(|key| key.starts_with("rows/"))
        .collect()
}

/// What the window holds of a row's events goes with the row: a list of ten thousand rows read to
/// its end holds those of the rows the app renders now, and none once the app takes the rows
/// away.
#[test]
fn a_rows_events_are_let_go_with_the_row() {
    const LEN: usize = 10_000;
    let mut opened = list_of(0, menu_row);
    opened[1] = keyed_rows(LEN, 0..60);
    let (mut app, mut harness) = shown(&opened);
    assert!(
        rows_held(&mut harness)
            .iter()
            .any(|key| key.starts_with("rows/0")),
        "the first rows' events are held"
    );
    let (x, y) = drawn_at(&harness, "Row 0").expect("the first row stands");
    harness.click_at(x, y);
    harness.key("End");
    // The window asks for the rows it shows, and the app renders them, as it does over a socket.
    for _ in 0..20 {
        drawn_window(&mut harness).flush();
        for message in sent(&mut app) {
            if let ToApp::Rows { start, end, .. } = message {
                send(&mut app, &[keyed_rows(LEN, start as usize..end as usize)]);
            }
        }
        drawn_window(&mut harness).receive();
        harness.relayout();
        if drawn_at(&harness, &format!("Row {}", LEN - 1)).is_some() {
            break;
        }
    }
    assert!(
        drawn_at(&harness, &format!("Row {}", LEN - 1)).is_some(),
        "the list reaches its end"
    );
    let held = rows_held(&mut harness);
    assert!(
        !held.iter().any(|key| key.starts_with("rows/0")),
        "the first rows' events went with them: {held:?}"
    );
    assert!(
        held.len() < 500,
        "only the rows the app renders now are held: {}",
        held.len()
    );
    send(
        &mut app,
        &[ToUi::RowsChanged {
            level: Level::Root,
            list: "list".to_owned(),
            len: 0,
            changes: vec![wire::RowChange::Reset],
        }],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    let held = rows_held(&mut harness);
    assert!(
        held.is_empty(),
        "nothing of a row taken away is held: {held:?}"
    );
}

/// What the window holds of a standing control's event stays with it as the window composes again:
/// the app opening its view anew (a theme change, a reload) draws the tree it already showed, and
/// the button still runs its action. Only a view that no longer draws it takes its binding with it.
#[test]
fn a_standing_controls_binding_survives_the_windows_composes() {
    let controls = page(vec![button("New note", "new")], &[("new", "New")]);
    let (mut app, mut harness) = shown(&controls);
    send(&mut app, &controls);
    drawn_window(&mut harness).receive();
    harness.relayout();
    drawn_window(&mut harness).flush();
    sent(&mut app);
    let told = press(&mut app, &mut harness, "New note");
    assert!(
        told.iter()
            .any(|message| matches!(message, ToApp::Invoke { .. })),
        "the standing button still runs its action: {told:?}"
    );

    let without = page(Vec::new(), &[("new", "New")]);
    send(&mut app, &without);
    drawn_window(&mut harness).receive();
    harness.relayout();
    drawn_window(&mut harness).flush();
    let held = drawn_window(&mut harness)
        .reconciler
        .borrow()
        .adapter()
        .held_keys();
    assert!(
        !held.iter().any(|key| key.contains("page#new")),
        "the view's button left, and its binding went with it: {held:?}"
    );
}

#[test]
fn a_queued_menu_press_never_targets_the_replacement_row() {
    let _settled = ui::motion::testing::settled();
    let mut opened = list_of(1, menu_row);
    opened[2] = ToUi::Actions(catalogue(&[("rebind", "Rebind"), ("replace", "Replace")]));
    let (mut app, mut harness) = shown(&opened);
    open_menu(&mut harness, "Row 0");
    let (x, y) = drawn_at(&harness, "Rebind the row").unwrap();
    harness.click_at(x, y);
    // Receive the new page before flushing the person's press.
    let mut replacement = plain_row("rows/1", "Row 1");
    let mut command = UiNode::empty(&kind("MenuItem"), "rows/1#replace");
    command
        .props
        .insert("label".to_owned(), Value::text("Replace the row"));
    replacement.children.push(named_part(
        "rows/1#menu",
        "menu",
        vec![running(command, "choose", "replace")],
    ));
    send(
        &mut app,
        &[ToUi::Rows {
            level: Level::Root,
            list: "list".to_owned(),
            len: 1,
            start: 0,
            keys: vec!["rows/1".to_owned()],
            rows: vec![replacement],
        }],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(invoked(&told, "rebind"), 1);
    assert_eq!(invoked(&told, "replace"), 0);
    assert!(drawn_at(&harness, "Row 0").is_none());
    assert!(listed_ids(&mut harness, "rebind").is_empty());
    assert_eq!(listed_ids(&mut harness, "replace"), ["rows/1/replace"]);
    open_menu(&mut harness, "Row 1");
    let (x, y) = drawn_at(&harness, "Replace the row").unwrap_or_else(|| {
        panic!(
            "controls {:?}",
            harness
                .a11y_nodes()
                .iter()
                .filter_map(|(_, n)| n.label())
                .collect::<Vec<_>>()
        )
    });
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(invoked(&told, "replace"), 1);
    assert_eq!(invoked(&told, "rebind"), 0);
}

#[test]
fn a_queued_menu_press_survives_removal_without_targeting_a_reused_row_key() {
    reuse_after_removal(true);
}

#[test]
fn a_queued_menu_press_survives_same_frame_row_key_reuse() {
    reuse_after_removal(false);
}

fn reuse_after_removal(draw_removal: bool) {
    let _settled = ui::motion::testing::settled();
    let mut opened = list_of(1, menu_row);
    opened[2] = ToUi::Actions(catalogue(&[("rebind", "Rebind"), ("replace", "Replace")]));
    let (mut app, mut harness) = shown(&opened);
    open_menu(&mut harness, "Row 0");
    let (x, y) = drawn_at(&harness, "Rebind the row").unwrap();
    harness.click_at(x, y);
    // Remove the original row before reusing its key for another action.
    send(
        &mut app,
        &[ToUi::RowsChanged {
            level: Level::Root,
            list: "list".to_owned(),
            len: 0,
            changes: vec![wire::RowChange::Removed { index: 0 }],
        }],
    );
    drawn_window(&mut harness).receive();
    if draw_removal {
        harness.relayout();
        assert!(drawn_at(&harness, "Row 0").is_none());
        assert!(listed_ids(&mut harness, "rebind").is_empty());
    }
    let mut replacement = plain_row("rows/0", "Row 1");
    let mut command = UiNode::empty(&kind("MenuItem"), "rows/0#replace");
    command
        .props
        .insert("label".to_owned(), Value::text("Replace the row"));
    replacement.children.push(named_part(
        "rows/0#menu",
        "menu",
        vec![running(command, "choose", "replace")],
    ));
    send(
        &mut app,
        &[ToUi::Rows {
            level: Level::Root,
            list: "list".to_owned(),
            len: 1,
            start: 0,
            keys: vec!["rows/0".to_owned()],
            rows: vec![replacement],
        }],
    );
    drawn_window(&mut harness).receive();
    harness.relayout();
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(invoked(&told, "rebind"), 1);
    assert_eq!(invoked(&told, "replace"), 0);
    assert!(drawn_at(&harness, "Row 0").is_none());
    assert!(listed_ids(&mut harness, "rebind").is_empty());
    assert_eq!(listed_ids(&mut harness, "replace"), ["rows/0/replace"]);
    open_menu(&mut harness, "Row 1");
    let (x, y) = drawn_at(&harness, "Replace the row").unwrap_or_else(|| {
        panic!(
            "controls {:?}",
            harness
                .a11y_nodes()
                .iter()
                .filter_map(|(_, n)| n.label())
                .collect::<Vec<_>>()
        )
    });
    harness.click_at(x, y);
    drawn_window(&mut harness).flush();
    let told = sent(&mut app);
    assert_eq!(invoked(&told, "replace"), 1);
    assert_eq!(invoked(&told, "rebind"), 0);
}
