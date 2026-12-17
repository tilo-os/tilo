//! A window tells the shell what its own content offers by name, and acts on
//! what the shell presses there: one description per change of its tree, and
//! every press through the path an assistive technology's activation takes.

#![cfg(all(feature = "native", unix))]

use std::cell::Cell;
use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::rc::Rc;

use crate::floating_surface::{
    FloatingSurfaceClientMessage, FloatingSurfaceHostMessage, FloatingSurfaceServiceClient,
    Recipient, RecipientKind,
};
use crate::window_targets::{TargetAction, WindowTarget};
use tilo_process_services::time::{Duration, now, testing::MonotonicHold};
use tilo_ui_base::component::Described;

use super::App;
use super::AppSurface;
use super::testing::{app_with_root, layout};

/// A window showing one button, `go`, counting its presses, on a shell-ui
/// connection whose shell end the test holds.
fn window() -> (App, UnixStream, Rc<Cell<u32>>) {
    let pressed = Rc::new(Cell::new(0));
    let count = Rc::clone(&pressed);
    let button =
        crate::widget::Button::new("go", "Go").on_click(move || count.set(count.get() + 1));
    let column = crate::widget::Column::new().push(Box::new(button));
    let mut app = app_with_root(crate::State::new(), Box::new(column));
    let (app_side, shell_side) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    layout(&mut app);
    (app, shell_side, pressed)
}

/// What the window wrote on its connection since the last call, whole frames
/// only.
fn sent(shell: &mut UnixStream) -> Vec<FloatingSurfaceClientMessage> {
    shell.set_nonblocking(true).unwrap();
    let mut text = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match shell.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => text.extend_from_slice(&chunk[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("the connection broke: {error}"),
        }
    }
    let whole = text
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(&[][..], |end| &text[..end]);
    String::from_utf8(whole.to_vec())
        .expect("frames are text")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line.trim()).expect("a shell-ui frame"))
        .collect()
}

/// Tell the window the shell pressed the control `name` of its content, as a walk does.
fn press_from_the_shell(app: &mut App, name: &str, role: &str) {
    app.test_deliver_host_message(FloatingSurfaceHostMessage::PressTarget {
        name: name.to_owned(),
        role: role.to_owned(),
        identity: None,
        action: TargetAction::Activate,
        after_input: None,
        press: None,
    });
}

/// The names the window last told the shell a press by name reaches, after a pass of its own:
/// the controls its tree holds now, drawn or not.
fn described(app: &mut App, shell: &mut UnixStream) -> Option<Vec<WindowTarget>> {
    app.pump_floating_surface_service();
    sent(shell)
        .into_iter()
        .filter_map(|message| match message {
            FloatingSurfaceClientMessage::WindowPressNames { targets, .. } => Some(targets),
            _ => None,
        })
        .next_back()
}

/// What the frame just drawn shows, as the shell was told: the controls of the frame on the
/// screen, a pass after the app drew it.
fn drawn_frame(app: &mut App, shell: &mut UnixStream) -> Option<Vec<WindowTarget>> {
    layout(app);
    app.pump_floating_surface_service();
    sent(shell)
        .into_iter()
        .filter_map(|message| match message {
            FloatingSurfaceClientMessage::WindowTargets { targets, .. } => Some(targets),
            _ => None,
        })
        .next_back()
}

/// A window showing a map, the sentence under it that says whose data it is, and a button.
fn map_window() -> (App, UnixStream) {
    let map = tilo_ui_map::Map::from_props(
        "map",
        tilo_ui_map::MapProps {
            name: Some("Map".to_owned()),
            ..tilo_ui_map::MapProps::default()
        },
    );
    let sentence = crate::widget::Text::new("Map data and map tiles © OpenStreetMap contributors.");
    let button = crate::widget::Button::new("go", "Go");
    // A map fills the room it stands in, as it does in a window: laid on the window's own ground,
    // it is given the whole of it.
    let window = crate::widget::Stack::new()
        .push(Box::new(map))
        .push(Box::new(sentence))
        .push(Box::new(button));
    let mut app = app_with_root(crate::State::new(), Box::new(window));
    layout(&mut app);
    let (app_side, shell_side) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    (app, shell_side)
}

/// What a window shows is what a person sees in it, not only what they press: a map and the
/// sentence under it are named where they stand, though neither answers a press, as the button
/// beside them is.
#[test]
fn a_map_and_its_sentence_are_described_though_nothing_is_pressed_on_them() {
    let (mut app, mut shell) = map_window();
    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    let shown: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();

    let map = targets
        .iter()
        .find(|target| target.name == "Map")
        .unwrap_or_else(|| panic!("the map stands on the window: {shown:?}"));
    assert!(
        map.actions.is_empty(),
        "nothing is pressed on the map itself: {:?}",
        map.actions
    );
    assert!(
        map.rect[2] > map.rect[0] && map.rect[3] > map.rect[1],
        "the map is described where it is drawn: {:?}",
        map.rect
    );

    let said = targets
        .iter()
        .find(|target| target.name == "Map data and map tiles © OpenStreetMap contributors.")
        .unwrap_or_else(|| panic!("the sentence under the map is on the window: {shown:?}"));
    assert!(
        said.actions.is_empty(),
        "a sentence answers no press: {:?}",
        said.actions
    );
    assert!(
        said.rect[2] > said.rect[0] && said.rect[3] > said.rect[1],
        "the sentence is described where it is drawn: {:?}",
        said.rect
    );

    let go = targets
        .iter()
        .find(|target| target.name == "Go")
        .expect("the button beside them is offered");
    assert_eq!(go.actions, vec![TargetAction::Activate]);
}

/// What a field holds is on the window, and so is the hint it shows while it holds nothing: a
/// screen reader reads the value and the hint of the field's own node, and a caller finds either
/// where the field stands. Each is the field itself, so a press on those words lands in it.
#[test]
fn a_field_shows_its_value_and_its_hint_where_it_stands() {
    let mut typed = crate::widget::TextInput::local()
        .with_id("name")
        .with_accessible_name("Name")
        .with_placeholder("Your name");
    typed.set_text("Build box");
    let empty = crate::widget::TextInput::local()
        .with_id("org")
        .with_accessible_name("Organization")
        .with_placeholder("Where they work");
    let column = crate::widget::Column::new()
        .push(Box::new(typed))
        .push(Box::new(empty));
    let mut app = app_with_root(crate::State::new(), Box::new(column));
    layout(&mut app);
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    let shown: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();

    let value = targets
        .iter()
        .find(|target| target.name == "Build box")
        .unwrap_or_else(|| panic!("the value typed into the field stands there: {shown:?}"));
    assert_eq!(
        value.actions,
        vec![TargetAction::Activate],
        "the value is the field's own words, so pressing them reaches the field"
    );
    assert!(
        value.rect[2] > value.rect[0] && value.rect[3] > value.rect[1],
        "the value stands where its field is drawn: {:?}",
        value.rect
    );

    let hint = targets
        .iter()
        .find(|target| target.name == "Where they work")
        .unwrap_or_else(|| panic!("the hint of the empty field stands there: {shown:?}"));
    assert_eq!(
        hint.actions,
        vec![TargetAction::Activate],
        "the hint is the field's own words, so pressing them reaches the field"
    );

    let name = targets
        .iter()
        .find(|target| target.name == "Name")
        .expect("the field itself is still offered by its name");
    assert_eq!(name.actions, vec![TargetAction::Activate]);
}

/// A table's cells are read by the words they show, as a person reads the row: a query's result
/// is found by its values, not only by its column's name.
#[test]
fn a_tables_cells_are_found_by_the_words_they_show() {
    use crate::widget::data_table::{ColumnDef, ColumnWidth, DataTable};
    struct Note {
        id: String,
        body: String,
    }
    let columns = vec![
        ColumnDef::new("id", "id", ColumnWidth::Flex(1.0)).with_text(|row: &Note| row.id.clone()),
        ColumnDef::new("body", "body", ColumnWidth::Flex(1.0))
            .with_text(|row: &Note| row.body.clone()),
    ];
    let mut table = DataTable::new(columns).with_viewport(200.0, 36.0);
    table.set_rows(
        [("1", "first"), ("2", "second")]
            .into_iter()
            .map(|(id, body)| Note {
                id: id.to_owned(),
                body: body.to_owned(),
            })
            .collect(),
    );
    let mut app = app_with_root(crate::State::new(), Box::new(table));
    layout(&mut app);
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    let shown: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();
    for value in ["first", "second"] {
        let cell = targets
            .iter()
            .find(|target| target.name == value && target.role == "Cell")
            .unwrap_or_else(|| panic!("the cell showing {value:?} is found by it: {shown:?}"));
        assert!(
            cell.rect[2] > cell.rect[0] && cell.rect[3] > cell.rect[1],
            "the words stand where their cell is drawn: {:?}",
            cell.rect
        );
    }
}

/// A field answers to the words it shows, not only the name beside it: pressing the hint an
/// empty field shows, or the text it holds, puts the keyboard in the field itself, as a person's
/// pointer on those words does.
#[test]
fn pressing_the_words_a_field_shows_puts_the_keyboard_in_it() {
    let field = crate::widget::TextInput::local()
        .with_id("sql")
        .with_accessible_name("SQL")
        .with_placeholder("Write a SQL query");
    let mut app = app_with_root(crate::State::new(), Box::new(field));
    layout(&mut app);
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    let hint = targets
        .iter()
        .find(|target| target.name == "Write a SQL query")
        .expect("the hint the field shows stands there");
    assert_eq!(hint.role, "TextInput", "the hint is the field's own words");
    assert_eq!(
        hint.actions,
        vec![TargetAction::Activate],
        "the hint presses the field it stands in"
    );
    layout(&mut app);
    assert!(
        app.focused_node.is_none(),
        "the field starts without the keyboard"
    );

    press(
        &mut shell,
        "Write a SQL query",
        "TextInput",
        TargetAction::Activate,
    );
    app.pump_floating_surface_service();
    let focused = app
        .focused_node
        .expect("pressing the hint put the keyboard in the field");
    assert!(
        app.inspect_node(focused, |widget| widget.is_focused())
            .unwrap_or(false),
        "the field is drawn as focused after its own words were pressed"
    );
}

/// A field that holds text answers to the words it holds too: pressing them reaches the field,
/// as pressing the hint of an empty one does.
#[test]
fn pressing_the_text_a_field_holds_reaches_it() {
    let words = "http://127.0.0.1:9/users";
    let mut field = crate::widget::TextInput::local()
        .with_id("url")
        .with_accessible_name("Request URL")
        .with_placeholder("Enter a URL");
    field.set_text(words);
    let mut app = app_with_root(crate::State::new(), Box::new(field));
    layout(&mut app);
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    let value = targets
        .iter()
        .find(|target| target.name == words)
        .expect("the text the field holds stands where the field does");
    assert_eq!(
        value.actions,
        vec![TargetAction::Activate],
        "the field's own text presses the field"
    );
    layout(&mut app);
    assert!(
        app.focused_node.is_none(),
        "the field starts without the keyboard"
    );

    press(&mut shell, words, "TextInput", TargetAction::Activate);
    app.pump_floating_surface_service();
    let focused = app
        .focused_node
        .expect("pressing the text the field holds put the keyboard in it");
    assert!(
        app.inspect_node(focused, |widget| widget.is_focused())
            .unwrap_or(false),
        "the field is drawn as focused after the text it holds was pressed"
    );
}

/// A place that holds nothing is a group named by its title and described by its message: what a
/// person reads under the title is what a caller reads beside it, and the action stays a control.
#[test]
fn an_empty_states_message_is_described_beside_its_title() {
    let state = crate::widget::EmptyState::new("No notes yet")
        .with_message("Write the first one from the box above.")
        .with_action("New note");
    let mut app = app_with_root(crate::State::new(), Box::new(state));
    layout(&mut app);
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    let shown: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();

    let title = targets
        .iter()
        .find(|target| target.name == "No notes yet")
        .unwrap_or_else(|| panic!("the title is what the region says it is: {shown:?}"));
    assert!(title.actions.is_empty(), "a region answers no press");
    let message = targets
        .iter()
        .find(|target| target.name == "Write the first one from the box above.")
        .unwrap_or_else(|| panic!("the message is described under the title: {shown:?}"));
    assert!(message.actions.is_empty(), "a sentence answers no press");
    let action = targets
        .iter()
        .find(|target| target.name == "New note")
        .expect("the region's action is a control a press reaches");
    assert_eq!(action.actions, vec![TargetAction::Activate]);
}

/// A hint under an empty state's action: a sentence when it only explains the action, and a
/// control of its own where it carries a route, both on the window beside the title.
#[test]
fn an_empty_states_hint_is_read_beside_its_title_and_pressed_where_it_acts() {
    let said = crate::widget::EmptyState::new("No notes yet")
        .with_message("Write the first one from the box above.")
        .with_action("New note")
        .with_hint("Or import a note from a file");
    let mut app = app_with_root(crate::State::new(), Box::new(said));
    layout(&mut app);
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    let shown: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();
    // A hint that only explains the action is read with the message it follows, as words.
    let hint = targets
        .iter()
        .find(|target| {
            target
                .name
                .contains("Write the first one from the box above.")
                && target.name.contains("Or import a note from a file")
        })
        .unwrap_or_else(|| panic!("the hint is read beside the title: {shown:?}"));
    assert!(
        hint.actions.is_empty(),
        "a hint that only explains the action answers no press: {:?}",
        hint.actions
    );

    let routed = crate::widget::EmptyState::new("No conversations yet")
        .with_action("Open Contacts")
        .with_hint("Add the people you message in Contacts")
        .on_hint_open(|| {});
    let mut app = app_with_root(crate::State::new(), Box::new(routed));
    layout(&mut app);
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    let shown: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();
    let hint = targets
        .iter()
        .find(|target| target.name == "Add the people you message in Contacts")
        .unwrap_or_else(|| panic!("the hint is a control where it acts: {shown:?}"));
    assert_eq!(hint.actions, vec![TargetAction::Activate]);
    assert!(
        hint.rect[2] > hint.rect[0] && hint.rect[3] > hint.rect[1],
        "the hint is described where it is drawn: {:?}",
        hint.rect
    );
}

/// What the shell presses on the window: the control `name` of `role`, as an
/// assistive technology acts on it.
fn press(shell: &mut UnixStream, name: &str, role: &str, action: TargetAction) {
    let mut frame = serde_json::to_vec(&FloatingSurfaceHostMessage::PressTarget {
        name: name.to_owned(),
        role: role.to_owned(),
        identity: None,
        action,
        after_input: None,
        press: None,
    })
    .expect("a shell-ui frame");
    frame.push(b'\n');
    shell.write_all(&frame).unwrap();
}

/// The window sends the session its accessibility tree when it changes, and an
/// action a client of the session's export takes on one of its nodes reaches
/// the window as its own assistive client's action does.
#[test]
fn a_window_sends_its_tree_and_acts_on_what_a_client_of_the_export_asks() {
    use tilo_ui_base::accesskit::{Action, ActionRequest, NodeId, Role, TreeId};

    let (mut app, mut shell, pressed) = window();
    app.window.shown_title = Some("Tasks".to_owned());

    app.pump_floating_surface_service();
    // Each tree tells what changed since the one before: the window's tree is all of them, each
    // node as it was told last.
    let told: Vec<_> = sent(&mut shell)
        .into_iter()
        .filter_map(|message| match message {
            FloatingSurfaceClientMessage::AccessibilityTree { tree, name, .. } => {
                Some((name, tree))
            }
            _ => None,
        })
        .collect();
    let name = told.last().expect("the window sends its tree").0.clone();
    let mut tree = told.last().expect("the window sends its tree").1.clone();
    tree.nodes = told
        .iter()
        .flat_map(|(_, tree)| tree.nodes.iter().cloned())
        .collect::<std::collections::HashMap<_, _>>()
        .into_iter()
        .collect();
    assert_eq!(name, "Tasks", "the tree is named as the window is");
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Go") && node.role() == Role::Button),
        "the button is in the window's tree"
    );
    let root = tree.tree.as_ref().expect("a window names its root").root;
    assert_eq!(
        tree.nodes
            .iter()
            .find(|(id, _)| *id == root)
            .map(|(_, node)| node.role()),
        Some(Role::Window),
        "the tree is the window's"
    );

    // Nothing changed since: the window has nothing more to say.
    app.pump_floating_surface_service();
    assert!(
        !sent(&mut shell).iter().any(|message| matches!(
            message,
            FloatingSurfaceClientMessage::AccessibilityTree { .. }
        )),
        "a pass that changed nothing sends no tree"
    );

    // The frame that lays out the window, as the runner draws one before a person can act in it,
    // and the node the laid-out tree names the button by.
    layout(&mut app);
    let go = app
        .build_a11y_tree_update(1.0)
        .nodes
        .into_iter()
        .find(|(_, node)| node.label() == Some("Go") && node.role() == Role::Button)
        .map(|(id, _)| id)
        .expect("the button is in the window's tree");

    // A client of the session's export activates the button: the window acts.
    let mut frame = serde_json::to_vec(&FloatingSurfaceHostMessage::AccessibilityAction {
        request: ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: go,
            data: None,
        },
        after_input: None,
    })
    .expect("a shell-ui frame");
    frame.push(b'\n');
    shell.write_all(&frame).unwrap();
    app.pump_floating_surface_service();
    assert_eq!(
        pressed.get(),
        1,
        "the action reached the window over its shell-ui connection and acted in it"
    );
    assert_ne!(go, NodeId(0), "the action names the button's node");
}

#[test]
fn a_window_describes_its_controls_when_they_change_and_acts_on_what_is_pressed() {
    let (mut app, mut shell, pressed) = window();

    let targets = described(&mut app, &mut shell).expect("the window describes its controls");
    let go = targets
        .iter()
        .find(|target| target.name == "Go")
        .expect("the button is one of the window's controls");
    assert_eq!(go.role, "Button");
    assert!(go.actions.contains(&TargetAction::Activate));
    assert!(
        go.rect[2] > go.rect[0] && go.rect[3] > go.rect[1],
        "a control is described where it is drawn: {:?}",
        go.rect
    );

    // Nothing changed since: the window has nothing more to say.
    app.pump_floating_surface_service();
    assert!(
        !sent(&mut shell)
            .iter()
            .any(|message| matches!(message, FloatingSurfaceClientMessage::WindowTargets { .. })),
        "a pass that changed nothing sends no controls"
    );

    // The frame that lays out what the window described, as the runner draws
    // one before a person can press anything in it.
    layout(&mut app);

    press(&mut shell, "Go", "Button", TargetAction::Activate);
    app.pump_floating_surface_service();
    assert_eq!(pressed.get(), 1, "the pressed control acted");
}

#[test]
fn a_control_the_window_no_longer_shows_presses_nothing() {
    let (mut app, mut shell, pressed) = window();
    let _targets = described(&mut app, &mut shell).expect("the window describes its controls");
    layout(&mut app);

    press(&mut shell, "Gone", "Button", TargetAction::Activate);
    app.pump_floating_surface_service();
    assert_eq!(
        pressed.get(),
        0,
        "a control the window does not show acts nothing"
    );

    // The name alone is not the control: a role the window does not show it
    // as finds nothing either.
    press(&mut shell, "Go", "ListItem", TargetAction::Activate);
    app.pump_floating_surface_service();
    assert_eq!(pressed.get(), 0, "the role says which control is meant");
}

/// A window whose one control does `tube.video`'s `play`, as a hosted window wraps the control
/// its app published an action for.
fn doing_window() -> (App, Rc<Cell<u32>>) {
    let pressed = Rc::new(Cell::new(0));
    let count = Rc::clone(&pressed);
    let button =
        crate::widget::Button::new("go", "Play").on_click(move || count.set(count.get() + 1));
    let identified = tilo_ui_base::widget::Identified::new(Box::new(button), doing());
    let column = crate::widget::Column::new().push(Box::new(identified));
    let mut app = app_with_root(crate::State::new(), Box::new(column));
    layout(&mut app);
    (app, pressed)
}

/// What the window's control does: the record kind, and the operation on it.
const DOING: (&str, &str) = ("tube.video", "play");

/// [`DOING`] as a control publishes it.
fn doing() -> String {
    format!("{}{}{}", DOING.0, '\u{1f}', DOING.1)
}

#[test]
fn a_control_that_runs_an_app_action_is_listed_and_pressed_by_what_it_does() {
    let identity = doing();
    let (mut app, pressed) = doing_window();
    let controls = app.window_controls();
    let control = controls
        .iter()
        .find(|control| control.identity.as_deref() == Some(identity.as_str()))
        .unwrap_or_else(|| {
            panic!(
                "the window lists the control by what it does: {:?}",
                controls
                    .iter()
                    .map(|control| &control.name)
                    .collect::<Vec<_>>()
            )
        });
    assert_eq!(
        control.name, "Play",
        "and names it in the person's language"
    );
    assert!(
        control.rect.2 > 0.0 && control.rect.3 > 0.0,
        "where a person reaches it: {:?}",
        control.rect
    );
    assert!(
        app.press_window_control(&identity, TargetAction::Activate),
        "the window acts on the control the identity names"
    );
    assert_eq!(pressed.get(), 1, "and the press reached it");
}

/// A table's open seats, each with a Sit here button that runs the one `sit` action for its own
/// seat: what each does names its seat between the table and the action, as a window publishes
/// a call given arguments of its own.
fn seats_window(seats: usize) -> App {
    let mut row = crate::widget::Row::new();
    for seat in 0..seats {
        let sit = format!("poker.Table{sep}{seat}{sep}sit", sep = '\u{1f}');
        let button = crate::widget::Button::new(&format!("sit-{seat}"), "Sit here");
        row = row.push(Box::new(tilo_ui_base::widget::Identified::new(
            Box::new(button),
            sit,
        )));
    }
    let mut app = app_with_root(crate::State::new(), Box::new(row));
    layout(&mut app);
    app
}

/// Buttons that run one action, each for its own seat, are as many controls as the person sees:
/// an agent or a screen reader that reads the window reaches every seat, not the first alone.
#[test]
fn every_button_running_one_action_is_listed_where_it_stands() {
    let mut app = seats_window(3);
    let seats: Vec<_> = app
        .window_controls()
        .into_iter()
        .filter(|control| control.name == "Sit here")
        .collect();
    assert_eq!(seats.len(), 3, "each seat's button is listed: {seats:?}");
    let mut places: Vec<f64> = seats.iter().map(|seat| seat.rect.0).collect();
    places.dedup();
    assert_eq!(places.len(), 3, "each where it is drawn: {seats:?}");
}

/// A composer row: a field that sends what it holds on Enter and an icon-only Send button beside
/// it, both running the one send action the app published.
fn composer_window() -> App {
    let send = format!("chat.Channel{}send", '\u{1f}');
    let field = crate::testing::OwnedText::new(
        "draft",
        crate::widget::TextInput::new(vec![tilo_ui_base::presence::PathSegment::Field(
            "draft".into(),
        )])
        .with_id("draft")
        .with_accessible_name("Message #general"),
    );
    let button = crate::widget::Button::icon_only("send", tilo_ui_base::icons::Icon::Send, "Send");
    let row = crate::widget::Row::new()
        .push(Box::new(tilo_ui_base::widget::Identified::new(
            Box::new(field),
            send.clone(),
        )))
        .push(Box::new(tilo_ui_base::widget::Identified::new(
            Box::new(button),
            send,
        )));
    let mut app = app_with_root(crate::State::new(), Box::new(row));
    layout(&mut app);
    app
}

/// A field and the button that sends what it holds share the identity of the action they serve:
/// pressing what that identity does presses the button, where the field would only take the
/// keyboard for the same action.
#[test]
fn pressing_a_composer_rows_send_identity_runs_the_button_not_the_field() {
    let pressed = Rc::new(Cell::new(0));
    let count = Rc::clone(&pressed);
    let send = format!("chat.Channel{}send", '\u{1f}');
    let field = crate::testing::OwnedText::new(
        "draft",
        crate::widget::TextInput::new(vec![tilo_ui_base::presence::PathSegment::Field(
            "draft".into(),
        )])
        .with_id("draft")
        .with_accessible_name("Message #general"),
    );
    let button =
        crate::widget::Button::new("send", "Send").on_click(move || count.set(count.get() + 1));
    let row = crate::widget::Row::new()
        .push(Box::new(tilo_ui_base::widget::Identified::new(
            Box::new(field),
            send.clone(),
        )))
        .push(Box::new(tilo_ui_base::widget::Identified::new(
            Box::new(button),
            send.clone(),
        )));
    let mut app = app_with_root(crate::State::new(), Box::new(row));
    layout(&mut app);
    assert!(
        app.press_window_control(&send, TargetAction::Activate),
        "the window acts on what does the action"
    );
    assert_eq!(
        pressed.get(),
        1,
        "the button that runs the action is pressed, not the field that only takes the keyboard"
    );
}

/// The field and the Send button beside it run the same action and are still two controls: the
/// icon-only button is listed by its label, where a person reaches it, beside the field.
#[test]
fn an_icon_only_button_in_a_composer_row_is_listed_by_its_label() {
    let mut app = composer_window();
    let controls = app.window_controls();
    let names: Vec<&str> = controls
        .iter()
        .map(|control| control.name.as_str())
        .collect();
    let send = controls
        .iter()
        .find(|control| control.name == "Send")
        .unwrap_or_else(|| panic!("the Send button is one of the window's controls: {names:?}"));
    assert!(
        send.rect.2 > 0.0 && send.rect.3 > 0.0,
        "drawn where a person reaches it: {:?}",
        send.rect
    );
    assert!(
        names.contains(&"Message #general"),
        "and so is the field that sends on Enter: {names:?}"
    );
}

/// The frame that drew the window tells the shell its controls as it completes: a window that
/// only told a pass between frames was a page behind what it presented, because that pass runs
/// before the next paint.
#[test]
fn a_drawn_frame_tells_the_shell_the_controls_it_drew() {
    let (_app, mut shell, _) = window();
    let told = sent(&mut shell)
        .into_iter()
        .filter_map(|message| match message {
            FloatingSurfaceClientMessage::WindowTargets { targets, .. } => Some(targets),
            _ => None,
        })
        .next_back()
        .expect("a drawn frame tells the shell the controls it drew");
    assert!(
        told.iter().any(|target| target.name == "Go"),
        "the button the frame drew is one of the controls told: {told:?}"
    );
}

/// A tree a pass has changed and no frame has drawn is told with the controls it shows: the
/// sheet's Close is found by name from the pass that said the sheet was open, never a frame
/// later, where the person's second press may already have reached the chrome behind it.
#[test]
fn a_tree_no_frame_drew_is_told_with_the_controls_it_shows() {
    let dialog =
        crate::widget::ModalDialog::new("Keyboard shortcuts", crate::widget::Text::new("The keys"))
            .open(true)
            .secondary_action("Close", || {});
    let mut app = app_with_root(crate::State::new(), Box::new(dialog));
    layout(&mut app);
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());

    // A pass has changed what the window shows, and the frame that draws it has not come.
    app.layout.request_rebuild();
    app.pump_floating_surface_service();

    let frames = sent(&mut shell);
    let open_dialog = frames.iter().any(|message| {
        matches!(
            message,
            FloatingSurfaceClientMessage::AccessibilityTree { tree, .. }
                if tree.nodes.iter().any(|(_, node)| {
                    node.role() == crate::accesskit::Role::Dialog && node.is_modal()
                })
        )
    });
    assert!(
        open_dialog,
        "the sheet's open dialog is told the shell, though no frame drew it"
    );
    let closes = frames.iter().find_map(|message| match message {
        FloatingSurfaceClientMessage::WindowPressNames { targets, .. } => Some(
            targets
                .iter()
                .filter(|target| target.name == "Close")
                .count(),
        ),
        _ => None,
    });
    assert_eq!(
        closes,
        Some(1),
        "the controls that tree shows go with it: the sheet's Close is found by name"
    );
}

/// A surface app's window is pressed where its controls stand, so it keeps the controls of the
/// frame the person sees: a rebuild a pass has asked for has built nothing yet, and an unsynced
/// change has drawn nothing.
#[test]
fn a_surface_window_keeps_the_controls_its_frame_drew() {
    let (mut app, mut shell, _) = window();
    let told: Vec<_> = sent(&mut shell)
        .into_iter()
        .filter(|message| matches!(message, FloatingSurfaceClientMessage::WindowTargets { .. }))
        .collect();
    assert_eq!(told.len(), 1, "the drawn frame told its controls once");
    app.layout.request_rebuild();
    let kept = app.window_controls();
    assert!(
        kept.iter().any(|control| control.name == "Go"),
        "a rebuild asked for changes no pixel: the drawn frame's controls stand: {kept:?}"
    );
    app.needs_sync = true;
    let kept = app.window_controls();
    assert!(
        kept.iter().any(|control| control.name == "Go"),
        "an unsynced change is not what the window shows: {kept:?}"
    );
    app.needs_sync = false;
    assert!(
        app.window_press_names_to_tell().is_some(),
        "the pass tells the names the drawn frame did not"
    );
    assert!(
        app.window_press_names_to_tell().is_none(),
        "and tells them once: a pass over the same tree tells nothing again"
    );
}

/// What a window shows that has no menu of its own, counting the keys that reach it.
struct Keys(Rc<Cell<u32>>);

impl tilo_ui_base::widget::Widget for Keys {
    crate::testing::inert_widget_methods!(leaf_layout);
    fn name(&self) -> &'static str {
        "keys"
    }
    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        _ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        if matches!(event, winit::event::WindowEvent::KeyboardInput { .. }) {
            self.0.set(self.0.get() + 1);
        }
    }
}

/// A window with no menu of its own, on a shell-ui connection whose shell end the test holds, and
/// the keys its content heard.
fn box_window() -> (App, UnixStream, Rc<Cell<u32>>) {
    let keys = Rc::new(Cell::new(0));
    let column = crate::widget::Column::new()
        .push(Box::new(crate::widget::Button::new("go", "Go")))
        .push(Box::new(Keys(keys.clone())));
    let mut app = App::new_with_controlled_inputs(crate::State::new(), Box::new(column));
    let (app_side, shell_side) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    (app, shell_side, keys)
}

struct Window;
impl AppSurface for Window {
    fn scale_factor(&self) -> f64 {
        1.0
    }
    fn inner_size(&self) -> winit::dpi::PhysicalSize<u32> {
        winit::dpi::PhysicalSize::new(400, 400)
    }
    fn request_redraw(&self) {}
    fn set_cursor(&self, _cursor: winit::window::CursorIcon) {}
}

/// The frames that draw what the window holds: the box a pass was asked for opens on the first.
fn drawn(app: &mut App) {
    for _ in 0..4 {
        let mut scene = tilo_ui_base::vello::Scene::new();
        if !app.surface_frame(&Window, &mut scene) || !app.unsettled() {
            break;
        }
    }
}

/// The names the window told the shell of, this pass.
fn told(app: &mut App, shell: &mut UnixStream) -> Vec<WindowTarget> {
    described(app, shell).expect("the window describes its controls")
}

/// The send key opens the window's box, and the box's own controls reach the shell as the
/// window's: the field that names whom it goes to, the field that writes the message, what it is
/// about, and Send — the same list, whether a menu opened the box or the key did.
#[test]
fn the_box_a_send_key_opens_tells_the_shell_its_controls() {
    let (mut app, mut shell, _keys) = shells_box();
    let targets = told(&mut app, &mut shell);
    let names: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();
    for wanted in [
        tilo_ui_base::i18n::I18nManager::lookup_plain("send-to-recipients-name"),
        tilo_ui_base::i18n::I18nManager::lookup_plain("send-to-message-name"),
        tilo_ui_base::i18n::I18nManager::lookup_plain("send-to-send"),
    ] {
        assert!(
            names.contains(&wanted.as_str()),
            "the box's {wanted:?} is one of its controls: {names:?}"
        );
    }
    let send = targets
        .iter()
        .find(|target| target.name == tilo_ui_base::i18n::I18nManager::lookup_plain("send-to-send"))
        .expect("Send");
    assert_eq!(send.role, "Button");
    assert!(
        send.rect[2] > send.rect[0] && send.rect[3] > send.rect[1],
        "where the person reaches it: {:?}",
        send.rect
    );
    let field = targets
        .iter()
        .find(|target| {
            target.name == tilo_ui_base::i18n::I18nManager::lookup_plain("send-to-recipients-name")
        })
        .expect("the field that names whom it goes to");
    assert_eq!(field.role, "TextInput");
    assert!(
        field.rect[2] > field.rect[0],
        "a field is a control where it is drawn: {:?}",
        field.rect
    );
    assert_eq!(
        field.actions,
        vec![TargetAction::Activate],
        "and a press on it puts the keyboard in it"
    );
}

/// Send is pressed through the target the shell was told of, and the window sends what the box
/// holds: the path an assistive technology's activation takes, not a point aimed at.
#[test]
fn the_sends_send_is_pressed_through_the_target_and_sends_what_the_box_holds() {
    let (mut app, mut shell, _keys) = box_window();
    drawn(&mut app);
    let _window = told(&mut app, &mut shell);
    let adalovelace = Recipient::found(RecipientKind::Person, "ada", "Ada");
    app.open_send_box(
        None,
        None,
        Some("Ship the launch notes"),
        std::slice::from_ref(&adalovelace),
        &[],
    );
    drawn(&mut app);
    let targets = told(&mut app, &mut shell);
    let names: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();
    assert!(
        names.contains(&adalovelace.name.as_str()),
        "the chip that takes a recipient off is a control of the box: {names:?}"
    );
    let send = targets
        .iter()
        .find(|target| target.name == tilo_ui_base::i18n::I18nManager::lookup_plain("send-to-send"))
        .expect("Send");
    assert!(
        send.actions.contains(&TargetAction::Activate),
        "with something to send, Send answers the press: {send:?}"
    );

    press(
        &mut shell,
        tilo_ui_base::i18n::I18nManager::lookup_plain("send-to-send").as_str(),
        "Button",
        TargetAction::Activate,
    );
    app.pump_floating_surface_service();
    let mut delivered = None;
    for _ in 0..4 {
        drawn(&mut app);
        app.pump_floating_surface_service();
        delivered = crate::shared_selection::take_delivered().into_iter().next();
        if delivered.is_some() {
            break;
        }
    }
    let arguments = delivered.expect("the window sent what the box held");
    assert_eq!(arguments["text"], "Ship the launch notes");
    assert_eq!(
        arguments["to"][0]["name"], "Ada",
        "to whom the box was addressed"
    );
}

/// [`box_window`] with the box the shell asks for, drawn and described once.
fn shells_box() -> (App, UnixStream, Rc<Cell<u32>>) {
    let (mut app, mut shell, keys) = box_window();
    drawn(&mut app);
    let _window = told(&mut app, &mut shell);
    assert!(
        app.apply_floating_host_messages(vec![FloatingSurfaceHostMessage::ShareSelection {
            to: Vec::new(),
            pointing: false,
            carried: Vec::new(),
        }]),
        "the shell asked the window for its box"
    );
    drawn(&mut app);
    let _ = crate::shared_selection::take_send_to();
    (app, shell, keys)
}

/// The box the shell asks a window for stands though nothing the app shows has a menu: the
/// window's own carries it and gives it the pointer and the keys: a key typed next is the box's,
/// not the content's.
#[test]
fn a_window_with_no_menu_of_its_own_stands_the_box_and_it_takes_the_keys() {
    let (mut app, _shell, keys) = shells_box();
    assert!(
        app.window_box.is_open(),
        "the box hears the pointer while it stands"
    );
    app.surface_input(&Window, tilo_ui_base::synthetic_input::char_key("w"), false);
    assert_eq!(keys.get(), 0, "the key typed next went to the box");
    // The key went to the message, so Enter sends it to the new agent the box opened with.
    app.surface_input(
        &Window,
        tilo_ui_base::synthetic_input::named_key(winit::keyboard::NamedKey::Enter),
        false,
    );
    let sent = crate::shared_selection::take_send_to();
    assert_eq!(sent.len(), 1, "Enter in the message sends: {sent:?}");
    assert_eq!(sent[0].text, "w");
    assert_eq!(
        sent[0].to.iter().map(|to| to.kind).collect::<Vec<_>>(),
        [RecipientKind::NewAgent],
        "to a new agent, as nobody else was named"
    );
    assert!(!app.window_box.is_open(), "the box went");
    assert_eq!(keys.get(), 0);
}

/// Escape puts away the box the shell asked for, and the next key is the content's again.
#[test]
fn escape_puts_the_shells_box_away() {
    let (mut app, _shell, keys) = shells_box();
    assert!(app.window_box.is_open(), "the box stands");
    app.surface_input(
        &Window,
        tilo_ui_base::synthetic_input::named_key(winit::keyboard::NamedKey::Escape),
        false,
    );
    assert!(!app.window_box.is_open(), "Escape put it away");
    app.surface_input(&Window, tilo_ui_base::synthetic_input::char_key("w"), false);
    assert_eq!(keys.get(), 1, "the content hears the keys again");
}

/// An agent reaches the box the shell asked for through the window's described controls, as a
/// person's keys do: it writes the message and presses Send, and the window sends what it wrote.
#[test]
fn an_agent_writes_in_the_shells_box_and_sends_it() {
    let (mut app, _shell, keys) = shells_box();
    let control = |app: &mut App, name: &str| {
        app.refresh_semantic_tree();
        let wanted = tilo_ui_base::i18n::I18nManager::lookup_plain(name);
        app.semantic_tree()
            .iter()
            .find(|node| node.name.as_deref() == Some(wanted.as_str()))
            .map(|node| node.id.clone())
            .unwrap_or_else(|| panic!("the box describes {wanted:?}"))
    };
    let message = control(&mut app, "send-to-message-name");
    assert!(
        app.invoke_semantic_action(&message, "set-value", Some("Ship the launch notes"))
            .expect("the message takes a value"),
        "the agent wrote the message"
    );
    let send = control(&mut app, "send-to-send");
    assert!(
        app.invoke_semantic_action(&send, "activate", None)
            .expect("Send takes a press"),
        "the agent pressed Send"
    );
    let sent = crate::shared_selection::take_send_to();
    assert_eq!(sent.len(), 1, "Send sent the box: {sent:?}");
    assert_eq!(sent[0].text, "Ship the launch notes");
    assert_eq!(
        sent[0].to.iter().map(|to| to.kind).collect::<Vec<_>>(),
        [RecipientKind::NewAgent],
    );
    assert!(!app.window_box.is_open(), "the box went");
    assert_eq!(keys.get(), 0, "nothing reached the content");
}

/// What a window says beside its controls is described too, after them and answering no press:
/// a status line a person reads there is one an agent or a test asking what the window shows
/// reads. A button's own words are the button, never a line of their own.
#[test]
fn a_window_describes_the_words_it_says_after_its_controls() {
    let button = crate::widget::Button::new("go", "Go").on_click(|| {});
    let column = crate::widget::Column::new()
        .push(Box::new(crate::widget::Text::new(
            "Waiting for a second player to sit down",
        )))
        .push(Box::new(button));
    let mut app = app_with_root(crate::State::new(), Box::new(column));
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    layout(&mut app);

    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    let names: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();
    assert_eq!(
        names,
        ["Go", "Waiting for a second player to sit down"],
        "the control first, then the words, each once: {targets:?}"
    );
    let said = &targets[1];
    assert!(
        said.actions.is_empty(),
        "words the window says answer no press: {said:?}"
    );
    assert!(
        said.rect[2] > said.rect[0] && said.rect[3] > said.rect[1],
        "and are described where they are drawn: {:?}",
        said.rect
    );
}

/// The widget whose test id is `id`, where it stands.
fn rect_of(app: &App, id: &str) -> vello::kurbo::Rect {
    let mut pending: Vec<&dyn tilo_ui_base::widget::Widget> = vec![app.root_widget.as_ref()];
    while let Some(widget) = pending.pop() {
        if widget.test_id() == Some(id) {
            return widget.get_rect();
        }
        pending.extend(widget.children());
    }
    panic!("{id} is in the tree");
}

/// A window whose header row draws its action: the control is offered where the row draws it, so
/// a person's press, aimed at the place the window says the control stands, reaches it.
#[test]
fn a_header_actions_place_is_where_the_row_draws_it() {
    let button = crate::widget::Button::new("new-shortcut", "New shortcut");
    let identified = tilo_ui_base::widget::Identified::new(Box::new(button), doing());
    let shell = tilo_ui_nav::NavShell::new()
        .sidebar(crate::testing::TestLeaf::fill("sidebar").boxed().0)
        .content(crate::testing::TestLeaf::fill("content").boxed().0)
        .content_header(
            "Overview",
            vec![Box::new(identified) as tilo_ui_base::widget::Element],
        );
    let mut app = app_with_root(crate::State::new(), Box::new(shell));
    layout(&mut app);

    let controls = app.window_controls();
    let control = controls
        .iter()
        .find(|control| control.identity.as_deref() == Some(doing().as_str()))
        .unwrap_or_else(|| panic!("the window offers its header action: {controls:?}"));
    let drawn = rect_of(&app, "new-shortcut");
    let (x, y, width, height) = control.rect;
    assert!(
        (x - drawn.x0).abs() < 1.0
            && (y - drawn.y0).abs() < 1.0
            && (width - drawn.width()).abs() < 1.0
            && (height - drawn.height()).abs() < 1.0,
        "the action is offered where the row draws it: offered {:?}, drawn {drawn:?}",
        control.rect
    );
}

/// A Rust app's control that runs no app action is known by the key its widget keeps (`go`): it
/// is listed by that key, and a press by it reaches the control, whatever its words say.
#[test]
fn a_rust_apps_control_is_listed_and_pressed_by_its_widgets_key() {
    let (mut app, _shell, pressed) = window();
    let key = tilo_ui_base::a11y::part_identity(tilo_ui_base::a11y::VIEW_CONTROL, "go");
    let listed: Vec<Option<String>> = app
        .window_controls()
        .into_iter()
        .filter(|control| control.name == "Go")
        .map(|control| control.identity)
        .collect();
    assert_eq!(listed, [Some(key.clone())], "the button says its key");
    assert!(
        app.press_window_control(&key, TargetAction::Activate),
        "the window finds the control by its key"
    );
    assert_eq!(pressed.get(), 1, "and the press reached it");
}

/// The one control a window offers twice — its bar's New note and the empty state presenting it,
/// the same call under the same name — is listed once, and a press by what it does reaches it.
#[test]
fn the_same_control_offered_twice_is_listed_once() {
    let new_note = format!("notes.Notebook{}new_note", '\u{1f}');
    let pressed = Rc::new(Cell::new(0));
    let mut column = crate::widget::Column::new();
    for place in ["bar", "state"] {
        let count = Rc::clone(&pressed);
        let button = crate::widget::Button::new(&format!("new-note-{place}"), "New note")
            .on_click(move || count.set(count.get() + 1));
        column = column.push(Box::new(tilo_ui_base::widget::Identified::new(
            Box::new(button),
            new_note.clone(),
        )));
    }
    let mut app = app_with_root(crate::State::new(), Box::new(column));
    layout(&mut app);
    let listed: Vec<_> = app
        .window_controls()
        .into_iter()
        .filter(|control| control.identity.as_deref() == Some(new_note.as_str()))
        .collect();
    assert_eq!(listed.len(), 1, "one control, listed once: {listed:?}");
    assert!(app.press_window_control(&new_note, TargetAction::Activate));
    assert_eq!(pressed.get(), 1, "the press reached it");
}

/// A menu longer than the room the window has still lists every row it holds: a person, a
/// screen reader and a walk find a command that waits below the panel's edge.
#[test]
fn a_long_menu_lists_every_row_it_holds() {
    let mut menu = crate::widget::ContextMenu::new();
    menu.set_items(
        (0..30)
            .map(|at| crate::widget::MenuItem::action(format!("Command {at}"), || {}))
            .collect(),
    );
    menu.open_at([20.0, 20.0]);
    let mut app = app_with_root(crate::State::new(), Box::new(menu));
    layout(&mut app);
    let listed: Vec<String> = app
        .window_controls()
        .into_iter()
        .map(|control| control.name)
        .collect();
    for at in 0..30 {
        let name = format!("Command {at}");
        assert!(
            listed.contains(&name),
            "the menu lists {name}, which it draws: {listed:?}"
        );
    }
}

/// A key typed after the shell presses a control waits for the frame that draws what the press
/// changed: a press that opens a box hands the keys after it to the box, never to the tree it
/// left.
#[test]
fn a_key_after_a_pressed_control_waits_for_the_frame_the_press_changed() {
    use tilo_ui_base::synthetic_input;

    let (mut app, _shell, keys) = box_window();
    drawn(&mut app);
    // The shell presses a control whose change the window owes a frame for — a box the press
    // made, which the tree has not been rebuilt for yet — and the person types at once.
    app.apply_floating_host_messages(vec![FloatingSurfaceHostMessage::PressTarget {
        name: "Go".to_owned(),
        role: "Button".to_owned(),
        identity: None,
        action: TargetAction::Activate,
        after_input: None,
        press: None,
    }]);
    app.layout.structure_dirty = true;
    app.surface_input(&Window, synthetic_input::char_key("A"), false);
    assert_eq!(
        keys.get(),
        0,
        "the key waits for the frame the press's change is drawn on"
    );
    drawn(&mut app);
    assert_eq!(
        keys.get(),
        1,
        "the frame that drew it hands the key to the window"
    );
}

#[test]
fn a_dialog_answer_is_readable_while_disabled_and_pressable_after_validation() {
    let saves = Rc::new(Cell::new(0));
    let sheet = |enabled| {
        let saved = Rc::clone(&saves);
        Box::new(
            crate::widget::ModalDialog::new("Collections", crate::widget::Text::new("Name"))
                .open(true)
                .with_test_id("collections")
                .primary_action("Save", move || saved.set(saved.get() + 1))
                .with_primary_enabled(enabled),
        )
    };
    let mut driver = shown(sheet(false));
    let save = |app: &mut App| {
        app.window_controls()
            .into_iter()
            .find(|control| control.name == "Save")
            .expect("Save remains visible")
    };
    let disabled = save(driver.app_mut());
    assert!(!disabled.pressable);
    let id = disabled.identity.expect("the answer has a stable key");
    assert!(
        !driver
            .app_mut()
            .press_window_control(&id, TargetAction::Activate)
    );
    assert_eq!(saves.get(), 0);
    goes_on_showing(&mut driver, sheet(true));
    assert!(save(driver.app_mut()).pressable);
    assert!(
        driver
            .app_mut()
            .press_window_control(&id, TargetAction::Activate)
    );
    driver.poll_frame().unwrap();
    assert_eq!(saves.get(), 1);
}

/// A window's own Close and an open dialog's answer go by the same words: the dialog is the
/// window the person works in, so a press by name reaches its Close, never the chrome behind it.
#[test]
fn a_press_by_name_reaches_the_open_dialogs_close_before_the_windows_own() {
    let chrome = Rc::new(Cell::new(0));
    let answer = Rc::new(Cell::new(0));
    let closed_window = Rc::clone(&chrome);
    let closed_dialog = Rc::clone(&answer);
    let dialog =
        crate::widget::ModalDialog::new("Keyboard shortcuts", crate::widget::Text::new("The keys"))
            .open(true)
            .secondary_action("Close", move || {
                closed_dialog.set(closed_dialog.get() + 1);
            });
    let column = crate::widget::Column::new()
        .push(Box::new(
            crate::widget::Button::new("window-close", "Close").on_click(move || {
                closed_window.set(closed_window.get() + 1);
            }),
        ))
        .push(Box::new(dialog));
    let mut app = app_with_root(crate::State::new(), Box::new(column));
    layout(&mut app);
    drawn(&mut app);
    app.test_deliver_host_message(FloatingSurfaceHostMessage::PressTarget {
        name: "Close".to_owned(),
        role: "Button".to_owned(),
        identity: None,
        action: TargetAction::Activate,
        after_input: None,
        press: None,
    });
    drawn(&mut app);
    assert_eq!(
        answer.get(),
        1,
        "the open dialog's Close is the one pressed"
    );
    assert_eq!(chrome.get(), 0, "the window's own Close behind it is not");
}

/// A widget showing one child, replaced for `after` once `swap` is set, as a view switching what
/// it shows does: the composition says its structure changed, and the layout is a frame behind
/// the tree until that frame builds it.
struct Switcher {
    child: Box<dyn tilo_ui_base::widget::Widget>,
    /// What the next pass shows in place of `child`.
    after: Box<dyn tilo_ui_base::widget::Widget>,
    swap: Rc<Cell<bool>>,
    changed: bool,
    rect: vello::kurbo::Rect,
}

impl tilo_ui_base::widget::Widget for Switcher {
    fn sync(
        &mut self,
        _state: &tilo_ui_base::widget::AppModel,
        _path: &tilo_ui_base::widget::ModelPath,
    ) {
        if self.swap.replace(false) {
            self.child =
                std::mem::replace(&mut self.after, Box::new(crate::widget::Text::new("after")));
            self.changed = true;
        }
    }
    fn take_structure_dirty(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<
            taffy::NodeId,
            *mut dyn tilo_ui_base::widget::Widget,
        >,
    ) -> taffy::NodeId {
        use tilo_ui_base::widget::TaffyTreeExt as _;
        let child = self.child.build_layout(taffy, theme, node_map);
        taffy.widget_node(taffy::Style::default(), &[child], node_map, self)
    }
    fn apply_layout(
        &mut self,
        taffy: &taffy::TaffyTree<()>,
        node: taffy::NodeId,
        origin: vello::kurbo::Point,
    ) {
        self.rect = vello::kurbo::Rect::from_origin_size(origin, (100.0, 40.0));
        if let Ok(children) = taffy.children(node)
            && let Some(child) = children.first()
        {
            self.child.apply_layout(taffy, *child, origin);
        }
    }
    fn children(&self) -> Vec<&dyn tilo_ui_base::widget::Widget> {
        vec![self.child.as_ref()]
    }
    fn children_mut(&mut self) -> Vec<&mut (dyn tilo_ui_base::widget::Widget + '_)> {
        vec![self.child.as_mut()]
    }
    fn name(&self) -> &'static str {
        "Switcher"
    }
    fn get_rect(&self) -> vello::kurbo::Rect {
        self.rect
    }
}

/// A press that arrives after the composition replaced what the window shows, before the frame
/// that builds the tree it left: the control the press names is found in the tree the window
/// shows, not in the layout it left behind.
#[test]
fn a_press_finds_the_control_the_window_shows_after_its_composition_changed() {
    let swap = Rc::new(Cell::new(false));
    let pressed = Rc::new(Cell::new(0));
    let count = Rc::clone(&pressed);
    let switcher = Switcher {
        child: Box::new(crate::widget::Text::new("before")),
        after: Box::new(crate::widget::Text::new("after")),
        swap: Rc::clone(&swap),
        changed: false,
        rect: vello::kurbo::Rect::ZERO,
    };
    let go = crate::widget::Button::new("go", "Go").on_click(move || count.set(count.get() + 1));
    let column = crate::widget::Column::new()
        .push(Box::new(switcher))
        .push(Box::new(go));
    let mut app = app_with_root(crate::State::new(), Box::new(column));
    layout(&mut app);
    swap.set(true);
    press_from_the_shell(&mut app, "Go", "Button");
    assert_eq!(
        pressed.get(),
        1,
        "the press reaches the control the window shows"
    );
}

/// A menu opened from a control at the window's foot, where it flips above what opened it: the
/// shell presses its row by the name it listed, and the row runs — the point the press falls back
/// to is the row the person sees, not one the window never drew.
#[test]
fn a_press_on_an_open_menus_row_near_the_windows_foot_runs_it() {
    let pressed = Rc::new(Cell::new(0));
    let count = Rc::clone(&pressed);
    let panel = crate::widget::Button::new("panel", "Panel").with_menu(vec![
        crate::widget::MenuItem::action("Terminal", move || count.set(count.get() + 1)),
    ]);
    let column = crate::widget::Column::new()
        .push(Box::new(crate::widget::Spacer::fixed(600.0)))
        .push(Box::new(panel));
    let mut app = app_with_root(crate::State::new(), Box::new(column));
    layout(&mut app);
    press_from_the_shell(&mut app, "Panel", "Button");
    layout(&mut app);
    let rows: Vec<(String, [f64; 4])> = app
        .window_controls()
        .into_iter()
        .filter(|control| control.name == "Terminal")
        .map(|control| {
            let (x, y, w, h) = control.rect;
            (control.name, [x, y, w, h])
        })
        .collect();
    assert!(!rows.is_empty(), "the open menu lists its row");
    press_from_the_shell(&mut app, "Terminal", "MenuItem");
    assert_eq!(pressed.get(), 1, "the row ran: {rows:?}");
}

/// A window whose scroll, 200 pixels tall, holds `Seen` at its top and `Below` and `Deep` past
/// its edge — a plain control and a list's row, which the tree cuts wholly away — counting the
/// presses on `Below`.
fn scrolled_window() -> (App, UnixStream, Rc<Cell<u32>>) {
    let pressed = Rc::new(Cell::new(0));
    let count = Rc::clone(&pressed);
    let below =
        crate::widget::Button::new("below", "Below").on_click(move || count.set(count.get() + 1));
    let content = crate::widget::Column::new()
        .push(Box::new(crate::widget::Button::new("seen", "Seen")))
        .push(Box::new(
            crate::widget::Container::new()
                .with_no_padding()
                .with_size(320.0, 900.0),
        ))
        .push(Box::new(below))
        .push(Box::new(crate::widget::ListRow::new("deep", "Deep")));
    let scroll = crate::widget::Scrollable::new_vertical()
        .fill_parent_height()
        .with_child(Box::new(content));
    let place = crate::widget::Container::new()
        .with_no_padding()
        .with_height(200.0)
        .with_child(Box::new(scroll));
    let root = crate::widget::Column::new()
        .with_no_padding()
        .push(Box::new(place));
    let mut app = app_with_root(crate::State::new(), Box::new(root));
    let (app_side, shell_side) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    layout(&mut app);
    (app, shell_side, pressed)
}

/// A control a scroll holds past its edge stays listed, so a person finds it by its words, but
/// with no place on the screen: a press at where it was laid out would land on the window's bar.
/// Its press goes through what it does instead, and the wheel brings it into view for a person's
/// own point.
#[test]
fn a_control_scrolled_out_of_view_is_listed_out_of_view_and_takes_a_press_by_name() {
    let (mut app, mut shell, pressed) = scrolled_window();
    let targets = described(&mut app, &mut shell).expect("the window describes its controls");
    let names: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();
    assert!(
        names.contains(&"Seen"),
        "the control in view is listed: {names:?}"
    );
    for out in ["Below", "Deep"] {
        let listed = targets
            .iter()
            .find(|target| target.name == out)
            .unwrap_or_else(|| panic!("the control past the scroll's edge is listed: {names:?}"));
        assert!(listed.shown.is_none(), "no part of it shows: {listed:?}");
        assert!(
            listed.rect[1] >= 200.0,
            "it is listed where its widget laid it out: {:?}",
            listed.rect
        );
        let control = app
            .window_controls()
            .into_iter()
            .find(|control| control.name == out)
            .unwrap_or_else(|| panic!("{out} is listed for a caller"));
        assert!(control.shown.is_none(), "{out} shows nothing of itself");
        assert!(
            control.rect.2 > 0.0 && control.rect.3 > 0.0,
            "{out} keeps where it was laid out: {:?}",
            control.rect
        );
    }

    press(&mut shell, "Below", "Button", TargetAction::Activate);
    app.pump_floating_surface_service();
    assert_eq!(
        pressed.get(),
        1,
        "a control scrolled out of view is pressed by what it does"
    );
}

/// The shell is told the frame on the screen, and a press at the point that listing names runs
/// the control there: the listing, the shell and the press agree on one frame.
#[test]
fn the_shell_lists_the_frame_on_the_screen_and_a_press_at_its_point_reaches_it() {
    let (mut app, mut shell, pressed) = window();
    let listed = drawn_frame(&mut app, &mut shell).expect("the shell is told the drawn frame");
    let go = listed
        .iter()
        .find(|target| target.name == "Go")
        .unwrap_or_else(|| panic!("the frame names Go: {listed:?}"));
    let centre = (
        (go.rect[0] + go.rect[2]) / 2.0,
        (go.rect[1] + go.rect[3]) / 2.0,
    );
    let controls = app.window_controls();
    let to_press = controls
        .iter()
        .find(|control| control.name == "Go")
        .expect("the listing names Go");
    assert_eq!(
        to_press.rect,
        (
            go.rect[0],
            go.rect[1],
            go.rect[2] - go.rect[0],
            go.rect[3] - go.rect[1]
        ),
        "the listing names the same place the shell was told"
    );
    assert!(
        app.dispatch_semantic_click(centre.0, centre.1),
        "the press lands on the control the listing named"
    );
    assert_eq!(pressed.get(), 1, "and it ran");
}

/// A change a frame has not drawn is not listed and not told, and is still reachable by name:
/// a menu a press opened adds its row to the pass's names at once, never to the listing until a
/// frame draws it.
#[test]
fn a_change_no_frame_has_drawn_is_not_listed_nor_told() {
    let pressed = Rc::new(Cell::new(0));
    let panel = crate::widget::Button::new("panel", "Panel").with_menu(vec![
        crate::widget::MenuItem::action("Terminal", {
            let pressed = Rc::clone(&pressed);
            move || pressed.set(pressed.get() + 1)
        }),
    ]);
    let column = crate::widget::Column::new().push(Box::new(panel));
    let mut app = app_with_root(crate::State::new(), Box::new(column));
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    layout(&mut app);
    let _first = drawn_frame(&mut app, &mut shell).expect("the first frame is told");
    // A press on the shell opens the menu; no frame has drawn it yet.
    press_from_the_shell(&mut app, "Panel", "Button");
    let while_undrawn = app.window_controls();
    assert!(
        !while_undrawn
            .iter()
            .any(|control| control.name == "Terminal"),
        "a row no frame drew is not listed: {:?}",
        while_undrawn
            .iter()
            .map(|control| &control.name)
            .collect::<Vec<_>>()
    );
    app.pump_floating_surface_service();
    let messages = sent(&mut shell);
    let told: Vec<_> = messages
        .iter()
        .filter(|message| matches!(message, FloatingSurfaceClientMessage::WindowTargets { .. }))
        .collect();
    assert!(
        told.is_empty(),
        "nothing new was drawn, so no drawn frame was told: {told:?}"
    );
    let names: Vec<_> = messages
        .iter()
        .filter_map(|message| match message {
            FloatingSurfaceClientMessage::WindowPressNames { targets, .. } => Some(targets),
            _ => None,
        })
        .collect();
    assert!(
        names
            .last()
            .is_some_and(|names| names.iter().any(|target| target.name == "Terminal")),
        "the pass's names carry the row the frame has not drawn: {names:?}"
    );
    // The frame draws the menu, and the listing follows it.
    layout(&mut app);
    let after = app.window_controls();
    assert!(
        after.iter().any(|control| control.name == "Terminal"),
        "the drawn frame lists the row: {:?}",
        after
            .iter()
            .map(|control| &control.name)
            .collect::<Vec<_>>()
    );
    app.pump_floating_surface_service();
    let told: Vec<_> = sent(&mut shell)
        .into_iter()
        .filter(|message| matches!(message, FloatingSurfaceClientMessage::WindowTargets { .. }))
        .collect();
    assert_eq!(told.len(), 1, "the drawn frame was told: {told:?}");
}

/// A window surface for input that a test delivers without a display.
struct TestWindow;

impl AppSurface for TestWindow {
    fn scale_factor(&self) -> f64 {
        1.0
    }
    fn inner_size(&self) -> winit::dpi::PhysicalSize<u32> {
        winit::dpi::PhysicalSize::new(900, 650)
    }
    fn request_redraw(&self) {}
    fn set_cursor(&self, _: winit::window::CursorIcon) {}
}

/// Lay out and paint one frame at `width` × `height`, as a window's runner does.
fn layout_at(app: &mut App, width: u32, height: u32) {
    app.init_layout();
    let root = app.layout.root_node.expect("the window laid itself out");
    assert!(
        super::run_layout_pass(app, root, width, height, 1.0, true, None).is_some(),
        "the frame lays out"
    );
    let mut scene = vello::Scene::new();
    super::draw_frame_content(app, &mut scene, width, height, 1.0, None);
    super::complete_native_frame_content(app, |_| {});
}

/// Each frame a window presents is the one a listing names: a window that keeps drawing, its
/// frame after frame, is listed at the place each frame put its control, never at the first.
#[test]
fn a_listing_follows_every_frame_a_window_keeps_drawing() {
    let row = crate::widget::Row::new()
        .push(Box::new(crate::widget::Spacer::new()))
        .push(Box::new(crate::widget::Button::new("go", "Go")));
    let mut app = app_with_root(crate::State::new(), Box::new(row));
    let mut placed = Vec::new();
    for width in [400, 700, 1000] {
        layout_at(&mut app, width, 400);
        let controls = app.window_controls();
        let go = controls
            .iter()
            .find(|control| control.name == "Go")
            .unwrap_or_else(|| panic!("each frame lists Go: {controls:?}"));
        placed.push(go.rect.0);
    }
    assert!(
        placed[0] < placed[1] && placed[1] < placed[2],
        "each frame's place is the one listed: {placed:?}"
    );
    // The frame drawn again at a width already drawn lists that frame's place again.
    layout_at(&mut app, 700, 400);
    let again = app
        .window_controls()
        .into_iter()
        .find(|control| control.name == "Go")
        .expect("the frame lists Go");
    assert_eq!(again.rect.0, placed[1], "the frame's place is listed again");
}

/// A wheel moves the frame's content; the listing follows it, and a press at the listed point of
/// a control the previous frame held past the edge runs it once the wheel has brought it in.
#[test]
fn a_scrolls_frame_moves_the_listed_rect_and_a_press_follows_it() {
    let (mut app, _shell, pressed) = scrolled_window();
    let before = app.window_controls();
    assert!(
        before.iter().any(|control| control.name == "Seen"),
        "the frame lists the control at its top"
    );
    // A control a scroll holds past its edge shows nothing, so a press aimed at where it was
    // laid out lands on nothing until the wheel brings it into the window.
    let below_before = before
        .iter()
        .find(|control| control.name == "Below")
        .unwrap_or_else(|| panic!("the control past the scroll's edge is listed: {before:?}"));
    assert!(
        below_before.shown.is_none(),
        "no part of it shows: {:?}",
        below_before.shown
    );
    assert!(
        !app.dispatch_semantic_click(160.0, 216.0),
        "a press where the control is not drawn reaches nothing"
    );
    // The pointer rests over the scroller: a wheel turns what is under it.
    app.surface_input(
        &TestWindow,
        winit::event::WindowEvent::CursorMoved {
            device_id: winit::event::DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(100.0, 100.0),
        },
        false,
    );
    app.surface_input(
        &TestWindow,
        winit::event::WindowEvent::MouseWheel {
            device_id: winit::event::DeviceId::dummy(),
            delta: winit::event::MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(
                0.0, -800.0,
            )),
            phase: winit::event::TouchPhase::Moved,
        },
        false,
    );
    layout(&mut app);
    let after = app.window_controls();
    let below = after
        .iter()
        .find(|control| control.name == "Below")
        .unwrap_or_else(|| panic!("the scrolled frame lists Below: {after:?}"));
    let (x, y, w, h) = below.shown.expect("the wheel brought it into view");
    let centre = (x + w / 2.0, y + h / 2.0);
    assert!(
        app.dispatch_semantic_click(centre.0, centre.1),
        "the listed point reaches the control the frame drew"
    );
    assert_eq!(pressed.get(), 1, "and it ran");
}

/// Once a pointer's press waits for a frame, its release and a wheel after it wait too: the click
/// keeps the order the person gave it, so it lands on what the frame drew.
#[test]
fn a_pointer_press_that_waits_keeps_its_release_after_it() {
    use tilo_ui_base::synthetic_input::{mouse_press, mouse_release};
    use winit::event::{DeviceId, MouseScrollDelta, TouchPhase, WindowEvent};
    let mut app =
        super::testing::app_with_root(crate::State::new(), Box::new(crate::widget::Column::new()));
    // A change no frame has drawn: the press waits for the frame that draws it.
    app.layout.structure_dirty = true;
    assert!(
        app.hold_input(mouse_press(), 1.0, false).is_none(),
        "the press waits"
    );
    app.layout.structure_dirty = false;
    assert!(
        app.hold_input(mouse_release(), 1.0, false).is_none(),
        "its release waits behind it"
    );
    let wheel = WindowEvent::MouseWheel {
        device_id: DeviceId::dummy(),
        delta: MouseScrollDelta::LineDelta(0.0, 1.0),
        phase: TouchPhase::Moved,
    };
    assert!(
        app.hold_input(wheel, 1.0, false).is_none(),
        "and a wheel it would turn after it"
    );
}

/// Where the window draws the control `test_id`, as the widget itself knows it.
fn drawn_rect(
    root: &dyn tilo_ui_base::widget::Widget,
    test_id: &str,
) -> Option<vello::kurbo::Rect> {
    if root.test_id() == Some(test_id) {
        return Some(root.get_rect());
    }
    root.children()
        .into_iter()
        .find_map(|child| drawn_rect(child, test_id))
}

/// A click given while a press waits for its frame runs once, through the frames that draw it:
/// the Driver delivers the pointer the way a window does, and the hold keeps the press, its
/// release and the moves between them in order.
#[test]
fn a_click_behind_a_waiting_press_runs_once_on_the_frames_that_draw_it() {
    use crate::headless::Driver;
    let pressed = Rc::new(Cell::new(0));
    let count = Rc::clone(&pressed);
    let button =
        crate::widget::Button::new("go", "Go").on_click(move || count.set(count.get() + 1));
    let column = crate::widget::Column::new().push(Box::new(button));
    let mut driver = Driver::new(crate::State::new(), Box::new(column), (900, 650));
    let _ = driver.render_rgba();
    let at = drawn_rect(driver.app().root_widget.as_ref(), "go")
        .expect("the window draws Go")
        .center();
    // A change no frame has drawn: the click waits for the frame that draws it.
    driver.app_mut().layout.structure_dirty = true;
    driver.click_at(at.x, at.y);
    assert_eq!(
        pressed.get(),
        1,
        "the click ran once, behind the waiting press"
    );
    let _ = driver.render_rgba();
    assert_eq!(
        pressed.get(),
        1,
        "and it is not left pressed for a later frame"
    );
}

/// The controls pressed, in order, by the name each was made with.
type Pressed = Rc<std::cell::RefCell<Vec<&'static str>>>;

/// A column of buttons, each `(id, words)`, each telling `pressed` when it is pressed.
fn buttons(
    pressed: &Pressed,
    controls: &[(&'static str, &'static str)],
) -> Box<dyn tilo_ui_base::widget::Widget> {
    let mut column = crate::widget::Column::new();
    for &(id, words) in controls {
        let heard = Rc::clone(pressed);
        column = column.push(Box::new(
            crate::widget::Button::new(id, words).on_click(move || heard.borrow_mut().push(id)),
        ));
    }
    Box::new(column)
}

/// A window showing `root`, drawn, whose input waits for the frames it asks for.
fn shown(root: Box<dyn tilo_ui_base::widget::Widget>) -> crate::headless::Driver {
    let mut driver = crate::headless::Driver::new(crate::State::new(), root, (900, 650));
    driver.set_coalesce_input_frames(true);
    let _ = driver.render_rgba();
    driver
}

/// The middle of the control `id` where the window draws it.
fn middle(driver: &crate::headless::Driver, id: &str) -> vello::kurbo::Point {
    drawn_rect(driver.app().root_widget.as_ref(), id)
        .unwrap_or_else(|| panic!("the window draws {id}"))
        .center()
}

/// The pointer moves to `at` and the window takes widgets no frame has laid out: what is done
/// from now waits for that frame.
fn point_while_waiting(driver: &mut crate::headless::Driver, at: vello::kurbo::Point) {
    driver.send(&tilo_ui_base::synthetic_input::cursor_moved(at.x, at.y));
    driver.app_mut().layout.structure_dirty = true;
}

/// A click at `at` while the window waits for a frame.
fn click_while_waiting(driver: &mut crate::headless::Driver, at: vello::kurbo::Point) {
    point_while_waiting(driver, at);
    driver.send(&tilo_ui_base::synthetic_input::mouse_press());
    assert!(
        driver.app().held_input_deadline().is_some(),
        "the press is queued at {at:?}"
    );
    driver.send(&tilo_ui_base::synthetic_input::mouse_release());
    assert!(
        driver.app().layout.structure_dirty,
        "the new frame is still owed"
    );
}

/// A second click while the first is still animating would correctly
/// present a due frame before the press. Let the display run at 60 Hz
/// until it is quiet, then make the next change between frames.
fn finish_click(driver: &mut crate::headless::Driver, clock: &mut MonotonicHold) {
    for _ in 0..60 {
        clock.advance(Duration::from_secs_f64(1.0 / 60.0));
        if !driver.poll_frame().expect("display frame") {
            break;
        }
    }
    assert!(!driver.frame_schedule().needs_animation_frame);
    assert!(driver.app().held_input_deadline().is_none());
}

/// A click at `at` made after the window took `root`, a tree no frame has laid out yet: as
/// production meets it, the tree has already changed when the click comes, and the person
/// clicked what the frame on the screen shows.
fn click_before_the_frame_that_shows(
    driver: &mut crate::headless::Driver,
    at: vello::kurbo::Point,
    root: Box<dyn tilo_ui_base::widget::Widget>,
) {
    driver.send(&tilo_ui_base::synthetic_input::cursor_moved(at.x, at.y));
    driver.app_mut().root_widget = root;
    driver.app_mut().layout.structure_dirty = true;
    driver.send(&tilo_ui_base::synthetic_input::mouse_press());
    driver.send(&tilo_ui_base::synthetic_input::mouse_release());
    driver.poll_frame().expect("the frame lays out");
}

/// The frame that goes on shows `root`.
fn goes_on_showing(
    driver: &mut crate::headless::Driver,
    root: Box<dyn tilo_ui_base::widget::Widget>,
) {
    driver.app_mut().root_widget = root;
    driver.app_mut().layout.structure_dirty = true;
    driver.poll_frame().expect("the frame lays out");
}

/// A click given while the window waits for a frame is the person's press of the control they
/// saw under the pointer: it lands on that control wherever the frame that goes on draws it, never
/// on what that frame put where it stood, and on nothing once the window shows it no more.
#[test]
fn a_click_that_waits_lands_on_the_control_it_was_aimed_at() {
    let mut clock = MonotonicHold::hold(now());
    let pressed = Pressed::default();
    let mut driver = shown(buttons(&pressed, &[("go", "Go")]));
    let at = middle(&driver, "go");
    click_while_waiting(&mut driver, at);
    assert!(pressed.borrow().is_empty(), "the click waits for the frame");
    // The frame that goes on puts another control where Go stood, and Go below it.
    goes_on_showing(
        &mut driver,
        buttons(&pressed, &[("ahead", "Ahead"), ("go", "Go")]),
    );
    assert!(
        drawn_rect(driver.app().root_widget.as_ref(), "ahead")
            .expect("the window draws Ahead")
            .contains(at),
        "Ahead stands where Go was clicked"
    );
    finish_click(&mut driver, &mut clock);
    assert_eq!(*pressed.borrow(), ["go"], "the click pressed Go, not Ahead");

    pressed.borrow_mut().clear();
    let moved = middle(&driver, "go");
    click_while_waiting(&mut driver, moved);
    assert!(pressed.borrow().is_empty(), "the second click also waits");
    // The frame that goes on shows Go no more: what stands where it was is not what was aimed at.
    goes_on_showing(
        &mut driver,
        buttons(&pressed, &[("ahead", "Ahead"), ("other", "Other")]),
    );
    assert!(
        drawn_rect(driver.app().root_widget.as_ref(), "other")
            .expect("the window draws Other")
            .contains(moved),
        "Other stands where Go was clicked"
    );
    assert!(
        pressed.borrow().is_empty(),
        "a click aimed at a control that is gone reaches nothing: {:?}",
        pressed.borrow()
    );

    // The tree changed before the click came: the click is still Go's, as the screen showed it.
    let mut driver = shown(buttons(&pressed, &[("go", "Go")]));
    let at = middle(&driver, "go");
    click_before_the_frame_that_shows(
        &mut driver,
        at,
        buttons(&pressed, &[("ahead", "Ahead"), ("go", "Go")]),
    );
    assert_eq!(
        *pressed.borrow(),
        ["go"],
        "a click made after the tree changed presses what the person saw"
    );
}

/// A click that reached no control (a gap beside the controls) goes on where it was made only
/// while no control stands there: a control the window put there since is not what the person
/// pressed, whatever the tree was when the click came.
#[test]
fn a_click_on_no_control_presses_none_put_there_since() {
    let pressed = Pressed::default();
    // Where the window draws Next once it shows three controls: below Go while it shows one.
    let gap = middle(
        &shown(buttons(
            &pressed,
            &[("ahead", "Ahead"), ("next", "Next"), ("go", "Go")],
        )),
        "next",
    );
    let mut driver = shown(buttons(&pressed, &[("go", "Go")]));
    assert!(
        !drawn_rect(driver.app().root_widget.as_ref(), "go")
            .expect("the window draws Go")
            .contains(gap),
        "the click is made where no control stands"
    );
    click_while_waiting(&mut driver, gap);
    goes_on_showing(
        &mut driver,
        buttons(
            &pressed,
            &[("ahead", "Ahead"), ("next", "Next"), ("go", "Go")],
        ),
    );
    let _ = driver.render_rgba();
    assert!(
        pressed.borrow().is_empty(),
        "a click on a gap presses nothing put there since: {:?}",
        pressed.borrow()
    );

    // The same, with the tree changed before the click came.
    let mut driver = shown(buttons(&pressed, &[("go", "Go")]));
    click_before_the_frame_that_shows(
        &mut driver,
        gap,
        buttons(
            &pressed,
            &[("ahead", "Ahead"), ("next", "Next"), ("go", "Go")],
        ),
    );
    let _ = driver.render_rgba();
    assert!(
        pressed.borrow().is_empty(),
        "nor when the tree changed before the click: {:?}",
        pressed.borrow()
    );
}

/// Of two controls that say the same, a click that waits presses the one it was aimed at while
/// they stand where they stood; once a third is put in above them, which one was meant can no
/// longer be told, and the click reaches none of them rather than the wrong one.
#[test]
fn a_click_that_waits_among_namesakes_presses_none_once_one_moved() {
    use super::driver_cards_tests::{resting_rect, with_card};
    let mut clock = MonotonicHold::hold(now());
    let pressed = Pressed::default();
    let card = Pressed::default();
    let delivered = Rc::new(Cell::new(None));
    // Rows whose Delete is the same control, each telling which row it stands in.
    let rows =
        |pressed: &Pressed, rows: &[&'static str]| -> Box<dyn tilo_ui_base::widget::Widget> {
            let mut column = crate::widget::Column::new();
            for &row in rows {
                let heard = Rc::clone(pressed);
                let serial = Rc::clone(&delivered);
                column = column.push(Box::new(
                    crate::widget::Button::new("delete", "Delete").on_click(move || {
                        serial.set(tilo_ui_base::press::current());
                        heard.borrow_mut().push(row);
                    }),
                ));
            }
            with_card(Box::new(column), &card)
        };
    // The middle of the second Delete where the window draws it.
    let second = |driver: &crate::headless::Driver| {
        let mut rects = Vec::new();
        every_rect(driver.app().root_widget.as_ref(), "delete", &mut rects);
        rects[1].center()
    };
    let mut driver = shown(rows(&pressed, &["first", "second"]));
    driver.present_in_window_bar();
    driver.host_window_controls();
    assert!(driver.presents_window_bar());
    assert!(driver.hosts_window_controls());
    driver.note_person_input(true);
    tilo_ui_base::press::forget();
    let at = second(&driver);
    assert!(at.y > crate::widget::tabs::TOOLBAR_ROW_HEIGHT);
    let overlay = resting_rect(&driver);
    assert!(!overlay.contains(at));
    click_while_waiting(&mut driver, at);
    let first = tilo_ui_base::press::current().expect("the driver numbered the press");
    // A real press on the floating card supersedes the current serial
    // while the window still owes the queued click its own serial.
    let on_card = overlay.center();
    driver.click_at(on_card.x, on_card.y);
    assert_eq!(*card.borrow(), ["card:press"]);
    assert_ne!(tilo_ui_base::press::current(), Some(first));
    assert!(driver.app().held_input_deadline().is_some());
    assert!(pressed.borrow().is_empty());
    goes_on_showing(&mut driver, rows(&pressed, &["first", "second"]));
    finish_click(&mut driver, &mut clock);
    assert_eq!(delivered.take(), Some(first), "the row received that press");
    assert_eq!(
        *pressed.borrow(),
        ["second"],
        "nothing moved: the one aimed at"
    );

    pressed.borrow_mut().clear();
    let at = second(&driver);
    click_while_waiting(&mut driver, at);
    let next = tilo_ui_base::press::current().expect("the second press has a serial");
    assert_ne!(first, next);
    assert!(
        pressed.borrow().is_empty(),
        "neither namesake ran before the frame"
    );
    goes_on_showing(&mut driver, rows(&pressed, &["new", "first", "second"]));
    finish_click(&mut driver, &mut clock);
    assert_eq!(second(&driver), at, "a different row now occupies the hit");
    assert_eq!(*card.borrow(), ["card:press"]);
    assert_eq!(delivered.get(), None);
    tilo_ui_base::press::forget();
    assert!(
        pressed.borrow().is_empty(),
        "a row put in above leaves which Delete was meant unknown: {:?}",
        pressed.borrow()
    );
}

/// Where the window draws every control `test_id`, in the order it holds them.
fn every_rect(
    root: &dyn tilo_ui_base::widget::Widget,
    test_id: &str,
    rects: &mut Vec<vello::kurbo::Rect>,
) {
    if root.test_id() == Some(test_id) {
        rects.push(root.get_rect());
    }
    for child in root.children() {
        every_rect(child, test_id, rects);
    }
}

/// Something drawn over the control a click that waits was aimed at (a sheet, a popover) takes
/// the click from it, and is not pressed either: the person pressed neither.
#[test]
fn a_click_that_waits_reaches_nothing_under_what_was_drawn_over_it() {
    let pressed = Pressed::default();
    let mut driver = shown(buttons(&pressed, &[("remove", "Remove")]));
    let at = middle(&driver, "remove");
    click_while_waiting(&mut driver, at);
    // Another control, drawn over Remove where it stands: what a click made where Remove was
    // would reach now.
    goes_on_showing(
        &mut driver,
        Box::new(
            crate::widget::Stack::new()
                .push(buttons(&pressed, &[("remove", "Remove")]))
                .push(buttons(&pressed, &[("over", "Remove")])),
        ),
    );
    let _ = driver.render_rgba();
    assert!(
        drawn_rect(driver.app().root_widget.as_ref(), "over")
            .expect("the window draws what covers Remove")
            .contains(at),
        "the cover stands where Remove was clicked"
    );
    assert!(
        pressed.borrow().is_empty(),
        "neither Remove nor what covers it is pressed: {:?}",
        pressed.borrow()
    );
}

/// A queued click survives reflow of its own dialog. A different dialog with
/// an identically labelled footer must never receive it.
#[test]
fn a_waiting_footer_click_follows_its_sheet_only() {
    use crate::widget::{DeclaredModal, ModalProps};
    use tilo_ui_base::component::{Event, Intent};

    let answers = tilo_ui_base::Intents::default();
    let sheet = |key: &str| -> Box<dyn tilo_ui_base::widget::Widget> {
        Box::new(DeclaredModal::from_props(
            key,
            ModalProps {
                open: true,
                title: "Settings".into(),
                secondary: Some("Done".into()),
                act_secondary: Event::View(Intent::new(&answers, key, "act_secondary")),
                ..ModalProps::default()
            },
        ))
    };
    for next in ["reading", "library"] {
        let mut driver = shown(sheet("reading"));
        let at = middle(&driver, "reading.secondary");
        let app = driver.app_mut();
        use tilo_ui_base::synthetic_input::{cursor_moved, mouse_press, mouse_release};
        app.surface_input(&TestWindow, cursor_moved(at.x, at.y), false);
        app.layout.structure_dirty = true;
        app.surface_input(&TestWindow, mouse_press(), false);
        app.surface_input(&TestWindow, mouse_release(), false);
        assert!(answers.take().is_empty(), "the click waits for layout");
        app.root_widget = sheet(next);
        app.layout.structure_dirty = false;
        app.layout.layout_dirty = true;
        assert!(
            !app.release_held_input(&TestWindow),
            "the footer needs bounds"
        );
        driver.poll_frame().expect("lay out the dialog");
        let taken = answers.take();
        if next == "reading" {
            assert_eq!(taken.len(), 1);
            assert_eq!(taken[0].key, "reading");
        } else {
            assert!(taken.is_empty(), "a different Done cannot take the click");
        }
    }
}

#[test]
fn a_click_that_waits_reaches_nothing_under_a_dialog_that_opened_over_it() {
    let pressed = Pressed::default();
    let mut driver = shown(buttons(&pressed, &[("remove", "Remove")]));
    let at = middle(&driver, "remove");
    click_while_waiting(&mut driver, at);
    let heard = Rc::clone(&pressed);
    let ask = crate::widget::ModalDialog::new(
        "Remove it?",
        crate::widget::Button::new("confirm", "Remove")
            .on_click(move || heard.borrow_mut().push("confirm")),
    )
    .open(true);
    goes_on_showing(
        &mut driver,
        Box::new(
            crate::widget::Stack::new()
                .push(buttons(&pressed, &[("remove", "Remove")]))
                .push(Box::new(ask)),
        ),
    );
    let _ = driver.render_rgba();
    assert!(
        pressed.borrow().is_empty(),
        "neither Remove is pressed: {:?}",
        pressed.borrow()
    );
}

/// A press that waits and the moves after it are one drag: dragged off its control and let go
/// there, it presses nothing, wherever the control went in the meantime.
#[test]
fn a_press_dragged_off_its_control_while_it_waits_presses_nothing() {
    let pressed = Pressed::default();
    let mut driver = shown(buttons(&pressed, &[("go", "Go")]));
    let at = middle(&driver, "go");
    point_while_waiting(&mut driver, at);
    driver.send(&tilo_ui_base::synthetic_input::mouse_press());
    driver.send(&tilo_ui_base::synthetic_input::cursor_moved(
        at.x,
        at.y + 300.0,
    ));
    driver.send(&tilo_ui_base::synthetic_input::mouse_release());
    goes_on_showing(
        &mut driver,
        buttons(&pressed, &[("ahead", "Ahead"), ("go", "Go")]),
    );
    assert!(
        pressed.borrow().is_empty(),
        "the drag left Go before it let go: {:?}",
        pressed.borrow()
    );
}

/// A tap that waits is a finger's press of what it touched, as a click is the pointer's.
#[test]
fn a_tap_that_waits_lands_on_the_control_it_was_aimed_at() {
    let pressed = Pressed::default();
    let mut driver = shown(buttons(&pressed, &[("go", "Go")]));
    let at = middle(&driver, "go");
    driver.app_mut().layout.structure_dirty = true;
    for phase in [
        winit::event::TouchPhase::Started,
        winit::event::TouchPhase::Ended,
    ] {
        driver.send_touch(0, phase, at.x, at.y);
    }
    assert!(pressed.borrow().is_empty(), "the tap waits for the frame");
    goes_on_showing(
        &mut driver,
        buttons(&pressed, &[("ahead", "Ahead"), ("go", "Go")]),
    );
    assert_eq!(*pressed.borrow(), ["go"], "the tap pressed Go, not Ahead");
}

/// An empty editor's hint is listed as the words a person reads where they type, and a press on
/// those words puts the keyboard in the editor itself, never at a click on its centre.
#[test]
fn an_empty_editors_hint_is_listed_and_pressed_into_focus() {
    let mut editor = tilo_rich_edit::BlockEditor::new();
    editor.set_empty_hint("Write something…");
    editor.set_blocks(vec![tilo_rich_edit::Block::paragraph("")]);
    let mut app = app_with_root(crate::State::new(), Box::new(editor));
    layout(&mut app);
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    let hint = targets
        .iter()
        .find(|target| target.name == "Write something…" && target.role == "Document")
        .unwrap_or_else(|| {
            panic!(
                "the editor's hint is listed: {:?}",
                targets
                    .iter()
                    .map(|target| (&target.name, &target.role))
                    .collect::<Vec<_>>()
            )
        });
    assert_eq!(hint.role, "Document");
    assert_eq!(
        hint.actions,
        [TargetAction::Activate],
        "a press on the hint takes the keyboard"
    );

    press_from_the_shell(&mut app, "Write something…", "Document");
    layout(&mut app);
    let node = app
        .focused_node
        .expect("the press put the keyboard in the editor");
    assert!(
        app.inspect_node(node, |widget| widget.is_focused())
            .unwrap_or(false),
        "the editor's widget was told it holds the keyboard"
    );
}

/// A read-only editor lists no hint and takes no press: there is nowhere to write.
#[test]
fn a_read_only_editors_hint_is_neither_listed_nor_pressed() {
    let mut editor = tilo_rich_edit::BlockEditor::new().with_read_only(true);
    editor.set_empty_hint("Write something…");
    editor.set_blocks(vec![tilo_rich_edit::Block::paragraph("")]);
    let mut app = app_with_root(crate::State::new(), Box::new(editor));
    layout(&mut app);
    let (app_side, mut shell) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    let targets = described(&mut app, &mut shell).expect("the window describes what it shows");
    assert!(
        !targets
            .iter()
            .any(|target| target.name == "Write something…"),
        "a read-only editor draws no hint"
    );
    let before = app.focused_node;
    press_from_the_shell(&mut app, "Write something…", "Document");
    assert_eq!(
        app.focused_node, before,
        "the press reached no editor to take the keyboard"
    );
}

/// An activation of an empty editor's hint — an agent's, an assistive technology's — takes the
/// keyboard in the editor itself, with no point to click: the hint is where it types.
#[test]
fn an_activation_of_the_editors_hint_takes_the_keyboard_without_a_click() {
    let mut editor = tilo_rich_edit::BlockEditor::new();
    editor.set_empty_hint("Write something…");
    editor.set_blocks(vec![tilo_rich_edit::Block::paragraph("")]);
    let mut app = app_with_root(crate::State::new(), Box::new(editor));
    layout(&mut app);
    let document = app
        .build_a11y_tree_update(1.0)
        .nodes
        .into_iter()
        .find(|(_, node)| {
            node.role() == tilo_ui_base::accesskit::Role::Document
                && node.placeholder() == Some("Write something…")
        })
        .map(|(id, _)| id)
        .expect("the editor's hint is described");
    assert_eq!(
        app.dispatch_a11y_action(document, &tilo_ui_base::a11y::Action::Activate),
        None,
        "an activation of the hint puts the keyboard in the editor, not a click at its centre"
    );
    layout(&mut app);
    let node = app
        .focused_node
        .expect("the activation put the keyboard in the editor");
    assert!(
        app.inspect_node(node, |widget| widget.is_focused())
            .unwrap_or(false),
        "the editor's widget holds the keyboard"
    );
}

/// A widget that says the window is moving while `moving` is set, as a scroll's glide and a
/// sheet sliding in do: a frame it draws is followed by another.
struct Glide(Rc<Cell<bool>>);

impl tilo_ui_base::widget::Widget for Glide {
    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        _theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<
            taffy::NodeId,
            *mut dyn tilo_ui_base::widget::Widget,
        >,
    ) -> taffy::NodeId {
        use tilo_ui_base::widget::TaffyTreeExt as _;
        taffy.widget_leaf(taffy::Style::default(), node_map, self)
    }
    fn needs_animation_frame(&self) -> bool {
        self.0.get()
    }
    fn name(&self) -> &'static str {
        "Glide"
    }
}

/// A window that is moving walks no semantic tree to keep its controls: each frame reads the
/// controls it draws, and nothing the window publishes beside them.
#[test]
fn a_moving_window_walks_no_tree_to_keep_its_controls() {
    let moving = Rc::new(Cell::new(true));
    let root = crate::widget::Column::new()
        .push(Box::new(crate::widget::Button::new("go", "Go")))
        .push(Box::new(Glide(Rc::clone(&moving))));
    let mut app = app_with_root(crate::State::new(), Box::new(root));
    layout_at(&mut app, 400, 300);
    let walked = app.semantic_tree_builds();
    for _ in 0..8 {
        layout_at(&mut app, 400, 300);
    }
    assert_eq!(
        app.semantic_tree_builds(),
        walked,
        "a moving window walks nothing to keep its controls, frame by frame"
    );
    // A listing read while the window moves names the frame on the screen.
    let controls = app.window_controls();
    assert!(
        controls.iter().any(|control| control.name == "Go"),
        "a listing during the motion names the frame's control: {controls:?}"
    );
    moving.set(false);
    layout_at(&mut app, 400, 300);
    let controls = app.window_controls();
    assert!(
        controls.iter().any(|control| control.name == "Go"),
        "the resting frame lists its control: {controls:?}"
    );
}

/// A column of buttons, each `(id, words)`, under a widget that keeps the window moving while
/// `moving` is set, as a scroll's glide does over a list.
fn gliding(
    pressed: &Pressed,
    moving: &Rc<Cell<bool>>,
    controls: &[(&'static str, &'static str)],
) -> Box<dyn tilo_ui_base::widget::Widget> {
    Box::new(
        crate::widget::Column::new()
            .with_no_padding()
            .push(Box::new(Glide(Rc::clone(moving))))
            .push(buttons(pressed, controls)),
    )
}

/// The window's runner hands it the person's input between frames, as it comes: no frame is
/// drawn before it, however much the window moves (the test Driver draws a due one first).
fn input_between_frames(
    driver: &mut crate::headless::Driver,
    events: &[winit::event::WindowEvent],
) {
    for event in events {
        driver
            .app_mut()
            .surface_input(&TestWindow, event.clone(), false);
    }
}

/// A click at `at`, as the runner hands it to the window between frames, made after `change`
/// came in on the pointer's way there.
fn click_between_frames(
    driver: &mut crate::headless::Driver,
    at: vello::kurbo::Point,
    change: impl FnOnce(&mut App),
) {
    use tilo_ui_base::synthetic_input::{cursor_moved, mouse_press, mouse_release};
    input_between_frames(driver, &[cursor_moved(at.x, at.y)]);
    change(driver.app_mut());
    input_between_frames(driver, &[mouse_press(), mouse_release()]);
}

/// A glide draws Ahead where Go stood and goes on gliding, and a sync then leaves a change no
/// frame has drawn: a click on Ahead, as the person sees it on the screen, waits for the frame
/// and presses Ahead — never Go, which stood there before the glide began, and never nothing.
#[test]
fn a_press_mid_glide_presses_the_control_the_frame_on_the_screen_shows() {
    let pressed = Pressed::default();
    let moving = Rc::new(Cell::new(false));
    let mut driver = shown(gliding(&pressed, &moving, &[("go", "Go")]));
    let at = middle(&driver, "go");
    moving.set(true);
    goes_on_showing(
        &mut driver,
        gliding(&pressed, &moving, &[("ahead", "Ahead"), ("go", "Go")]),
    );
    assert!(
        drawn_rect(driver.app().root_widget.as_ref(), "ahead")
            .expect("the window draws Ahead")
            .contains(at),
        "the glide's frame draws Ahead where Go stood"
    );
    // The glide goes on: a frame that only moves.
    assert!(
        driver.poll_frame().expect("the frame lays out"),
        "the glide draws on"
    );
    // A sync from another member rebuilds the tree, and no frame has laid it out yet.
    let synced = gliding(&pressed, &moving, &[("ahead", "Ahead"), ("go", "Go")]);
    click_between_frames(&mut driver, at, |app| {
        app.root_widget = synced;
        app.layout.structure_dirty = true;
    });
    assert!(pressed.borrow().is_empty(), "the click waits for the frame");
    for _ in 0..3 {
        driver.poll_frame().expect("the frame lays out");
    }
    assert_eq!(
        *pressed.borrow(),
        ["ahead"],
        "the click pressed what the screen showed under the pointer"
    );
}

/// A listing read mid-glide, while a change no frame has drawn waits, names the controls where
/// the frame on the screen draws them, not where they stood before the glide.
#[test]
fn a_listing_mid_glide_with_a_change_undrawn_names_the_frame_on_the_screen() {
    let pressed = Pressed::default();
    let moving = Rc::new(Cell::new(false));
    let mut driver = shown(gliding(&pressed, &moving, &[("a", "A"), ("b", "B")]));
    let before = drawn_rect(driver.app().root_widget.as_ref(), "b").expect("B is drawn");
    moving.set(true);
    goes_on_showing(&mut driver, gliding(&pressed, &moving, &[("b", "B")]));
    let drawn = drawn_rect(driver.app().root_widget.as_ref(), "b").expect("B is drawn");
    assert!(
        (drawn.y0 - before.y0).abs() > 1.0,
        "the glide's frame moved B"
    );
    driver.app_mut().root_widget = gliding(&pressed, &moving, &[("x", "X"), ("b", "B")]);
    driver.app_mut().layout.structure_dirty = true;
    let controls = driver.app_mut().window_controls();
    let b = controls
        .iter()
        .find(|control| control.name == "B")
        .unwrap_or_else(|| panic!("the listing names B: {controls:?}"));
    assert!(
        (b.rect.1 - drawn.y0).abs() < 1.0,
        "B is listed where the frame on the screen draws it, at {}, not at {}: {:?}",
        drawn.y0,
        before.y0,
        b.rect
    );
}

/// What the window told the shell the frame on the screen shows, the last time it told it.
fn last_told(shell: &mut UnixStream) -> Option<Vec<WindowTarget>> {
    sent(shell)
        .into_iter()
        .filter_map(|message| match message {
            FloatingSurfaceClientMessage::WindowTargets { targets, .. } => Some(targets),
            _ => None,
        })
        .next_back()
}

/// A window showing `root` on a shell-ui connection whose shell end the test holds.
fn connected(root: Box<dyn tilo_ui_base::widget::Widget>) -> (App, UnixStream) {
    let mut app = app_with_root(crate::State::new(), root);
    let (app_side, shell_side) = UnixStream::pair().unwrap();
    app.floating.client = Some(FloatingSurfaceServiceClient::from_stream(app_side).unwrap());
    (app, shell_side)
}

/// `frames` frames of the window, as its host draws them, with the pass between each that the
/// runner makes.
fn frames(app: &mut App, frames: usize) {
    for _ in 0..frames {
        let mut scene = vello::Scene::new();
        app.surface_frame(&TestWindow, &mut scene);
        app.pump_floating_surface_service();
    }
}

/// A window that shows a spinner from the start — loading, connecting — never rests while it
/// turns: its controls are told to the shell all the same.
#[test]
fn a_window_with_a_turning_spinner_tells_the_shell_its_controls() {
    let (mut app, mut shell) = connected(Box::new(
        crate::widget::Column::new()
            .push(Box::new(tilo_ui_controls::widget::Spinner::new()))
            .push(Box::new(crate::widget::Button::new("go", "Go"))),
    ));
    frames(&mut app, 3);
    assert!(
        app.surface_moving(tilo_process_services::time::now()),
        "the spinner keeps the window moving"
    );
    let told = last_told(&mut shell).expect("the shell is told the window's controls");
    assert!(
        told.iter().any(|target| target.name == "Go"),
        "the shell lists Go: {told:?}"
    );
}

/// A Cancel a window draws while its spinner turns is told to the shell while it is on the
/// screen, though the window never rests.
#[test]
fn a_control_drawn_while_a_spinner_turns_is_told_to_the_shell() {
    let spinning = |controls: Option<&'static str>| -> Box<dyn tilo_ui_base::widget::Widget> {
        let mut column =
            crate::widget::Column::new().push(Box::new(tilo_ui_controls::widget::Spinner::new()));
        if let Some(words) = controls {
            column = column.push(Box::new(crate::widget::Button::new("cancel", words)));
        }
        Box::new(column)
    };
    let (mut app, mut shell) = connected(spinning(None));
    frames(&mut app, 2);
    let _ = sent(&mut shell);
    app.root_widget = spinning(Some("Cancel"));
    app.layout.structure_dirty = true;
    frames(&mut app, 4);
    let told = last_told(&mut shell).expect("the frames that draw Cancel are told");
    assert!(
        told.iter().any(|target| target.name == "Cancel"),
        "the shell lists Cancel while it is drawn: {told:?}"
    );
}

/// A window that starts a spinner after it rested tells the shell what it shows from then on,
/// not what it listed before the spinner turned.
#[test]
fn a_window_that_starts_a_spinner_does_not_keep_its_old_listing() {
    let (mut app, mut shell) = connected(Box::new(
        crate::widget::Column::new().push(Box::new(crate::widget::Button::new("go", "Go"))),
    ));
    frames(&mut app, 2);
    let rested = last_told(&mut shell).expect("the resting window is told");
    assert!(rested.iter().any(|target| target.name == "Go"));
    app.root_widget = Box::new(
        crate::widget::Column::new()
            .push(Box::new(tilo_ui_controls::widget::Spinner::new()))
            .push(Box::new(crate::widget::Button::new("stop", "Stop"))),
    );
    app.layout.structure_dirty = true;
    frames(&mut app, 3);
    let told = last_told(&mut shell).expect("the spinner's frames are told");
    let names: Vec<&str> = told.iter().map(|target| target.name.as_str()).collect();
    assert!(
        names.contains(&"Stop") && !names.contains(&"Go"),
        "the shell lists what the window shows now: {names:?}"
    );
    let listed = app.window_controls();
    assert!(
        listed.iter().any(|control| control.name == "Stop"),
        "and so does a listing: {listed:?}"
    );
}

/// What the window told the shell assistive technology reads of it, tree by tree.
fn trees_told(
    messages: &[FloatingSurfaceClientMessage],
) -> Vec<&tilo_ui_base::accesskit::TreeUpdate> {
    messages
        .iter()
        .filter_map(|message| match message {
            FloatingSurfaceClientMessage::AccessibilityTree { tree, .. } => Some(tree),
            _ => None,
        })
        .collect()
}

/// A wheel turn of `dy` pixels on a touchpad, in the gesture's `phase`.
fn wheel(dy: f64, phase: winit::event::TouchPhase) -> winit::event::WindowEvent {
    winit::event::WindowEvent::MouseWheel {
        device_id: winit::event::DeviceId::dummy(),
        delta: winit::event::MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(
            0.0, dy,
        )),
        phase,
    }
}

/// A list gliding on after a flick of the touchpad, under twenty controls that stay where they
/// are, never rests until the glide ends: the shell is told each frame's rows where that frame
/// draws them, and only the nodes the frame moved, never the whole tree again, and telling it
/// walks no semantic tree.
#[test]
fn a_gliding_list_tells_its_shell_each_frame_and_only_what_moved() {
    use tilo_process_services::time::testing::with_monotonic_time;
    use winit::event::TouchPhase;
    let pressed = Pressed::default();
    let ids = |prefix: &str, count: usize| -> Vec<(&'static str, &'static str)> {
        (0..count)
            .map(|at| {
                let id: &'static str = Box::leak(format!("{prefix}{at}").into_boxed_str());
                (id, id)
            })
            .collect()
    };
    let scroll = crate::widget::Scrollable::new_vertical()
        .fill_parent_height()
        .with_child(buttons(&pressed, &ids("row", 60)));
    let (mut app, mut shell) = connected(Box::new(
        crate::widget::Column::new()
            .with_no_padding()
            .push(Box::new(
                crate::widget::Row::new().push(buttons(&pressed, &ids("still", 20))),
            ))
            .push(Box::new(
                crate::widget::Container::new()
                    .with_no_padding()
                    .with_height(240.0)
                    .with_child(Box::new(scroll)),
            )),
    ));
    let start = tilo_process_services::time::now();
    let at = |frame: u64| start + std::time::Duration::from_millis(frame * 8);
    let mut tick = 0;
    let frame = |app: &mut App, tick: &mut u64| {
        *tick += 1;
        with_monotonic_time(at(*tick), || frames(app, 1));
    };
    for _ in 0..3 {
        frame(&mut app, &mut tick);
    }
    let first = sent(&mut shell);
    let whole = trees_told(&first)
        .iter()
        .map(|tree| tree.nodes.len())
        .sum::<usize>();
    assert!(whole > 60, "the first tree holds every control: {whole}");
    let rows = drawn_rect(app.root_widget.as_ref(), "row0").expect("the list draws its rows");
    let over = rows.center();
    app.surface_input(
        &TestWindow,
        tilo_ui_base::synthetic_input::cursor_moved(over.x, over.y),
        false,
    );
    for _ in 0..4 {
        with_monotonic_time(at(tick), || {
            app.surface_input(&TestWindow, wheel(-30.0, TouchPhase::Moved), false);
        });
        frame(&mut app, &mut tick);
    }
    with_monotonic_time(at(tick), || {
        app.surface_input(&TestWindow, wheel(0.0, TouchPhase::Ended), false);
    });
    let _ = sent(&mut shell);
    let walked = app.semantic_tree_builds();
    let mut glided = 0;
    for _ in 0..12 {
        let before = drawn_rect(app.root_widget.as_ref(), "row10").expect("row10 is drawn");
        frame(&mut app, &mut tick);
        let drawn = drawn_rect(app.root_widget.as_ref(), "row10").expect("row10 is drawn");
        if (drawn.y0 - before.y0).abs() < 0.5 {
            continue;
        }
        glided += 1;
        let messages = sent(&mut shell);
        let told = messages
            .iter()
            .filter_map(|message| match message {
                FloatingSurfaceClientMessage::WindowTargets { targets, .. } => Some(targets),
                _ => None,
            })
            .next_back()
            .unwrap_or_else(|| panic!("glide frame {glided} is told to the shell"));
        let row = told
            .iter()
            .find(|target| target.name == "row10")
            .unwrap_or_else(|| panic!("the shell lists row10: {told:?}"));
        assert!(
            (row.rect[1] - drawn.y0).abs() < 1.0,
            "the shell lists row10 where glide frame {glided} draws it, at {}: {:?}",
            drawn.y0,
            row.rect
        );
        for tree in trees_told(&messages) {
            let still: Vec<_> = tree
                .nodes
                .iter()
                .filter_map(|(_, node)| node.label())
                .filter(|label| label.starts_with("still"))
                .collect();
            assert!(
                still.is_empty() && tree.nodes.len() < whole,
                "a glide frame tells the nodes it moved, not the whole tree: {} of {whole}, \
                 {still:?} among them",
                tree.nodes.len()
            );
        }
    }
    assert!(glided >= 3, "the list glided on for {glided} frames");
    assert_eq!(
        app.semantic_tree_builds(),
        walked,
        "keeping and telling the glide's frames walks no semantic tree"
    );
}

/// Words that slide down ten pixels with each frame drawn while `left` frames remain, as a
/// banner sliding in moves where it is drawn: no layout places it anew, and nothing marks it.
struct Slides {
    left: Rc<Cell<u32>>,
    rect: vello::kurbo::Rect,
}

impl tilo_ui_base::widget::Widget for Slides {
    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        _theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<
            taffy::NodeId,
            *mut dyn tilo_ui_base::widget::Widget,
        >,
    ) -> taffy::NodeId {
        use tilo_ui_base::widget::TaffyTreeExt as _;
        taffy.widget_leaf(taffy::Style::default(), node_map, self)
    }
    fn apply_layout(
        &mut self,
        _taffy: &taffy::TaffyTree<()>,
        _node: taffy::NodeId,
        _origin: vello::kurbo::Point,
    ) {
    }
    fn draw(&mut self, _ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        if self.left.get() > 0 {
            self.left.set(self.left.get() - 1);
            self.rect = self.rect + vello::kurbo::Vec2::new(0.0, 10.0);
        }
    }
    fn needs_animation_frame(&self) -> bool {
        self.left.get() > 0
    }
    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        Some(
            tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::Label)
                .with_name("Sliding"),
        )
    }
    fn get_rect(&self) -> vello::kurbo::Rect {
        self.rect
    }
    fn name(&self) -> &'static str {
        "Slides"
    }
}

/// A frame of a window of its own, as its runner draws one when nothing was rebuilt since the
/// last: the layout pass, which places what moved, the drawing and the frame's completion.
fn native_frame(app: &mut App) {
    let root = app.layout.root_node.expect("the window laid itself out");
    assert!(
        super::run_layout_pass(app, root, 900, 650, 1.0, false, None).is_some(),
        "the frame lays out"
    );
    let mut scene = vello::Scene::new();
    super::draw_frame_content(app, &mut scene, 900, 650, 1.0, None);
    super::complete_native_frame_content(app, |_| {});
}

/// A banner that slides in where each frame draws it, with no layout and nothing marking it, is
/// told to the shell and listed where each frame draws it — the frame its slide ends on too,
/// which the window draws no longer moving.
#[test]
fn what_slides_as_it_is_drawn_is_listed_where_each_frame_draws_it() {
    let left = Rc::new(Cell::new(0));
    let (mut app, mut shell) = connected(Box::new(Slides {
        left: Rc::clone(&left),
        rect: vello::kurbo::Rect::new(20.0, 20.0, 220.0, 60.0),
    }));
    frames(&mut app, 2);
    let _ = sent(&mut shell);
    left.set(4);
    for frame in 1..=4 {
        native_frame(&mut app);
        let drawn = 20.0 + 10.0 * f64::from(frame);
        let told = last_told(&mut shell)
            .unwrap_or_else(|| panic!("frame {frame} of the slide is told to the shell"));
        let sliding = told
            .iter()
            .find(|target| target.name == "Sliding")
            .unwrap_or_else(|| panic!("the shell lists the banner: {told:?}"));
        assert!(
            (sliding.rect[1] - drawn).abs() < 0.5,
            "the shell lists the banner where frame {frame} draws it, at {drawn}: {:?}",
            sliding.rect
        );
        let listed = app.window_controls();
        assert!(
            listed
                .iter()
                .any(|control| control.name == "Sliding" && (control.rect.1 - drawn).abs() < 0.5),
            "a listing names the banner where frame {frame} draws it: {listed:?}"
        );
    }
    assert!(
        !app.surface_moving(tilo_process_services::time::now()),
        "the slide ended on its last frame"
    );
}
