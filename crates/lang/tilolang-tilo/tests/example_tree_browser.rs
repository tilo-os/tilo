//! The Tree Browser example (`examples/apps/tree-browser`): a tree of a notebook's sections in a
//! shell's sidebar, the chosen section's page beside it, the choice the window's own and what is
//! written in a section the notebook's, undoable, and nothing to write in a group.

use tilolang_runtime::{InvokeOutcome, ResourceRef, UiNode, Value, ViewInstance};

use crate::fixtures::{Replica, Workspace, action_id, nodes, person, target, texts};

const SOURCE: &str = include_str!("../../../../examples/apps/tree-browser/app.tl");
const IDS: &str = include_str!("../../../../examples/apps/tree-browser/app.ids");
const APP: &str = "so.tilo.example.tree-browser";

fn notebook() -> Replica {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(SOURCE, IDS)]);
    ada.commit();
    ada
}

fn refs(r: &Replica, field: &str) -> Vec<ResourceRef> {
    match r.read(&r.root(APP), field) {
        Value::List(items) => items.iter().map(target).collect(),
        other => panic!("the notebook's {field} reads {other:?}"),
    }
}

/// The places of the tree, in the order a new notebook makes them.
const PLACES: [&str; 6] = [
    "notebook", "work", "projects", "meetings", "personal", "journal",
];

/// The node of the tree at `place` (`meetings`).
fn node(r: &Replica, place: &str) -> ResourceRef {
    let at = PLACES
        .iter()
        .position(|p| *p == place)
        .unwrap_or_else(|| panic!("no place {place}"));
    refs(r, "nodes").swap_remove(at)
}

/// The section written at `place`.
fn section(r: &Replica, place: &str) -> ResourceRef {
    let at = node(r, place);
    refs(r, "sections")
        .into_iter()
        .find(|s| target(&r.read(s, "node")) == at)
        .unwrap_or_else(|| panic!("{place} is a section"))
}

fn text(r: &Replica, at: &ResourceRef, field: &str) -> String {
    match r.read(at, field) {
        Value::Text(text) => text,
        other => panic!("{field} reads {other:?}"),
    }
}

fn tree_key(view: &ViewInstance) -> String {
    view.tree()
        .first_of_kind("ui.TreeView")
        .expect("the window holds the notebook's tree")
        .key
        .clone()
}

fn choose(view: &mut ViewInstance, n: &ResourceRef) {
    let tree = tree_key(view);
    view.fire_with(&tree, "select", Some(&Value::resource(n)))
        .unwrap();
    view.poll_patches().unwrap();
}

/// The page's control with the placeholder `placeholder`.
fn input(view: &ViewInstance, placeholder: &str) -> UiNode {
    nodes(view.tree())
        .into_iter()
        .find(|n| {
            n.kind == "ui.TextInput"
                && n.props.get("placeholder") == Some(&Value::text(placeholder))
        })
        .unwrap_or_else(|| panic!("the page has the {placeholder} field"))
        .clone()
}

/// The title of the shell: the name of the section shown.
fn shown(view: &ViewInstance) -> Option<Value> {
    view.tree()
        .first_of_kind("ui.NavShell")
        .and_then(|shell| shell.props.get("title").cloned())
}

fn heading(view: &ViewInstance) -> String {
    nodes(view.tree())
        .into_iter()
        .find(|n| {
            n.kind == "ui.Text"
                && n.props
                    .get("role")
                    .is_some_and(|role| format!("{role:?}").contains("title"))
        })
        .and_then(|n| match n.props.get("value") {
            Some(Value::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .expect("the page has a heading")
}

/// The page beside the tree follows the choice, edits that section's own fields, shares
/// through the section's action, and its edits are undoable.
#[test]
fn the_detail_pane_follows_the_selection_and_edits_its_own_section() {
    let ada = notebook();
    let mut view = ada.view(APP);
    view.poll_patches().unwrap();
    assert_eq!(
        heading(&view),
        "Projects",
        "the first section is open at the start"
    );
    for placeholder in ["Untitled section", "Write something…"] {
        let _ = input(&view, placeholder);
    }
    assert!(texts(&view).contains(&"Share".to_owned()));

    choose(&mut view, &node(&ada, "meetings"));
    assert_eq!(heading(&view), "Meetings", "the page follows the choice");
    assert_eq!(shown(&view), Some(Value::text("Meetings")));
    let title = input(&view, "Untitled section").key;
    view.edit(&title, &Value::text("Weekly sync")).unwrap();
    view.poll_patches().unwrap();
    assert!(
        texts(&view).iter().filter(|t| *t == "Weekly sync").count() >= 1,
        "the preview reads the field the input edits: {:?}",
        texts(&view)
    );
    assert_eq!(
        text(&ada, &section(&ada, "meetings"), "title"),
        "Weekly sync"
    );

    choose(&mut view, &node(&ada, "projects"));
    assert_eq!(heading(&view), "Projects");
    assert!(
        !texts(&view).contains(&"Weekly sync".to_owned()),
        "each section has its own fields: {:?}",
        texts(&view)
    );
    let title = input(&view, "Untitled section").key;
    view.edit(&title, &Value::text("Roadmap")).unwrap();
    assert_eq!(text(&ada, &section(&ada, "projects"), "title"), "Roadmap");
    assert!(ada.undo_last(), "an edit of a section is undoable");
    assert_eq!(text(&ada, &section(&ada, "projects"), "title"), "");
    assert_eq!(
        text(&ada, &section(&ada, "meetings"), "title"),
        "Weekly sync",
        "undo takes back the last edit only"
    );

    choose(&mut view, &node(&ada, "meetings"));
    assert!(
        texts(&view).contains(&"Weekly sync".to_owned()),
        "the first section's fields are intact: {:?}",
        texts(&view)
    );
    let share = nodes(view.tree())
        .into_iter()
        .find(|n| n.kind == "ui.Button" && n.props.get("label") == Some(&Value::text("Share")))
        .expect("the page has Share")
        .key
        .clone();
    view.press(&share).unwrap();
    assert_eq!(
        ada.read(&section(&ada, "meetings"), "shared"),
        Value::Bool(true)
    );
    assert_eq!(
        ada.read(&section(&ada, "projects"), "shared"),
        Value::Bool(false)
    );
}

/// Choosing a group shows no page of it: the section shown stays, and the choice is the
/// window's own state, never written to the notebook.
#[test]
fn a_group_only_opens_and_the_choice_is_view_state() {
    let ada = notebook();
    let mut view = ada.view(APP);
    view.poll_patches().unwrap();
    choose(&mut view, &node(&ada, "work"));
    assert_eq!(
        heading(&view),
        "Projects",
        "a group has no page: the section shown stays"
    );
    choose(&mut view, &node(&ada, "journal"));
    assert_eq!(heading(&view), "Journal");
    assert!(!ada.undo_last(), "choosing changed nothing of the notebook");
}

/// A narrow window shows one pane at a time: the window places the tree in the shell's sidebar
/// and the section in its content, and each choice brings the content forward.
#[test]
fn compact_windows_navigate_between_full_width_panes() {
    let ada = notebook();
    let mut view = ada.view(APP);
    view.poll_patches().unwrap();
    let shell = view
        .tree()
        .first_of_kind("ui.NavShell")
        .expect("the window is a shell")
        .clone();
    assert_eq!(shell.props.get("content_kind"), Some(&Value::text("page")));
    let tree = tree_key(&view);
    let tree_node = shell
        .first_of_kind("ui.TreeView")
        .expect("the tree stands in the shell");
    assert_eq!(
        tree_node.props.get("name"),
        Some(&Value::text("Notebook sections"))
    );
    assert_eq!(
        view.list_len(&tree),
        Some(6),
        "the tree holds the notebook, its groups and its sections"
    );
    for i in 0..6 {
        let row = view.row(&tree, i).unwrap().cloned().expect("a row");
        let n = row.first_of_kind("ui.TreeViewNode").expect("a tree node");
        assert_eq!(
            n.props.get("navigates"),
            Some(&Value::Bool(false)),
            "a row shows its section beside the tree, and opens nothing of the window's own"
        );
    }
    let key = |view: &ViewInstance| {
        view.tree()
            .first_of_kind("ui.NavShell")
            .and_then(|s| s.props.get("content_key").cloned())
    };
    let before = key(&view);
    choose(&mut view, &node(&ada, "meetings"));
    let after = key(&view);
    assert_ne!(before, after, "a choice brings the content forward");
    choose(&mut view, &node(&ada, "meetings"));
    assert_ne!(
        after,
        key(&view),
        "choosing the section shown again brings it forward too, after Back"
    );
    assert_eq!(heading(&view), "Meetings");
}

/// Only sections hold writing: every section exists from the start, each takes notes, and a
/// group has nothing to write in or share.
#[test]
fn only_sections_take_notes() {
    let ada = notebook();
    assert_eq!(
        refs(&ada, "sections").len(),
        3,
        "every section exists from the start"
    );
    assert_eq!(refs(&ada, "nodes").len(), 6);
    for place in ["projects", "meetings", "journal"] {
        let _ = section(&ada, place);
    }
    let mut view = ada.view(APP);
    view.poll_patches().unwrap();
    choose(&mut view, &node(&ada, "journal"));
    let notes = input(&view, "Write something…").key;
    view.edit(&notes, &Value::text("Walked the dog.")).unwrap();
    assert_eq!(
        text(&ada, &section(&ada, "journal"), "notes"),
        "Walked the dog."
    );

    let work = node(&ada, "work");
    assert!(
        ada.host.runtime().read(&work, "notes").is_err(),
        "a group holds no notes"
    );
    let meta = ada.host.package(APP).unwrap().meta;
    let share = action_id(&meta, "share");
    let refused = ada.host.runtime().invoke_action(
        &person("ada"),
        (share.as_str(), vec![Value::resource(&work)]),
    );
    assert!(
        !matches!(refused, Ok(InvokeOutcome::Done(_))),
        "a group is not shared: {refused:?}"
    );
}
