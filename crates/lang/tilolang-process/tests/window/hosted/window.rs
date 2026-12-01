//! A hosted window as a person reads and uses it: the notebook's tree and the note beside it, the
//! window's search over a list, a tree and an open note, the chat's channels, what an agent finds
//! and runs through the Action API, and a send that leaves the workspace only once a person
//! allows it.

use serde_json::{Map, Value as Json, json};
use tilo_app_window::reconcile::{UiEvent, display};
use tilo_app_window::{UiNode, Value};
use tilolang_tilo::runtime::store::VersionKind;
use tilolang_tilo::runtime::{ResourceRef, Value as RtValue};
use ui::component::RowSource as _;
use ui::component_lifecycle::WindowTitle as _;
use ui::tilo_actions::ActionInvoker;

use super::{
    CHAT, DISCUSSION, HANDMADE, NOTES, Session, TASKS, agent_session, find, note_row, place_at,
    press_new_note, root_id,
};
use crate::change_marks::action_id;

const HOST: &str = "tl:host";
const LETTERS: &str = "test.letters";

/// `app`'s window in the display-less driver with the scenario `scenario` staged, in Ada's
/// workspace with Mia, Leo and Ada in it: the people the staged apps' scenarios name (a notebook's
/// or a week's discussion, and the team Chat's channels stage, whose Ada is a person of the story
/// rather than the one at the window). A workspace's store takes no member a scenario makes up.
fn staged(app: &str, scenario: &str) -> Session {
    let bus = std::rc::Rc::new(tilolang_process::testing::Bus::default());
    for (person, name) in [
        ("ada", "Ada"),
        ("Mia", "Mia"),
        ("Leo", "Leo"),
        ("Ada", "Ada"),
    ] {
        bus.member(ui::tilo_actions::MemberId::person(person), name);
    }
    let route = super::RouteSpec::app(app, uuid::Uuid::new_v4());
    let mut session = Session::on_bus(&bus, &route, super::spec_of(&route, "ada"));
    session.stage(scenario);
    session.settle();
    session
}

/// The shell the window composed of what its app sent.
fn composed(session: &mut Session) -> UiNode {
    session
        .hosted()
        .view()
        .and_then(tilo_app_window::AppWindow::composed)
        .cloned()
        .expect("the window composed its shell")
}

/// What the person does at the control `key` (`press`, `choose`, `select`).
fn fire(session: &mut Session, key: &str, event: &str, value: Option<Value>) {
    session
        .hosted()
        .view()
        .expect("the window is connected")
        .act(UiEvent::Fire(key.to_owned(), event.to_owned(), value, None));
    session.settle();
}

/// The key of the first node of `kind` whose prop `prop` reads `value`.
fn key_of(tree: &UiNode, kind: &str, prop: &str, value: &str) -> String {
    find(tree, &|node| {
        node.kind == kind && node.props.get(prop).map(display).as_deref() == Some(value)
    })
    .unwrap_or_else(|| panic!("the window shows a {kind} whose {prop} is {value:?}"))
    .key
    .clone()
}

/// The nodes of the shell's part `name`.
fn part_of<'a>(shell: &'a UiNode, name: &str) -> Vec<&'a UiNode> {
    shell
        .children
        .iter()
        .filter(|child| {
            child.kind == tilo_app_window::adapter::PART
                && child.props.get("name") == Some(&Value::text(name))
        })
        .flat_map(|child| child.children.iter())
        .collect()
}

/// The labels of the buttons the shell's part `name` holds, however deep.
fn buttons_in(shell: &UiNode, name: &str) -> Vec<String> {
    let mut buttons = Vec::new();
    for node in part_of(shell, name) {
        buttons.extend(node.of_kind("ui.Button"));
    }
    buttons
        .into_iter()
        // A command the bar keeps behind its "…" is a row of that menu, not a button of the
        // bar: the system's Export… and Copy link stand there on every resource.
        .filter(|button| !button.props.contains_key("in_menu"))
        .filter_map(|button| button.props.get("label").map(display))
        .collect()
}

/// The labels of the menu's commands the shell's part `name` holds, however deep.
fn menu_items_in(shell: &UiNode, name: &str) -> Vec<String> {
    let mut items = Vec::new();
    for node in part_of(shell, name) {
        items.extend(node.of_kind("ui.MenuItem"));
    }
    items
        .into_iter()
        .filter_map(|item| item.props.get("label").map(display))
        .collect()
}

/// The text a prop of the shell reads.
fn prop(shell: &UiNode, name: &str) -> Option<String> {
    shell.props.get(name).map(display)
}

/// Every text the window shows: its views' and the rows of every list it holds, each row asked
/// for.
fn everything_shown(session: &mut Session) -> Vec<String> {
    let lists: Vec<_> = {
        let view = session.hosted().view().expect("the window is connected");
        view.lists()
            .into_iter()
            .filter_map(|list| view.rows_of(&list))
            .collect()
    };
    for rows in &lists {
        let len = rows.borrow().len();
        rows.borrow_mut().request_range(0..len, None);
    }
    session.settle();
    let mut shown = Vec::new();
    let view = session.hosted().view().expect("the window is connected");
    for tree in [view.root_tree(), view.detail_tree()].into_iter().flatten() {
        said(&tree, &mut shown);
    }
    for rows in &lists {
        let rows = rows.borrow();
        for index in 0..rows.len() {
            if let Some(row) = rows.key_at(index).and_then(|key| rows.row(&key).cloned()) {
                said(&row, &mut shown);
            }
        }
    }
    shown
}

/// Every text `node` says, rich text a line per paragraph.
fn said(node: &UiNode, out: &mut Vec<String>) {
    for value in node.props.values() {
        match value {
            Value::Text(text) => out.push(text.clone()),
            Value::Rich(rich) => out.extend(rich.blocks.iter().map(|block| block.text.clone())),
            _ => {}
        }
    }
    for child in &node.children {
        said(child, out);
    }
}

/// The person clicks the row of the tree or list titled `title`.
fn choose_row(session: &mut Session, title: &str) {
    let (x, y) = note_row(session, title);
    session.window.click_at(x, y);
    session.settle();
}

/// The person clicks the sidebar's place `label`.
fn choose_place(session: &mut Session, label: &str) {
    let (x, y) = place_at(session, label);
    session.window.click_at(x, y);
    session.settle();
}

/// The resources the collection `field` of the root of `app` holds, in its order.
fn items_of(session: &mut Session, app: &str, field: &str) -> Vec<ResourceRef> {
    session.settle();
    let host = session.instance_host();
    let root = host.root_of(app).expect("the app's root");
    let Ok(RtValue::List(items)) = host.runtime().read(&root, field) else {
        panic!("{app}'s {field} is a collection");
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            RtValue::Ref(item) => Some((*item.target).clone()),
            _ => None,
        })
        .collect()
}

/// What the resource `at` holds in `field`.
fn read(session: &Session, at: &ResourceRef, field: &str) -> Option<RtValue> {
    session.instance_host().runtime().read(at, field).ok()
}

/// The id of what the window shows beside its list or tree, if it shows one: the resource the
/// page's first bound field edits, in the level after the list's or in the shell's content column.
fn opened(session: &mut Session) -> Option<String> {
    let view = session.hosted().view()?;
    if let Some(target) = view.detail_target() {
        return Some(target.id_string());
    }
    let root = view.root_tree()?;
    let mut page = Vec::new();
    super::content_nodes(&root, &mut page);
    let (edited, _) = page
        .into_iter()
        .find_map(|node| {
            find(node, &|node| {
                node.binding
                    .as_ref()
                    .and_then(|binding| binding.field())
                    .is_some()
            })
        })?
        .binding
        .as_ref()?
        .field()?;
    // A control names what it edits by the id the app publishes it under: `tl:<app>:<id>`.
    Some(edited.splitn(3, ':').nth(2).unwrap_or(edited).to_owned())
}

/// The rows the window's lists hold, in the order they list them, every row asked for as a window
/// tall enough for all of them asks.
fn rows(session: &mut Session) -> Vec<UiNode> {
    let lists: Vec<_> = {
        let view = session.hosted().view().expect("the window is connected");
        view.lists()
            .into_iter()
            .filter(|list| !list.starts_with(tilo_app_window::shell::DETAIL))
            .filter_map(|list| view.rows_of(&list))
            .collect()
    };
    for rows in &lists {
        let len = rows.borrow().len();
        rows.borrow_mut().request_range(0..len, None);
    }
    session.settle();
    let mut held = Vec::new();
    for rows in &lists {
        let rows = rows.borrow();
        for index in 0..rows.len() {
            held.extend(rows.key_at(index).and_then(|key| rows.row(&key).cloned()));
        }
    }
    held
}

/// The titles of the rows the window lists, in the order it lists them.
fn listed(session: &mut Session) -> Vec<String> {
    rows(session).iter().map(super::title_of).collect()
}

/// The row the window lists with `title`, as the list holds it: what it draws, its menu and the
/// swipe its item offers.
pub(super) fn row(session: &mut Session, title: &str) -> UiNode {
    rows(session)
        .into_iter()
        .find(|row| super::title_of(row) == title)
        .unwrap_or_else(|| panic!("the window lists no row {title:?}"))
}

/// The marks the row shows beside its title, as the app drew them.
fn marks(row: &UiNode) -> Vec<String> {
    let drawn = row.of_kind("ui.ListRow");
    drawn
        .into_iter()
        .filter_map(|row| row.props.get("mark").map(display))
        .collect()
}

/// The action the row offers when a person swipes it, and whether it destroys what it names.
fn swipe(row: &UiNode) -> Option<(String, bool)> {
    let actions = row.of_kind("ui.SwipeAction");
    actions.first().map(|action| {
        (
            action.props.get("label").map(display).unwrap_or_default(),
            action.props.get("destructive") == Some(&Value::Bool(true)),
        )
    })
}

/// Whether the window shows the row `title` selected, as a person and a screen reader see it. A
/// row is named by its title and its secondary line, so the whole title, then the join, is what
/// is matched.
fn selected(session: &mut Session, title: &str) -> bool {
    let joined = format!("{title}, ");
    session.window.a11y().into_iter().any(|(_, node)| {
        let said = node.label().map(str::trim).unwrap_or_default();
        (said == title || said.starts_with(&joined)) && node.is_selected() == Some(true)
    })
}

/// The notice up in the window's bar, as a person reads it.
fn notice() -> Option<ui::window_toolbar::ToolbarNotice> {
    ui::window_toolbar::notice()
}

/// Deliver the window's own find on the app's resource `resource`, as the shell's bar calls the
/// app's action: what it answered, read as its find state.
fn find_in(session: &mut Session, app: &str, resource: &str, arguments: &Json) -> Json {
    let address =
        ui::tilo_actions::ActionAddress::new(format!("tl:{app}:{resource}"), "find").encode();
    let answer = session.invoke_as(
        &ui::tilo_actions::MemberId::person("ada").into(),
        &address,
        arguments,
    );
    let ui::tilo_actions::InvocationUpdate::Succeeded { output, .. } = answer else {
        panic!("the find answered: {answer:?}");
    };
    let text = output
        .value
        .as_ref()
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    serde_json::from_str(text).unwrap_or_else(|error| panic!("the find's answer reads: {error}"))
}

/// The replace-all verb the document's find answers to, delivered on `app`'s `resource`.
fn replace_all_in(session: &mut Session, app: &str, resource: &str, with: &str) -> Json {
    let address =
        ui::tilo_actions::ActionAddress::new(format!("tl:{app}:{resource}"), "replace_all")
            .encode();
    let answer = session.invoke_as(
        &ui::tilo_actions::MemberId::person("ada").into(),
        &address,
        &json!({ "with": with }),
    );
    let ui::tilo_actions::InvocationUpdate::Succeeded { output, .. } = answer else {
        panic!("the replacement answered: {answer:?}");
    };
    let text = output
        .value
        .as_ref()
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    serde_json::from_str(text).unwrap_or_else(|error| panic!("the replacement reads: {error}"))
}

// ----- the notebook ------------------------------------------------------------------------

/// A notebook's window is its tree, the note chosen in it beside it: the bar offers New note and
/// names the note the page shows, the page edits that note's title as its large title, and the
/// window says which note it shows so a desktop tells two windows of one app apart.
#[test]
fn a_notebook_is_its_tree_with_the_chosen_note_beside_it_naming_the_window() {
    let mut session = staged(NOTES, "a week of notes");
    let shell = session
        .hosted()
        .view()
        .and_then(tilo_app_window::AppWindow::shell_ref)
        .map(|shell| {
            (
                shell.has_overview(),
                shell.has_sidebar(),
                shell.has_content(),
            )
        })
        .expect("the window's shell");
    assert_eq!(
        shell,
        (false, true, true),
        "the notebook is the sidebar's tree, and the note chosen stands beside it"
    );
    let notes = listed(&mut session);
    assert_eq!(
        notes.first().map(String::as_str),
        Some("Q3 plan"),
        "{notes:?}"
    );
    let shell_tree = composed(&mut session);
    assert_eq!(prop(&shell_tree, "sidebar_title").as_deref(), Some("Notes"));
    // The notebook's own commands stand in the menu over the tree — its File commands, and the
    // sub-note it makes inside the note open — and the window's primary action is not among
    // them: the bar offers that once.
    let head = buttons_in(&shell_tree, "sidebar_actions");
    assert!(
        !head.contains(&"New note".to_owned()),
        "the sidebar's header offers no button of the window's: {head:?}"
    );
    let commands = menu_items_in(&shell_tree, "sidebar_actions");
    assert!(
        commands.contains(&"New sub-note".to_owned()),
        "the notebook's own command stands where its head does: {commands:?}"
    );
    assert!(
        buttons_in(&shell_tree, "actions").contains(&"New note".to_owned()),
        "the window's primary action stands in its bar: {:?}",
        buttons_in(&shell_tree, "actions")
    );
    assert_eq!(
        session.hosted().window_title(),
        Some("Q3 plan"),
        "the window opens on the notebook's first note and is named by it"
    );

    choose_row(&mut session, "Standups");
    assert_eq!(
        session.hosted().window_title(),
        Some("Standups"),
        "the note chosen beside the tree names the window now"
    );
    let shell_tree = composed(&mut session);
    assert_eq!(
        prop(&shell_tree, "title").as_deref(),
        Some("Standups"),
        "the bar names the note the page shows, for when the page's heading scrolls away"
    );
    let title = part_of(&shell_tree, "content")
        .into_iter()
        .find_map(|node| find(node, &|node| node.kind == "ui.TextInput"))
        .expect("the page edits the note's title");
    assert!(
        matches!(title.props.get("title"), Some(&Value::Bool(true))),
        "the page binds the title as its large title: {:?}",
        title.props.get("title")
    );
    // Renaming the note on its page renames its row in the tree.
    let key = title.key.clone();
    session
        .hosted()
        .view()
        .expect("the window is connected")
        .act(UiEvent::Edit(key, "Plans for the week".to_owned()));
    session.settle();
    let notes = listed(&mut session);
    assert!(
        notes.iter().any(|shown| shown == "Plans for the week"),
        "{notes:?}"
    );
}

/// An empty notebook says so once: the tree lists nothing and the body says what starts the
/// first. The state offers the window's primary action where the bar also keeps it: the one
/// operation, offered where a person looks. What it makes opens beside the tree.
#[test]
fn an_empty_notebook_says_so_in_its_body_and_its_states_action_makes_the_first_note() {
    let mut session = Session::notes();
    let shell_tree = composed(&mut session);
    let empty = shell_tree.of_kind("ui.EmptyState");
    assert_eq!(
        empty.len(),
        1,
        "one state, in the body: the tree lists nothing of its own: {empty:?}"
    );
    assert!(
        empty
            .iter()
            .any(|state| prop(state, "title").as_deref() == Some("Start your first note")),
        "the body says what starts the first: {empty:?}"
    );
    let offered: Vec<&UiNode> = empty
        .iter()
        .filter(|state| state.props.contains_key("action"))
        .copied()
        .collect();
    assert_eq!(offered.len(), 1, "one state offers the action: {empty:?}");
    assert_eq!(prop(offered[0], "action").as_deref(), Some("New note"));
    assert_eq!(
        buttons_in(&shell_tree, "actions")
            .iter()
            .filter(|label| *label == "New note")
            .count(),
        0,
        "the bar does not repeat the primary the start state offers: {empty:?}"
    );
    press_new_note(&mut session);
    session.settle();
    assert_eq!(items_of(&mut session, NOTES, "notes").len(), 1);
    assert_eq!(listed(&mut session), ["Untitled"]);
    assert!(
        opened(&mut session).is_some(),
        "the note it made stands beside the tree"
    );
    // The first note brings the bar's own New note back: the start state is gone.
    assert_eq!(
        buttons_in(&composed(&mut session), "actions")
            .iter()
            .filter(|label| *label == "New note")
            .count(),
        1,
        "the bar's New note comes back with the first item"
    );
}

/// What an agent session or a script makes moves nobody's view: the note the
/// person has open stays open, and only their own press opens what it made.
#[test]
fn what_an_agent_or_a_script_creates_through_the_api_moves_nobodys_view() {
    let mut session = Session::notes();
    let root = super::root_id(&session, NOTES);
    let notebook = format!("tl:{NOTES}:{root}");
    let new_note = action_id(&mut session, &notebook, "New note");
    press_new_note(&mut session);
    session.settle();
    let mine = opened(&mut session).expect("the person's note opened");
    // An agent session makes a note, and so does a script on the control socket, which acts as
    // the person but not at the window.
    let (agent, ambient) = agent_session();
    let script = ActionInvoker::person("ada".to_owned());
    for (invoker, ambient) in [(agent.clone(), Some(&ambient)), (script, None)] {
        session
            .invoke(Some(invoker), ambient, &notebook, &new_note, &Map::new())
            .unwrap();
        session.settle();
        assert_eq!(
            opened(&mut session).as_ref(),
            Some(&mine),
            "the note the agent made did not open"
        );
    }
    assert_eq!(items_of(&mut session, NOTES, "notes").len(), 3);
    // The person pressing New note opens what it made, and an agent's note after it leaves it.
    press_new_note(&mut session);
    session.settle();
    let theirs = opened(&mut session).expect("the person's second note opened");
    assert_ne!(theirs, mine, "the press opened the note it made");
    session
        .invoke(
            Some(agent),
            Some(&ambient),
            &notebook,
            &new_note,
            &Map::new(),
        )
        .unwrap();
    session.settle();
    assert_eq!(items_of(&mut session, NOTES, "notes").len(), 5);
    assert_eq!(
        opened(&mut session),
        Some(theirs),
        "an agent's note leaves the person's open"
    );
}

/// The mark of what an agent's run changed lists each item it made, titled by the item: pressing
/// one opens that note beside the tree.
#[test]
fn a_change_marks_item_opens_the_note_it_names() {
    let mut session = Session::notes();
    let root = super::root_id(&session, NOTES);
    let notebook = format!("tl:{NOTES}:{root}");
    let new_note = action_id(&mut session, &notebook, "New note");
    press_new_note(&mut session);
    session.settle();
    let mine = opened(&mut session).expect("the person's note opened");
    let (agent, ambient) = agent_session();
    session
        .invoke(
            Some(agent),
            Some(&ambient),
            &notebook,
            &new_note,
            &Map::new(),
        )
        .unwrap();
    session.settle();
    let item = find(&composed(&mut session), &|node| {
        node.key.ends_with("~change~since-0~item")
    })
    .map(|node| node.key.clone())
    .expect("the mark lists what the run made");
    assert_eq!(
        opened(&mut session).as_ref(),
        Some(&mine),
        "the mark's item does not open itself"
    );
    fire(&mut session, &item, "press", None);
    let shown = opened(&mut session).expect("pressing the mark's item opens it");
    assert_ne!(shown, mine, "the mark opened the note the run made");
    assert!(
        items_of(&mut session, NOTES, "notes")
            .iter()
            .any(|note| note.id_string().ends_with(&shown)),
        "a note of the notebook: {shown}"
    );
}

/// A scenario stages its data once, however many frames the window runs after it.
#[test]
fn a_scenario_stages_exactly_its_data_however_many_frames_run() {
    let mut session = staged(NOTES, "a week of notes");
    let staged = items_of(&mut session, NOTES, "notes").len();
    assert_eq!(staged, 8, "the scenario's notes");
    for _ in 0..6 {
        session.settle();
    }
    assert_eq!(items_of(&mut session, NOTES, "notes").len(), staged);
    assert_eq!(listed(&mut session).len(), staged);
    assert_eq!(
        super::store(&session)
            .resources_of(
                &session
                    .instance_host()
                    .root_of(NOTES)
                    .expect("the notebook")
                    .ty
            )
            .expect("the store answers")
            .len(),
        1,
        "one notebook"
    );
}

/// The window's find narrows the tree to the notes it finds, with the notes they stand under,
/// finds a note by the words of its body, and widens back to the tree as it was when it closes:
/// the app's own search, run where the notebook is and counted from the rows it left.
#[test]
fn find_in_a_windows_list_narrows_it_in_place_and_counts_what_is_left() {
    let mut session = staged(NOTES, "a week of notes");
    let notebook = listed(&mut session);
    assert!(notebook.len() > 4, "the notebook's tree: {notebook:?}");
    let root = root_id(&session, NOTES);
    let state = find_in(&mut session, NOTES, &root, &json!({ "query": "Monday" }));
    assert_eq!(state["acts_on"], "list", "a list narrows in place: {state}");
    assert_eq!(
        listed(&mut session),
        ["Q3 plan", "Standups", "Monday"],
        "the note the words name, and the notes it stands under"
    );
    assert_eq!(
        state["current"], 3,
        "how many rows the search left: {state}"
    );
    assert_eq!(
        state["total"],
        json!(notebook.len()),
        "of how many the tree showed: {state}"
    );
    let state = find_in(&mut session, NOTES, &root, &json!({ "query": "sync bug" }));
    assert_eq!(
        listed(&mut session),
        ["Q3 plan", "Standups", "Monday"],
        "the note whose body says it, with the way to it"
    );
    assert_eq!(state["current"], 3, "the notes and their way to them");
    find_in(&mut session, NOTES, &root, &json!({ "query": "" }));
    assert_eq!(
        listed(&mut session),
        notebook,
        "the tree widens back to the notebook's notes"
    );
}

/// Find in an open note counts its matches and steps through them; replacing all of them is one
/// change, one step to undo. The window's find is the app's own.
#[test]
fn find_in_an_open_note_counts_its_matches_and_replaces_them_all_in_one_change() {
    let mut session = Session::notes();
    super::new_note(&mut session, "Cargo");
    session
        .window
        .type_text("Ship the boat. Ship the crew. Ship the cargo.");
    session.settle();
    assert_eq!(
        super::body_text(&mut session),
        "Ship the boat. Ship the crew. Ship the cargo."
    );
    let note = opened(&mut session).expect("the note is open beside the tree");
    let found = find_in(&mut session, NOTES, &note, &json!({ "query": "Ship" }));
    assert_eq!(
        found["total"], 3,
        "the note holds the words thrice: {found}"
    );
    assert_eq!(found["current"], 1, "the first is the one it stands on");
    assert_eq!(
        found["acts_on"], "document",
        "a document's matches are stepped"
    );
    assert_eq!(
        found["matches"][2]["snippet"], "Ship the cargo",
        "every match with the words around it: {found}"
    );
    // The window steps to the next match, as Enter in the bar does.
    let stepped_address =
        ui::tilo_actions::ActionAddress::new(format!("tl:{NOTES}:{note}"), "find_step").encode();
    let stepped = session.invoke_as(
        &ui::tilo_actions::MemberId::person("ada").into(),
        &stepped_address,
        &json!({ "forward": true }),
    );
    let ui::tilo_actions::InvocationUpdate::Succeeded { output, .. } = stepped else {
        panic!("the step answered: {stepped:?}");
    };
    let state: Json = serde_json::from_str(
        output
            .value
            .as_ref()
            .and_then(|value| value.as_str())
            .unwrap_or_default(),
    )
    .expect("the step's answer reads");
    assert_eq!(state["current"], 2, "the next match: {state}");

    let replaced = replace_all_in(&mut session, NOTES, &note, "Launch");
    assert_eq!(
        replaced["total"], 0,
        "nothing of the words is left to find: {replaced}"
    );
    assert_eq!(
        super::body_text(&mut session),
        "Launch the boat. Launch the crew. Launch the cargo.",
        "every match replaced"
    );
    // The replacement is one step: one undo takes every match back.
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(
        super::body_text(&mut session),
        "Ship the boat. Ship the crew. Ship the cargo.",
        "one undo takes the whole replacement back"
    );
}

/// A note that left with the note it stood under is gone: nothing of it reads, and opening it
/// shows none of what it held.
#[test]
fn a_note_that_left_with_the_note_it_stood_under_shows_nothing_of_it() {
    let mut session = staged(NOTES, "a week of notes");
    let notes = items_of(&mut session, NOTES, "notes");
    let parent_of = |session: &Session, note: &ResourceRef| match read(session, note, "parent") {
        Some(RtValue::Opt(Some(held))) => match *held {
            RtValue::Ref(parent) => Some((*parent.target).clone()),
            _ => None,
        },
        _ => None,
    };
    let (parent, under) = notes
        .iter()
        .find_map(|note| parent_of(&session, note).map(|parent| (parent, note.clone())))
        .expect("a note of the scenario stands under another");
    let Some(RtValue::Text(title)) = read(&session, &under, "title") else {
        panic!("a note is titled");
    };
    let host = session.instance_host();
    let notebook = host.root_of(NOTES).expect("the notebook");
    let delete = host
        .package(NOTES)
        .and_then(|package| {
            package
                .meta
                .actions
                .iter()
                .find(|action| action.name == "delete")
                .map(|action| action.id.clone())
        })
        .expect("Notes declares `delete`");
    host.runtime()
        .invoke_action(
            &tilolang_tilo::runtime::Actor::Member(tilolang_tilo::runtime::ids::MemberId::person(
                "ada",
            )),
            (
                delete,
                vec![RtValue::resource(&notebook), RtValue::resource(&parent)],
            ),
        )
        .expect("the person deletes the note");
    session.settle();
    assert!(
        !items_of(&mut session, NOTES, "notes").contains(&under),
        "the note went with the one it stood under"
    );
    // A record that left reads as its type's start, not as the note it was: no title of it
    // survives the change that took it.
    let gone = read(&session, &under, "title");
    assert!(
        gone.is_none() || matches!(gone.as_ref(), Some(RtValue::Text(read)) if read.is_empty()),
        "nothing of the note reads: {gone:?}"
    );
    session.instance_mut().reveal(under.id_string());
    session.settle();
    assert!(
        !everything_shown(&mut session).contains(&title),
        "the page of a note that is gone shows no title"
    );
}

// ----- a list's search ---------------------------------------------------------------------

/// The window's find narrows a project's tasks to the ones whose title or notes say the words,
/// and widens back to the project's tasks when it closes: the list is the project's own, so its
/// app answers where the project is.
#[test]
fn find_in_a_projects_tasks_narrows_them_in_place() {
    let mut session = staged(TASKS, "a busy week");
    choose_place(&mut session, "Website launch");
    let before = listed(&mut session);
    assert!(before.len() > 3, "the project lists its tasks: {before:?}");
    // What the list's find acts on is the window's list, whichever resource the window shows:
    // the shell names the window's own, as it does for a document's find.
    let shown = root_id(&session, TASKS);
    let found = find_in(&mut session, TASKS, &shown, &json!({ "query": "pricing" }));
    assert_eq!(
        found["acts_on"], "list",
        "the project's list narrows: {found}"
    );
    let rows = listed(&mut session);
    assert_eq!(rows.len(), 1, "one task says it: {rows:?}");
    assert!(rows[0].contains("pricing"), "{rows:?}");
    let found = find_in(&mut session, TASKS, &shown, &json!({ "query": "offline" }));
    let rows = listed(&mut session);
    assert_eq!(rows.len(), 1, "the task whose notes say it: {rows:?}");
    assert!(rows[0].contains("launch post"), "{rows:?}");
    assert_eq!(
        found["total"],
        json!(before.len()),
        "of what the project listed"
    );
    find_in(&mut session, TASKS, &shown, &json!({ "query": "" }));
    assert_eq!(
        listed(&mut session),
        before,
        "the list widens back to the place's tasks"
    );
}

// ----- chat --------------------------------------------------------------------------------

/// The places of the sidebar under `node`, in order.
fn places(node: &UiNode, out: &mut Vec<String>) {
    let items = node.of_kind("ui.NavItem");
    out.extend(
        items
            .into_iter()
            .filter_map(|item| item.props.get("label").map(display)),
    );
}

/// Each heading of the sidebar and its places.
fn sections(node: &UiNode) -> Vec<(String, Vec<String>)> {
    let found = node.of_kind("ui.NavSection");
    found
        .into_iter()
        .map(|section| {
            let mut held = Vec::new();
            places(section, &mut held);
            (
                section.props.get("title").map(display).unwrap_or_default(),
                held,
            )
        })
        .collect()
}

/// A workspace with no channels says so once, offers New channel once, and the channel it makes
/// is in the sidebar before anyone writes in it; a workspace's channels stand under their
/// categories, with the people to write to under a heading of their own.
#[test]
fn a_new_channel_is_in_the_sidebar_before_anyone_writes_and_every_channel_under_its_category() {
    let mut session = Session::new(CHAT, "ada");
    let shell = composed(&mut session);
    assert_ne!(
        shell.props.get("nothing_listed"),
        Some(&Value::Bool(true)),
        "the places list the workspace's agent from the first day"
    );
    assert!(
        !part_of(&shell, "sidebar").is_empty(),
        "the places stand in the sidebar"
    );
    let empty = shell.of_kind("ui.EmptyState");
    assert_eq!(empty.len(), 1, "one state, once: {empty:?}");
    assert_eq!(prop(empty[0], "title").as_deref(), Some("No channels yet"));
    assert!(
        empty[0].props.contains_key("message"),
        "with the line that says what a channel is for"
    );
    let new_channel = key_of(&shell, "ui.Button", "label", "New channel");
    fire(&mut session, &new_channel, "press", None);
    assert_eq!(items_of(&mut session, CHAT, "channels").len(), 1);
    let shell = composed(&mut session);
    let item = find(&shell, &|node| {
        node.kind == "ui.NavItem"
            && node.props.get("label").map(display).as_deref() == Some("new-channel")
    })
    .expect("the new channel is in the sidebar, no message written");
    assert_eq!(
        item.props.get("icon").map(display).as_deref(),
        Some("hash"),
        "with the channels' glyph"
    );

    let mut team = staged(CHAT, "a team's channels");
    let shell = composed(&mut team);
    let grouped = sections(&shell);
    let named = |title: &str| {
        grouped
            .iter()
            .find(|(heading, _)| heading == title)
            .map_or_else(
                || panic!("the sidebar has a {title} heading: {grouped:?}"),
                |(_, held)| held.clone(),
            )
    };
    assert_eq!(
        named("Team"),
        ["design", "release", "planning", "Standup"],
        "the category holds its channels, the voice one beside the text"
    );
    assert_eq!(named("Social"), ["weekend", "books"]);
    assert_eq!(
        named("Direct messages"),
        ["Everyone"],
        "the people of the workspace are a page of their own"
    );
    let mut all = Vec::new();
    places(&shell, &mut all);
    assert_eq!(
        all.get(..2),
        Some(&["general".to_owned(), "random".to_owned()][..]),
        "the channels outside any category first: {all:?}"
    );
}

/// A message's `open`, as a search hit of it names it, shows the channel the message is in, and
/// the window publishes no search entry of its own: the device's daemon indexes the store.
#[test]
fn search_finds_chat_messages_and_a_hit_opens_their_channel() {
    let mut session = staged(CHAT, "a team's channels");
    let said = "Coffee machine on the third floor is fixed.";
    assert_ne!(
        session.hosted().window_title(),
        Some("general"),
        "the scenario opens another channel"
    );
    // The window publishes no search entry: the device's daemon indexes the workspace's store.
    session.assert_no_index_delta();
    // The address a hit of the message names: the message it is, which its `open` shows in the
    // channel it is in.
    let hit = message_naming(&session, "third floor")
        .unwrap_or_else(|| panic!("the scenario wrote the message"));
    session.instance_mut().reveal(hit);
    session.settle();
    assert_eq!(
        session.hosted().window_title(),
        Some("general"),
        "the hit opened the channel the message is in"
    );
    assert!(
        everything_shown(&mut session)
            .iter()
            .any(|text| text.contains(said)),
        "which shows the message"
    );
}

/// The address a search hit of the message saying `words` names, read from the chat the window
/// shows: the message's own resource, which its `open` shows in the conversation it is in.
fn message_naming(session: &Session, words: &str) -> Option<String> {
    use tilolang_tilo::runtime::Value;
    let host = session.instance_host();
    let root = host.root_of(CHAT).ok()?;
    let conversations = |at: &tilolang_tilo::runtime::ResourceRef| -> Vec<Value> {
        match host.runtime().read(at, "channels") {
            Ok(Value::List(items)) => items,
            _ => Vec::new(),
        }
    };
    let mut pending = conversations(&root);
    while let Some(channel) = pending.pop() {
        let Value::Ref(channel) = channel else {
            continue;
        };
        // A category lists channels; a channel lists the messages said in it.
        let nested = conversations(&channel.target);
        if !nested.is_empty() {
            pending.extend(nested);
            continue;
        }
        let Ok(Value::List(messages)) = host.runtime().read(&channel.target, "messages") else {
            continue;
        };
        for message in messages {
            let Value::Ref(message) = message else {
                continue;
            };
            let Ok(Value::Rich(body)) = host.runtime().read(&message.target, "body") else {
                continue;
            };
            if body.written_text().contains(words) {
                return Some(format!("tl:{CHAT}:{}", message.target.id_string()));
            }
        }
    }
    None
}

// ----- the Action API ----------------------------------------------------------------------

/// What the host's operation labelled `label` answers an agent session given `arguments`.
fn agent_runs(session: &mut Session, label: &str, arguments: &Json) -> Result<Json, String> {
    let action = action_id(session, HOST, label);
    let (agent, ambient) = agent_session();
    session
        .invoke(
            Some(agent),
            Some(&ambient),
            HOST,
            &action,
            arguments.as_object().expect("arguments are an object"),
        )
        .map(|output| output.value.unwrap_or_default())
}

/// An agent finds the host's operations through the Action API: the catalogue names every app's
/// actions, and a block answers as a view, as a value, or with why it does not compile.
#[test]
fn an_agent_reads_the_catalogue_and_a_view_block_a_value_block_and_a_bad_block_answer_it() {
    let mut session = Session::notes();
    let catalogue = agent_runs(&mut session, "List catalogue", &json!({})).unwrap();
    assert!(
        catalogue.to_string().contains(NOTES),
        "the catalogue names the notebook's actions: {catalogue}"
    );
    let run = |session: &mut Session, source: &str| {
        agent_runs(session, "Run a block", &json!({ "source": source }))
    };
    let view = run(&mut session, "stack { text(\"Hello from an agent\") }").unwrap();
    assert_eq!(view["kind"], "view", "{view}");
    let data = run(&mut session, "1 + 2").unwrap();
    assert_eq!(data, json!({"kind": "data", "value": 3}));
    let refused = run(&mut session, "nothing.here(").unwrap_err();
    assert!(refused.contains("does not compile"), "{refused}");
}

/// The first draft on the letters shell.
fn first_draft(session: &mut Session) -> ResourceRef {
    items_of(session, LETTERS, "drafts")
        .into_iter()
        .next()
        .expect("the shell holds a draft")
}

/// Whether the letter went, as the document says: no device sends it again.
fn sent(session: &mut Session, draft: &ResourceRef) -> bool {
    session.settle();
    read(session, draft, "sent") == Some(RtValue::Bool(true))
}

/// The labels of the actions the published resource `resource` offers.
fn offered(session: &mut Session, resource: &str) -> Vec<String> {
    use crate::change_marks::Driven as _;
    let resources = session.harness().resources();
    crate::change_marks::flattened(&resources)
        .into_iter()
        .find(|published| published.id.as_str() == resource)
        .map(|published| published.actions.iter().map(|a| a.label.clone()).collect())
        .unwrap_or_default()
}

/// A letter an agent sends waits for the person on the system's asking view: no action of the
/// window lets the agent answer it, nothing leaves before the person does, and approving it
/// sends it once.
#[test]
fn a_person_approves_an_agents_suggested_send_through_the_api_and_it_leaves_once() {
    let mut session = staged(LETTERS, "a mailbox of letters");
    let draft = first_draft(&mut session);
    let source = format!("letters.send(@letters.Draft:{})", draft.id_string());
    let suggested = agent_runs(&mut session, "Run a block", &json!({ "source": source })).unwrap();
    assert_eq!(suggested["kind"], "invocation", "{suggested}");
    assert_eq!(
        suggested["state"], "asked",
        "an agent's send waits for the person: {suggested}"
    );
    let id = suggested["invocation"].as_str().unwrap().to_owned();
    let record = |session: &mut Session| {
        let host = session.instance_host();
        host.runtime()
            .read_invocation(&host.invocation_ref(&id).unwrap())
            .unwrap()
    };
    assert_eq!(
        record(&mut session).author,
        agent_session().0.acting.by,
        "the suggestion is the agent's"
    );
    assert_eq!(
        session.asked(),
        ["send"],
        "the send waits on the system's asking view"
    );
    assert!(!sent(&mut session, &draft), "nothing left");
    let offered = offered(&mut session, HOST);
    assert!(
        !offered.iter().any(|label| label.starts_with("Decide")),
        "agents never decide: only the person answers, where Tilo asks them: {offered:?}"
    );
    assert!(!sent(&mut session, &draft), "nothing left");
    assert_eq!(session.allow_asked(), 1, "the person approves it once");
    assert_eq!(
        record(&mut session).state,
        "done",
        "the suggestion is decided"
    );
    assert!(sent(&mut session, &draft), "the letter went");
    assert_eq!(
        session.allow_asked(),
        0,
        "approving again changes nothing: the suggestion is decided"
    );
    assert!(
        tilolang_tilo::runtime::store::Store::pending_effects(session.instance_host().store())
            .is_empty(),
        "nothing waits to leave again"
    );
}

/// The person runs the letter's Send through the action API, as the shell's palette, a search
/// row or a script of theirs runs it: to the app as their own step, which the dispatch admitted.
fn run_send(session: &mut Session, draft: &ResourceRef) -> Result<(), String> {
    let resource = tilolang_tilo::naming::resource_id(LETTERS, &draft.id_string());
    let ran = session
        .invoke(None, None, &resource, "send", &Map::new())
        .map(drop);
    session.settle();
    ran
}

/// Bo at a Letters window of Ada's workspace, made its editor: a rule asks an editor first
/// before what leaves the workspace, which their own press does not answer.
fn bo_editing_letters() -> Session {
    let mut session = Session::bo_editing(LETTERS, super::Window::in_harness);
    session.stage("a mailbox of letters");
    session.settle();
    session
}

/// The person presses Send in the open letter's menu: the letter it sends.
fn press_send(session: &mut Session) -> ResourceRef {
    let draft = opened(session).expect("the scenario opens its letter");
    let draft = items_of(session, LETTERS, "drafts")
        .into_iter()
        .find(|letter| letter.id_string() == draft)
        .expect("the open letter is on the shell");
    let send = key_of(&composed(session), "ui.MenuItem", "label", "Send");
    fire(session, &send, "choose", None);
    draft
}

/// Bo's own Send, pressed in the letter's menu, asks him first, waiting for his answer on the
/// system's asking view, and goes once he allows it.
#[test]
fn approving_a_pressed_send_through_the_asking_view_sends_the_letter_once() {
    let mut session = bo_editing_letters();
    let draft = press_send(&mut session);
    assert_eq!(session.asked(), ["send"], "a send asks the person first");
    assert!(
        !sent(&mut session, &draft),
        "nothing leaves before they say so"
    );
    assert_eq!(session.allow_asked(), 1, "the person allows it once");
    assert!(sent(&mut session, &draft), "the letter went");
    session.settle();
    assert!(
        tilolang_tilo::runtime::store::Store::pending_effects(session.instance_host().store())
            .is_empty(),
        "the document says it was delivered, so no device queues it again"
    );
}

/// Bo's own Send asks him first on the system's asking view and goes once he allows it; run
/// again once it went, it is refused with the letter's own reason. An ask is never left as a
/// record nobody shows.
#[test]
fn an_editors_send_asks_the_person_and_a_refused_one_says_why() {
    let mut session = bo_editing_letters();
    let draft = press_send(&mut session);
    assert_eq!(session.asked(), ["send"], "the press asks the person first");
    assert!(
        !sent(&mut session, &draft),
        "nothing leaves before they say so"
    );
    assert_eq!(session.allow_asked(), 1, "the person allows it once");
    assert!(sent(&mut session, &draft), "the letter went");
    assert!(session.asked().is_empty(), "the answered ask is gone");

    let refused = run_send(&mut session, &draft).expect_err("a letter goes once");
    assert!(
        refused.contains("This letter went already"),
        "the refusal says why: {refused}"
    );
    assert!(session.asked().is_empty(), "a refused press asks nothing");
}

/// A send the person declines on the asking view is refused: the letter stays a draft, nothing
/// waits to leave, and the ask is gone.
#[test]
fn a_declined_send_leaves_nothing_written() {
    let mut session = bo_editing_letters();
    let draft = press_send(&mut session);
    assert_eq!(session.asked(), ["send"], "the press asks the person first");
    let before = read(&session, &draft, "subject");
    assert_eq!(session.decline_asked(), 1, "the person declines it");
    assert!(session.asked().is_empty(), "the declined ask is gone");
    assert!(!sent(&mut session, &draft), "the letter stays a draft");
    assert_eq!(
        read(&session, &draft, "subject"),
        before,
        "the letter is as it was"
    );
    assert!(
        tilolang_tilo::runtime::store::Store::pending_effects(session.instance_host().store())
            .is_empty(),
        "nothing waits to leave"
    );
    assert_eq!(session.allow_asked(), 0, "nothing is left to allow");
    assert!(!sent(&mut session, &draft), "nothing left after it either");
}

// ----- an app's own window ----------------------------------------------------------------

/// What `std` does for the standard apps, an app does by composing the toolkit's components with
/// the platform's answers: the shelf builds its own list window, and a person gets the window the
/// platform gives every window — its title, its bar with the shelf's primary action and the
/// window's search, and a book's row carrying the book's mark, the book's and the shelf's
/// commands in its menu, and the shelf's destructive one as its swipe. A destructive command from
/// that menu is offered back from the window's notice, and the primary action opens the book it
/// makes.
#[test]
fn an_apps_own_list_window_gets_the_platforms_title_bar_rows_menu_and_swipe() {
    let mut session = staged(HANDMADE, "two books");
    let shell = composed(&mut session);
    assert!(
        tilo_app_window::shell::has_overview(&shell),
        "the shelf's window is the list it composed"
    );
    assert_eq!(
        prop(&shell, "overview_title").as_deref(),
        Some("Shelf"),
        "the shelf names the list"
    );
    assert_eq!(
        buttons_in(&shell, "overview_actions"),
        ["New book"],
        "the bar leads with the shelf's primary action"
    );
    assert!(
        part_of(&shell, "overview_actions")
            .iter()
            .any(|node| node.kind == "ui.SearchButton"),
        "and the window's search stands beside it: {:?}",
        part_of(&shell, "overview_actions")
    );
    assert_eq!(
        listed(&mut session),
        ["Piranesi", "The Dispossessed"],
        "the shelf lists its books in its order"
    );
    assert_eq!(
        session.hosted().window_title(),
        Some("Piranesi"),
        "the book the scenario opened stands beside the shelf, and names the window"
    );

    // The row of the book the window shows stands chosen, as the platform chooses the row of what
    // its list opens.
    let books = items_of(&mut session, HANDMADE, "books");
    assert_eq!(
        opened(&mut session).as_deref(),
        Some(books[0].id_string().as_str()),
        "the first book is the one shown"
    );
    assert!(selected(&mut session, "Piranesi"), "its row stands chosen");

    // Each row is the app's own: a book read stands marked, and its menu offers the book's action
    // and the shelf's on it, in the order the app declares them.
    assert_eq!(marks(&row(&mut session, "The Dispossessed")), ["check"]);
    assert!(
        marks(&row(&mut session, "Piranesi")).is_empty(),
        "the book read stands marked, the one unread not"
    );
    let menu = super::menus::row_menu(&mut session, "Piranesi");
    assert_eq!(
        menu.get(..2),
        Some(&["Mark read".to_owned(), "Remove".to_owned()][..]),
        "the book's menu carries its own action and the shelf's first: {menu:?}"
    );
    assert_eq!(
        menu.len(),
        4,
        "the platform's Export… and Copy link close it: {menu:?}"
    );
    assert_eq!(
        swipe(&row(&mut session, "Piranesi")),
        Some(("Remove".to_owned(), true)),
        "and the shelf's destructive action is the book's swipe"
    );

    // Removing is destructive: a plain press asks first, and Shift held on the press is the
    // person's yes, which runs it at once.
    session.window.press_named_shifted("Remove");
    session.settle();
    assert!(session.asked().is_empty(), "Shift is the person's own yes");
    assert_eq!(listed(&mut session), ["The Dispossessed"]);
    let undo = notice().expect("the window's bar offers to undo the removal");
    assert_eq!(
        undo.text, "Remove: Piranesi",
        "the notice names the book it removed: {undo:?}"
    );
    assert!(
        undo.actions.iter().any(|action| action.name == "Undo"),
        "the notice offers to take the removal back: {undo:?}"
    );
    // What it offers is the person's undo: the book comes back, where it stood.
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(listed(&mut session), ["Piranesi", "The Dispossessed"]);

    // The shelf's primary action makes a book and opens it beside the list.
    let new_book = session.doing("Shelf", "new_book");
    let (x, y) = session.control(&new_book);
    session.window.click_at(x, y);
    session.settle();
    assert_eq!(
        listed(&mut session),
        ["Piranesi", "The Dispossessed", "Untitled"]
    );
    let shown = opened(&mut session).expect("the book it made opened beside the shelf");
    let made = items_of(&mut session, HANDMADE, "books")
        .into_iter()
        .find(|book| book.id_string() == shown)
        .expect("the book it made is on the shelf");
    assert_eq!(
        read(&session, &made, "title"),
        Some(RtValue::Text("Untitled".to_owned()))
    );
    assert_eq!(
        session.hosted().window_title(),
        Some("Untitled"),
        "the window names the book the shelf's action made and opened"
    );
}

/// A scenario stages the workspace as the capture person's own: no change of it is somebody
/// else's that they have not seen, so the window counts none and no row is marked. The reactions
/// the notebook shows are the sample's, not unseen steps of Ada's and Leo's.
#[test]
fn a_staged_week_of_notes_leaves_no_change_marks() {
    let mut session = staged(NOTES, "a week of notes");
    assert!(
        crate::change_marks::marks(&mut session).is_empty(),
        "the window counts a change nobody has seen"
    );
}

/// A staged note's changes happen after it was made: no version of it is dated before its
/// creation, so its page cannot say it was created just now over an edit from yesterday.
#[test]
fn a_staged_note_versions_do_not_predate_its_creation() {
    let mut session = staged(NOTES, "a week of notes");
    let plan = items_of(&mut session, NOTES, "notes").remove(0);
    let versions = session
        .instance_host()
        .runtime()
        .versions(&plan)
        .expect("the note's versions");
    let made = versions
        .iter()
        .find(|version| version.kind == VersionKind::Created)
        .expect("the note was made");
    assert!(
        versions.iter().all(|version| version.at >= made.at),
        "a change of the note predates its creation: {versions:?}"
    );
}

/// One comment's row says what was said once: a comment made from nothing is its own thread, so
/// it is not repeated as the line under its own title.
#[test]
fn a_staged_comment_row_says_its_words_once() {
    let mut session = staged(DISCUSSION, "what people said lately");
    let twice = |row: &UiNode| -> Option<String> {
        let shown = find(row, &|node| node.kind == "ui.ListRow")
            .and_then(|row| Some((prop(row, "title")?, prop(row, "secondary")?)))?;
        (shown.0 == shown.1).then_some(shown.0)
    };
    let repeated: Vec<String> = rows(&mut session).iter().filter_map(twice).collect();
    assert!(
        repeated.is_empty(),
        "rows repeating their own title: {repeated:?}"
    );
}
