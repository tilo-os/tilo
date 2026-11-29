//! The Graph Screens example (`examples/apps/graph-screens`): two screens that are places of one
//! window, reached alike by a press and by opening the window at the place; a piece of a screen
//! that is a view of its own; and a draft and its projects as resource state, created by an
//! undoable action.

use tilolang_runtime::{InvokeOutcome, Value, ViewInstance};

use crate::fixtures::{Replica, Workspace, action_id, nodes, person, texts};

const SOURCE: &str = include_str!("../../../../examples/apps/graph-screens/app.tl");
const IDS: &str = include_str!("../../../../examples/apps/graph-screens/app.ids");
const APP: &str = "so.tilo.example.graph-screens";

fn projects() -> Replica {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(SOURCE, IDS)]);
    ada.commit();
    ada
}

fn names(r: &Replica) -> Vec<String> {
    match r.read(&r.root(APP), "projects") {
        Value::List(items) => items
            .iter()
            .map(
                |item| match r.read(&crate::fixtures::target(item), "name") {
                    Value::Text(name) => name,
                    other => panic!("a project's name reads {other:?}"),
                },
            )
            .collect(),
        other => panic!("the projects read {other:?}"),
    }
}

fn draft(r: &Replica) -> Value {
    r.read(&r.root(APP), "draft")
}

fn window(r: &Replica) -> ViewInstance {
    let mut view = r.view(APP);
    view.poll_patches().unwrap();
    view
}

fn key_of(view: &ViewInstance, kind: &str, label: &str) -> String {
    nodes(view.tree())
        .into_iter()
        .find(|n| {
            n.kind == kind
                && [n.props.get("label"), n.props.get("placeholder")]
                    .contains(&Some(&Value::text(label)))
        })
        .unwrap_or_else(|| panic!("the window has the {kind} {label}: {:?}", texts(view)))
        .key
        .clone()
}

fn type_name(view: &mut ViewInstance, label: &str, name: &str) {
    let input = key_of(view, "ui.TextInput", label);
    view.edit(&input, &Value::text(name)).unwrap();
    view.poll_patches().unwrap();
}

fn shell_title(view: &ViewInstance) -> Option<Value> {
    view.tree()
        .first_of_kind("ui.NavShell")
        .and_then(|shell| shell.props.get("title").cloned())
}

fn on_about(view: &ViewInstance) -> bool {
    let about = shell_title(view) == Some(Value::text("About"));
    assert_eq!(
        about,
        texts(view).iter().any(|t| t.starts_with("A second screen")),
        "the title and the screen agree: {:?}",
        texts(view)
    );
    about
}

/// Create needs a name, makes a project of the draft, and clears the draft for the next one.
#[test]
fn creating_a_project_needs_a_name_and_clears_the_draft() {
    let ada = projects();
    let meta = ada.host.package(APP).unwrap().meta;
    let create = action_id(&meta, "create");
    let root = Value::resource(&ada.root(APP));
    let refused = ada
        .host
        .runtime()
        .invoke_action(&person("ada"), (create.as_str(), vec![root.clone()]));
    assert!(
        !matches!(refused, Ok(InvokeOutcome::Done(_))),
        "a project needs a name: {refused:?}"
    );
    let mut view = window(&ada);
    type_name(&mut view, "Project name", "  ");
    let refused = ada
        .host
        .runtime()
        .invoke_action(&person("ada"), (create.as_str(), vec![root.clone()]));
    assert!(
        !matches!(refused, Ok(InvokeOutcome::Done(_))),
        "nothing but space is no name: {refused:?}"
    );
    type_name(&mut view, "Project name", "Atlas");
    ada.call(APP, "create", vec![root]);
    assert_eq!(draft(&ada), Value::text(""), "the draft clears");
    assert_eq!(names(&ada), ["Atlas"]);
}

/// The window's field and its preview read the same draft, and Create makes a project of it,
/// undoably.
#[test]
fn the_screen_and_its_controls_share_one_resource() {
    let ada = projects();
    let mut view = window(&ada);
    type_name(&mut view, "Project name", "Atlas");
    let preview = texts(&view);
    assert!(
        preview.contains(&"Atlas".to_owned()),
        "the preview follows the draft: {preview:?}"
    );
    let create = key_of(&view, "ui.Button", "Create");
    view.press(&create).unwrap();
    view.poll_patches().unwrap();
    assert_eq!(names(&ada), ["Atlas"]);
    assert!(
        texts(&view).contains(&"Atlas".to_owned()),
        "the window lists the project made: {:?}",
        texts(&view)
    );
    assert!(ada.undo_last(), "creating a project is undoable");
    assert!(names(&ada).is_empty());
    assert_eq!(
        draft(&ada),
        Value::text("Atlas"),
        "undo gives the draft back"
    );
}

/// A piece of a screen that is a view of its own renders with the arguments it is called with,
/// and every screen of the window builds.
#[test]
fn screens_are_places_and_a_piece_is_a_view_of_its_own() {
    let ada = projects();
    let mut view = window(&ada);
    let summary = nodes(view.tree())
        .into_iter()
        .find(|n| {
            n.kind == "ui.Text" && n.props.get("value") == Some(&Value::text("A view of its own"))
        })
        .expect("the project summary renders its title")
        .clone();
    assert!(
        format!("{:?}", summary.props.get("role")).contains("heading"),
        "the summary's title is a heading: {:?}",
        summary.props.get("role")
    );
    for place in ["about", "main"] {
        assert!(
            view.show_place(place).unwrap(),
            "the window has the place {place}"
        );
        view.poll_patches().unwrap();
        assert_eq!(
            on_about(&view),
            place == "about",
            "the place {place} builds"
        );
    }
    assert!(
        !view.show_place("settings").unwrap(),
        "a place the window does not have is none"
    );
}

/// The About link and opening the window at its place take it to the same screen, and Back,
/// the shell's or the screen's own, returns.
#[test]
fn the_about_link_navigates_through_a_published_action() {
    let ada = projects();
    let mut view = window(&ada);
    assert!(!on_about(&view));
    let shell = view.tree().first_of_kind("ui.NavShell").unwrap().clone();
    assert_eq!(shell.props.get("can_go_back"), Some(&Value::Bool(false)));

    let open = key_of(&view, "ui.Button", "About this app");
    view.press(&open).unwrap();
    view.poll_patches().unwrap();
    assert!(on_about(&view), "the link shows About");
    let shell = view.tree().first_of_kind("ui.NavShell").unwrap().clone();
    assert_eq!(
        shell.props.get("can_go_back"),
        Some(&Value::Bool(true)),
        "the shell offers Back on About"
    );
    view.fire_with(&shell.key, "back", None).unwrap();
    view.poll_patches().unwrap();
    assert!(!on_about(&view), "the shell's Back returns to the projects");

    // An agent opens the window at the place, as the session does for a link to it.
    assert!(view.show_place("about").unwrap());
    view.poll_patches().unwrap();
    assert!(
        on_about(&view),
        "opening at the place shows About, as the link does"
    );
    let back = key_of(&view, "ui.Button", "Back");
    view.press(&back).unwrap();
    view.poll_patches().unwrap();
    assert!(!on_about(&view), "the screen's own Back returns too");
    assert!(
        !ada.undo_last(),
        "moving between screens changes nothing of the projects"
    );
}
