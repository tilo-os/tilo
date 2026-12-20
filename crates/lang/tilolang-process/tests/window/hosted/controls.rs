//! What a window's controls do, and where they stand: how a test finds a control without the
//! words the person's language gives it and without where the window's composition drew it.
//!
//! A control that runs an app action says which one — the document kind and the operation, in the
//! app's own ids — and one that edits a document's field says which field. The window's
//! composition moves the control between its bar, an empty state and a columns' header row and
//! the person's language renames it; neither changes what it does.

use super::packages::{package, package_of};
use super::{ShownControl, Window, find};

/// Reading a category from the catalogue keeps the built-in places beside it.
#[test]
fn the_store_can_browse_updates_and_installed_apps_on_first_open() {
    let _settled = ui::motion::testing::settled();
    let mut store = super::Session::open("so.tilo.store", "ada", Window::live);
    let root = format!(
        "tl:so.tilo.store:{}",
        super::root_id(&store, "so.tilo.store")
    );
    let item = serde_json::json!({
        "identity": "so.tilo.notes", "name": "Notes", "categories": ["Office"],
        "installed": "1.0.0", "available": "2.0.0", "updatable": true,
        "screenshots": [], "versions": [], "bot_triggers": [], "bot_apps": [], "bot_connectors": []
    });
    let args = serde_json::json!({"text": item.to_string()});
    store
        .invoke(None, None, &root, "absorb_text", args.as_object().unwrap())
        .unwrap();
    store.settle();
    assert!(store.says("Office"), "{:?}", store.a11y_labels());
    for label in ["Updates", "On this device"] {
        assert!(
            store.says(label),
            "missing {label}: {:?}",
            store.a11y_labels()
        );
        let place = store.view_control_starting(label);
        store.press_from_the_shell_role(label, ui::accesskit::Role::TreeItem);
        store.settle();
        assert!(store.chosen(&place), "the Store opened {label}");
        assert!(store.says("Notes"), "Notes is listed under {label}");
    }
}

/// A control of a window is invoked by what it does, at the API a tool or another app calls: the
/// identity the window publishes is the app's own action, so what a person presses and what a
/// caller names are one.
#[test]
fn a_new_note_is_invoked_at_the_api_by_what_its_control_does() {
    let _settled = ui::motion::testing::settled();
    let mut session = super::Session::live_notes();
    let new_note = session.identity_named("New note");
    assert!(
        session.titles().is_empty(),
        "the notebook starts with no note"
    );
    let answered = session.invoke_doing(&new_note, &serde_json::json!({}));
    super::assert_succeeded(&answered, "the API ran what the control does");
    assert_eq!(
        session.titles(),
        ["Untitled".to_owned()],
        "the note New note makes is in the notebook"
    );
}

/// An empty window's state offers the primary action and its bar keeps its own: the two are the
/// one control, so a caller that names what it does finds one — a button, where a press reaches
/// it, at the button's box and never the state's.
#[test]
fn an_empty_windows_state_and_bar_offer_the_primary_action_as_one_control() {
    let _settled = ui::motion::testing::settled();
    let mut session = super::Session::live_notes();
    let new_note = session.identity_doing("Notebook", "new_note");
    let shown: Vec<ShownControl> = session
        .controls()
        .into_iter()
        .filter(|control| control.doing.as_deref() == Some(new_note.as_str()))
        .collect();
    assert_eq!(
        shown.len(),
        1,
        "one control does new_note, wherever the window shows it: {shown:?}"
    );
    assert_eq!(shown[0].name, "New note");
    let (x, y) = (
        shown[0].at.0 + shown[0].at.2 / 2.0,
        shown[0].at.1 + shown[0].at.3 / 2.0,
    );
    session.window.click_at(x, y);
    session.settle();
    assert_eq!(
        session.titles(),
        ["Untitled".to_owned()],
        "the press reaches the action where the control stands"
    );
}

/// A control that takes an argument is invoked by what it does, with that argument: the Tasks
/// window's New task, run at the API as another app's call or an agent's reaches it, makes the
/// task it names.
#[test]
fn a_new_task_is_invoked_at_the_api_by_what_its_control_does_and_its_argument() {
    let _settled = ui::motion::testing::settled();
    let mut session = super::Session::live_tasks();
    let new_task = session.identity_named("New task");
    let answered = session.invoke_doing(
        &new_task,
        &serde_json::json!({ "title": "Water the plants" }),
    );
    super::assert_succeeded(&answered, "the API ran what the control does");
    assert!(
        super::task_in_workspace(&session, "Water the plants", false),
        "the task named by the argument is in the document"
    );
}

/// A row's controls name the row they belong to: the second task's Complete, invoked at the API by
/// what it does, completes that task alone, and the first is left as it was.
#[test]
fn a_tasks_complete_completes_the_task_its_row_names() {
    let _settled = ui::motion::testing::settled();
    let mut session = super::Session::live_tasks();
    let new_task = session.identity_named("New task");
    for title in ["Water the plants", "Call the plumber"] {
        let answered = session.invoke_doing(
            &new_task,
            &serde_json::json!({ "title": title, "due": today() }),
        );
        super::assert_succeeded(&answered, &format!("the API made {title:?}"));
    }
    // The second row's menu, opened where the row stands.
    session.window.show_context_menu("Call the plumber");
    session.settle();
    let complete = session.identity_named("Complete");
    let answered = session.invoke_doing(&complete, &serde_json::json!({}));
    super::assert_succeeded(&answered, "the API ran what the row's Complete does");
    assert!(
        super::task_in_workspace(&session, "Call the plumber", true),
        "the second task is done: {:?}",
        session.titles()
    );
    assert!(
        super::task_in_workspace(&session, "Water the plants", false),
        "the task nobody named is still to do"
    );
}

/// Today's own command acts on another app's documents, which Today's window publishes no resource
/// of: the identity its control publishes resolves at Today's api all the same, and the cleanup
/// runs.
#[test]
fn todays_cleanup_runs_at_the_api_by_what_its_control_does() {
    let _settled = ui::motion::testing::settled();
    let mut session = super::Session::today(super::Window::live);
    let cleanup = session.identity_named("Morning cleanup");
    // The two places its command acts on, as the window's own cards name them.
    let list = card_document(&mut session, "Today");
    let notebook = card_document(&mut session, "Pinned");
    let answered = session.invoke_doing(
        &cleanup,
        &serde_json::json!({ "list": list, "nb": notebook }),
    );
    super::assert_succeeded(&answered, "the API ran what the control does");
}

/// Today's date, as the window's own clock reads it: a task due by then stands in the day's list.
fn today() -> String {
    ui::clock::today().to_string()
}

/// The document the card `title` on a window shows, as an argument names a resource: the place of
/// another app's the card stands for, by the id and type the window publishes it with.
fn card_document(session: &mut super::Session, title: &str) -> serde_json::Value {
    fn walk(node: &tilo_app_window::UiNode, title: &str, found: &mut Option<serde_json::Value>) {
        if found.is_none()
            && node.kind == tilo_app_window::adapter::kind("Card")
            && node.props.get("title") == Some(&tilo_app_window::Value::text(title))
            && let Some(tilo_app_window::Value::Ref(record)) = node.props.get("item")
        {
            // The catalogue's reference to it, as any caller of the app's api gives a document.
            let (app, ty) = record
                .ty
                .split_once('#')
                .unwrap_or((record.ty.as_str(), ""));
            *found = Some(serde_json::json!({
                "app": app,
                "kind": format!("tl.{app}.{ty}"),
                "id": record.id,
                "label": title,
            }));
        }
        for child in &node.children {
            walk(child, title, found);
        }
    }
    let view = session.hosted().view().expect("the window is connected");
    let root = view.root_tree().expect("the window's view");
    let mut found = None;
    walk(&root, title, &mut found);
    found.unwrap_or_else(|| panic!("the window shows no card called {title:?}"))
}

/// A box bound only to a field runs no action of its own and still says what it edits, as the
/// field's own entry does: the one document, by the id the app publishes it under, and the field,
/// in a box a view places itself and in a list row's leading column. A caller that names it so
/// marks the field, where a press and a screen reader's activation do.
#[test]
fn a_field_bound_checkbox_says_which_field_it_edits_and_marks_it_by_that_identity() {
    let _settled = ui::motion::testing::settled();
    let mut session = super::Session::open(super::FIELDBOX, "ada", super::Window::live);
    assert_eq!(
        session.field_value("done"),
        Some(tilo_app_window::Value::Bool(false)),
        "the page starts with the box unmarked"
    );
    let shown = session.controls();
    let editing = |id: &str| {
        shown
            .iter()
            .filter_map(|control| ui::tilo_actions::ActionAddress::parse(control.doing.as_ref()?))
            .find(|address| address.action == id)
            .unwrap_or_else(|| panic!("the window shows no control that edits {id}: {shown:?}"))
    };
    let done = editing(&session.field_id("done"));
    assert_eq!(
        session.identity_named("Done"),
        done.encode(),
        "the box is listed, by what it edits"
    );
    let titled = editing(&session.field_id("title"));
    assert_eq!(
        done.resource, titled.resource,
        "the box names the document the field's own entry names, the same way"
    );
    let published = format!("tl:{}:", session.app);
    // Named as an action on the document is: by the id the app publishes the document under.
    let named =
        |address: &ui::tilo_actions::ActionAddress| address.resource.starts_with(&published);
    assert!(named(&done), "{done:?}");
    assert!(
        session
            .window
            .app()
            .press_window_control(&done.encode(), ui::window_targets::TargetAction::Activate),
        "the window presses the control the identity names"
    );
    session.settle();
    assert_eq!(
        session.field_value("done"),
        Some(tilo_app_window::Value::Bool(true)),
        "the press marked the field the box edits"
    );
    let answered = session.invoke_doing(&done.encode(), &serde_json::json!({}));
    super::assert_succeeded(&answered, "the API ran the edit the box names");
    assert_eq!(
        session.field_value("done"),
        Some(tilo_app_window::Value::Bool(false)),
        "and its press marked the field the other way"
    );

    // A task's row holds a box bound to a field of its own, with no action either.
    let add = session.identity_doing("Page", "add");
    let answered = session.invoke_doing(&add, &serde_json::json!({ "title": "Water the plants" }));
    super::assert_succeeded(&answered, "the API added a task");
    let boxed = session
        .controls()
        .into_iter()
        .find(|control| control.name == "Mark Water the plants done")
        .expect("the row shows its box");
    let boxed = boxed
        .doing
        .expect("the row's box says which field it edits");
    let address = ui::tilo_actions::ActionAddress::parse(&boxed)
        .unwrap_or_else(|| panic!("{boxed} names a document and a field"));
    assert_eq!(address.action, session.field_id("checked"));
    assert!(named(&address), "{address:?}");
    assert!(
        session
            .window
            .app()
            .press_window_control(&boxed, ui::window_targets::TargetAction::Activate),
        "the window presses the row's box by what it edits"
    );
    session.settle();
    assert_eq!(
        session.field_value("checked"),
        Some(tilo_app_window::Value::Bool(true)),
        "the press marked the task's field"
    );
}

/// What the person may do in the app, as their device says it and says again when it changes: a
/// viewer's window offers no change as if they could make it, and the instance refuses one before
/// it reaches the workspace.
mod access {
    use collaboration::RouteSpec;
    use tilo_action_policy::MemberAccess;
    use tilo_action_policy::Role;
    use tilo_action_policy::WorkspacePolicy;
    use tilolang_process::hosted::Spec;

    use std::rc::Rc;
    use tilolang_process::testing::Bus;

    use super::super::{Session, TASKS, Window, find, task_in_workspace};

    /// Ada's access in `workspace`, whose owner is Bob, as `role`.
    fn ada_as(workspace: &str, role: Role) -> MemberAccess {
        let mut policy = WorkspacePolicy::new(workspace, "bob");
        policy.members.insert("ada".to_owned(), role.into());
        MemberAccess::person(policy, "ada")
    }

    /// Ada at a Tasks window of Bob's workspace, as `role`, and the bus her device answers on.
    fn tasks_as(role: Role) -> (Session, RouteSpec, Rc<Bus>) {
        let route = RouteSpec::app(TASKS, uuid::Uuid::new_v4());
        let workspace = route.cluster_id.to_string();
        let bus = Rc::new(Bus::default());
        bus.grants_changed(&route, "ada", ada_as(&workspace, role));
        let spec = Spec::new(TASKS, workspace, 1, "ada").in_language("en-US");
        let mut session = Session::on_bus_window(&bus, &route, spec, Window::in_harness);
        session.settle();
        (session, route, bus)
    }

    /// The window bar's New task button, as the window draws it.
    fn new_task_button(session: &mut Session) -> tilo_app_window::UiNode {
        let view = session.hosted().view().expect("the window is connected");
        let tree = view.root_tree().expect("the window has a tree");
        find(&tree, &|node| {
            node.kind == "ui.Button"
                && node.props.get("label") == Some(&tilo_app_window::Value::text("New task"))
        })
        .expect("the bar holds New task")
        .clone()
    }

    /// Ada views Bob's workspace: New task stands disabled and says why. Bob makes her an editor
    /// while her window is open: New task is offered at once, and it makes the task.
    #[test]
    fn a_viewer_is_offered_no_change_and_one_made_an_editor_is_while_the_window_is_open() {
        let _settled = ui::motion::testing::settled();
        let (mut session, route, bus) = tasks_as(Role::Viewer);
        let workspace = route.cluster_id.to_string();
        let button = new_task_button(&mut session);
        assert_eq!(
            button.props.get("enabled"),
            Some(&tilo_app_window::Value::Bool(false)),
            "a viewer's New task is disabled: {button:?}"
        );
        assert_eq!(
            button.props.get("description"),
            Some(&tilo_app_window::Value::text(
                "You don't have permission to make this change here. Ask a workspace owner for \
                 access."
            )),
            "and it says why, and who can allow it"
        );
        // Called through the API anyway, a viewer's change is refused where the call is admitted,
        // on the device (`tilo-app-host`'s
        // `a_held_record_is_admitted_by_its_workspace_whatever_its_verdict_said`).
        let new_task = session.identity_doing("Tasks", "new_task");

        // Bob makes Ada an editor; her device says so to the window already open.
        bus.grants_changed(&route, "ada", ada_as(&workspace, Role::Editor));
        session.settle();
        let button = new_task_button(&mut session);
        assert_ne!(
            button.props.get("enabled"),
            Some(&tilo_app_window::Value::Bool(false)),
            "an editor's New task is offered in the window already open: {button:?}"
        );
        let answered = session.invoke_doing(
            &new_task,
            &serde_json::json!({ "title": "Water the plants" }),
        );
        crate::hosted::assert_succeeded(&answered, "an editor's change runs");
        assert!(task_in_workspace(&session, "Water the plants", false));
    }

    /// Ada edits Bob's workspace, but Bob keeps its tasks from her changes: New task is hers, as
    /// the app is. Bob makes a task while her window is open, a record her device was never asked
    /// about: it takes the answer of the node above it, so Complete in its menu stands disabled
    /// in her window and says why rather than taking the app's answer, and pressed anyway it
    /// marks nothing.
    #[test]
    fn a_task_made_under_a_node_kept_from_its_person_refuses_its_commands_and_says_why() {
        use tilo_action_policy::{Answer, Grant, Grantee};
        use tilo_action_types::KindSet;
        let _settled = ui::motion::testing::settled();
        let route = RouteSpec::app(TASKS, uuid::Uuid::new_v4());
        let workspace = route.cluster_id.to_string();
        let mut policy = WorkspacePolicy::new(&workspace, "bob");
        policy.members.insert("ada".to_owned(), Role::Editor.into());
        let tasks = policy.node().app(TASKS).kind(format!("tl.{TASKS}.Task"));
        policy.grants.push(Grant::new(
            "keep-tasks",
            Grantee::person("ada"),
            tasks,
            KindSet::UNDOABLE,
            Answer::Deny,
            Grantee::person("bob"),
        ));
        let bus = Rc::new(Bus::default());
        bus.grants_changed(&route, "ada", MemberAccess::person(policy.clone(), "ada"));
        bus.grants_changed(&route, "bob", MemberAccess::person(policy, "bob"));
        let spec = Spec::new(TASKS, workspace.clone(), 1, "ada").in_language("en-US");
        let mut ada = Session::on_bus_window(&bus, &route, spec, Window::live);
        let button = new_task_button(&mut ada);
        assert_ne!(
            button.props.get("enabled"),
            Some(&tilo_app_window::Value::Bool(false)),
            "New task is Ada's, as the app is: {button:?}"
        );

        // Bob makes a task while Ada's window is open.
        let spec = Spec::new(TASKS, workspace, 2, "bob").in_language("en-US");
        let mut bob = Session::on_bus_window(&bus, &route, spec, Window::in_harness);
        let new_task = bob.identity_doing("Tasks", "new_task");
        let answered = bob.invoke_as(
            &ui::tilo_actions::MemberId::person("bob").into(),
            &new_task,
            &serde_json::json!({ "title": "Water the plants" }),
        );
        crate::hosted::assert_succeeded(&answered, "Bob makes the task");
        bob.settle();
        ada.settle();
        // A task with no day is the inbox's.
        ada.window.press_named("Inbox");
        ada.settle();
        assert!(
            super::super::menus::row_menu(&mut ada, "Water the plants")
                .contains(&"Complete".to_owned()),
            "the task's menu names Complete"
        );
        let (_, shown) = ada
            .window
            .menu_item("Complete")
            .expect("Complete in the task's menu");
        assert!(
            shown.is_disabled(),
            "Complete of a task under the node kept from Ada is refused: {shown:?}"
        );
        assert!(
            shown
                .description()
                .is_some_and(|why| !why.trim().is_empty()),
            "and it says why: {shown:?}"
        );
        let rect = shown.bounds().expect("the command is laid out");
        ada.window.click_at(
            f64::midpoint(rect.x0, rect.x1),
            f64::midpoint(rect.y0, rect.y1),
        );
        ada.settle();
        assert!(
            !task_in_workspace(&ada, "Water the plants", true),
            "pressed anyway, it marks nothing"
        );
        assert!(task_in_workspace(&ada, "Water the plants", false));
    }
}

impl super::Session {
    /// What every control the window's view answers itself says it is, in order: its node's key
    /// after [`tilo_app_window::adapter::VIEW_CONTROL`], the same in every language and build.
    fn view_controls(&mut self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .controls()
            .into_iter()
            .filter_map(|control| {
                let doing = control.doing?;
                let (said, key) = doing.split_once('\u{1f}')?;
                (said == tilo_app_window::adapter::VIEW_CONTROL).then(|| key.to_owned())
            })
            .collect();
        keys.sort();
        keys.dedup();
        keys
    }

    /// Press the control `identity` names, as `tilo-control`'s `click_named` does: the live
    /// window finds it by what it is and activates it as assistive technology does.
    fn press_identity(&mut self, identity: &str) {
        static PRESS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let Window::Live(app) = &mut self.window else {
            panic!("a press by identity is the live window's");
        };
        let press = PRESS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        assert!(
            app.press_window_control_pressed(
                identity,
                ui::window_targets::TargetAction::Activate,
                Some(press),
            ),
            "the window shows a control {identity:?}"
        );
        self.settle();
    }
}

/// Every control a tilolang window's view answers itself — a button whose press is the view's
/// own, a field bound to the view's state — says it is its node's key: the id the app's ids give
/// its view, with where in the view it is called. A person's language and a build of the window
/// again leave every key as it was, so a walk or an agent that names a control so reaches it
/// whatever the window says.
#[test]
fn a_views_own_controls_say_their_keys_through_a_language_and_a_rebuild() {
    let _settled = ui::motion::testing::settled();
    let mut english =
        super::Session::opened_in_language(super::TASKS, "ada", "en-US", Window::live);
    english.settle();
    let keys = english.view_controls();
    assert!(!keys.is_empty(), "the view's own controls say their keys");
    let declared: Vec<String> = package(package_of(super::TASKS))
        .meta
        .views
        .iter()
        .flat_map(|view| {
            std::iter::once(view.id.clone()).chain(view.anchors.iter().map(|a| a.id.clone()))
        })
        .collect();
    assert!(
        keys.iter().any(|key| {
            let head = key.split(['.', '~', '/']).next().unwrap_or_default();
            declared.iter().any(|id| id == head)
        }),
        "the keys start with the ids the app's ids give its views: {keys:?}, {declared:?}"
    );

    // The person reads the window in German: each control keeps its key where it stands.
    let german = tilolang_process::Locale {
        formats: english.host.formats().get(),
        language: "de-DE".to_owned(),
        zone: None,
    };
    assert!(
        english.host.set_locale(&german),
        "another language is a change"
    );
    english.settle();
    assert!(
        english
            .shown()
            .iter()
            .any(|word| word.starts_with("Neue Aufgabe")),
        "the window reads German"
    );
    assert_eq!(
        english.view_controls(),
        keys,
        "and its controls keep their keys"
    );

    // A window built again, in German from the start: the same controls, by the same keys.
    let mut rebuilt =
        super::Session::opened_in_language(super::TASKS, "ada", "de-DE", Window::live);
    rebuilt.settle();
    assert_eq!(rebuilt.view_controls(), keys);
}

/// Two rows' controls say apart what they are, and a press by the second row's identity reaches
/// that row's control alone, though both rows draw it at the same place in the view and say the
/// same words around their titles.
#[test]
fn each_rows_control_is_named_and_pressed_apart() {
    let _settled = ui::motion::testing::settled();
    let mut session = super::Session::live_tasks();
    let new_task = session.identity_named("New task");
    for title in ["Water the plants", "Call the plumber"] {
        let answered = session.invoke_doing(
            &new_task,
            &serde_json::json!({ "title": title, "due": today() }),
        );
        super::assert_succeeded(&answered, &format!("the API made {title:?}"));
    }
    let water = session.identity_named("Mark Water the plants done");
    let plumber = session.identity_named("Mark Call the plumber done");
    assert_ne!(water, plumber, "each row's control is its own");

    session.press_identity(&plumber);
    assert!(
        super::task_in_workspace(&session, "Call the plumber", true),
        "the press by the second row's identity marked its task done"
    );
    assert!(
        super::task_in_workspace(&session, "Water the plants", false),
        "and the first row's task is left as it was"
    );
}

impl super::Session {
    /// What the control whose name starts with `words` says it does, among the controls the
    /// window's view answers itself and their parts ([`tilo_app_window::adapter::VIEW_CONTROL`]).
    fn view_control_starting(&mut self, words: &str) -> String {
        let controls = self.controls();
        controls
            .iter()
            .filter(|control| control.name.starts_with(words))
            .find_map(|control| {
                control
                    .doing
                    .clone()
                    .filter(|doing| doing.starts_with(tilo_app_window::adapter::VIEW_CONTROL))
            })
            .unwrap_or_else(|| {
                panic!(
                    "no control the view answers itself starts with {words:?}: {:?}",
                    controls
                        .iter()
                        .map(|control| (&control.name, &control.doing))
                        .collect::<Vec<_>>()
                )
            })
    }

    /// What the control whose name starts with `words` says it does, whatever it does.
    fn identity_starting(&mut self, words: &str) -> String {
        let controls = self.controls();
        controls
            .iter()
            .filter(|control| control.name.starts_with(words))
            .find_map(|control| control.doing.clone())
            .unwrap_or_else(|| {
                panic!(
                    "no control that says what it does starts with {words:?}: {:?}",
                    controls
                        .iter()
                        .map(|control| (&control.name, &control.doing))
                        .collect::<Vec<_>>()
                )
            })
    }

    /// Whether the control `identity` names shows itself the chosen one.
    fn chosen(&mut self, identity: &str) -> bool {
        let Window::Live(app) = &mut self.window else {
            panic!("what is chosen is read off the live window");
        };
        app.window_controls()
            .iter()
            .any(|control| control.identity.as_deref() == Some(identity) && control.selected)
    }

    /// Whether the window shows a control `identity` names now.
    fn shows_identity(&mut self, identity: &str) -> bool {
        self.controls()
            .iter()
            .any(|control| control.doing.as_deref() == Some(identity))
    }

    /// Open the menu of the control `identity` names, as a right click or the Menu key does.
    fn open_menu_of(&mut self, identity: &str) {
        let Window::Live(app) = &mut self.window else {
            panic!("a menu opens on the live window");
        };
        assert!(
            app.press_window_control(identity, ui::window_targets::TargetAction::ShowContextMenu),
            "the window opens the menu of {identity:?}"
        );
        self.settle();
    }
}

/// The parts of a control that its owner draws — a place in the sidebar, a command in a row's
/// menu, a row of a list — each say a key of their own, read in one language and pressed in
/// another: the place is chosen, the row opened and the command run by its key alone.
#[test]
fn a_sidebar_place_a_menu_command_and_a_row_are_pressed_by_their_keys_in_another_language() {
    let _settled = ui::motion::testing::settled();
    let mut session = super::Session::live_tasks();
    let new_task = session.identity_named("New task");
    for title in ["Water the plants", "Call the plumber"] {
        let answered = session.invoke_doing(
            &new_task,
            &serde_json::json!({ "title": title, "due": today() }),
        );
        super::assert_succeeded(&answered, &format!("the API made {title:?}"));
    }
    session.settle();

    // Read in English: the place, each row, and the command in the first row's menu.
    let upcoming = session.view_control_starting("Upcoming");
    let water = session.view_control_starting("Water the plants");
    let plumber = session.view_control_starting("Call the plumber");
    assert_ne!(water, plumber, "each row says a key of its own");
    session.open_menu_of(&water);
    let complete = session.identity_starting("Complete");
    // The command the view answers itself says what it does too, as every command of the menu.
    let open_as_page = session.identity_starting("Open as page");
    assert_ne!(open_as_page, complete);
    assert!(
        !session.chosen(&upcoming),
        "the window opens on another place"
    );

    // The person reads the window in German now.
    let german = tilolang_process::Locale {
        formats: session.host.formats().get(),
        language: "de-DE".to_owned(),
        zone: None,
    };
    assert!(
        session.host.set_locale(&german),
        "another language is a change"
    );
    session.settle();
    assert!(
        session
            .shown()
            .iter()
            .any(|word| word.starts_with("Neue Aufgabe")),
        "the window reads German"
    );

    // The command, by the key it said in English: it completes the row's task.
    if !session.shows_identity(&complete) {
        session.open_menu_of(&water);
    }
    session.press_identity(&complete);
    assert!(
        super::task_in_workspace(&session, "Water the plants", true),
        "the command its key names completed the task"
    );

    // The row, by its key: it opens, and stands chosen.
    session.press_identity(&plumber);
    assert!(session.chosen(&plumber), "the pressed row is the open one");

    // The place, by its key: it is chosen.
    session.press_identity(&upcoming);
    assert!(
        session.chosen(&upcoming),
        "the pressed place is the chosen one"
    );
}

/// The commands of a card's menu that run one action with another argument — Move to “To do”,
/// Move to “Done” — say apart what they do by that argument, and say the same after the window is
/// opened again on the same workspace: what tells them apart is the status each moves to, never
/// something of the session's. The card's menu opens by a right-click first, and by the card's
/// identity after the restart.
#[test]
fn commands_of_one_action_say_apart_their_arguments_and_keep_them_after_a_restart() {
    let _settled = ui::motion::testing::settled();
    let storage = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("hosted-command-keys");
    let _ = std::fs::remove_dir_all(&storage);
    // The board's card offers its moves in its own menu. A person opens it where the card is
    // drawn; a screen reader, an agent or a walk opens it by what the card says it is.
    let moves = |session: &mut super::Session| {
        if let Window::Live(_) = &session.window {
            let board = session.identity_starting("Board");
            session.press_identity(&board);
            let card = session.identity_starting("Water the plants");
            session.open_menu_of(&card);
        } else {
            let board = session
                .window
                .node_named("Board")
                .expect("the window offers its board")
                .0;
            session
                .window
                .a11y_action(board, &ui::a11y::Action::Activate);
            session.settle();
            let Window::Harness(driver) = &mut session.window else {
                panic!("the card is found where the driver draws it");
            };
            let card = driver
                .inspection()
                .root
                .nodes()
                .iter()
                .find(|node| {
                    node.widget == "ListRow"
                        && node
                            .semantics
                            .as_ref()
                            .is_some_and(|access| access.answers_to("Water the plants"))
                })
                .map(|node| node.rect)
                .expect("the board shows the card");
            session
                .window
                .right_click_at(card[0] + card[2] / 2.0, card[1] + card[3] / 2.0);
            session.settle();
        }
        (
            session.identity_starting("Move to “To do”"),
            session.identity_starting("Move to “Done”"),
        )
    };
    let first = {
        let mut session =
            super::Session::in_store(super::TASKS, "ada", &storage, Window::in_harness);
        session.settle();
        let new_task = session.identity_named("New task");
        let answered = session.invoke_doing(
            &new_task,
            &serde_json::json!({ "title": "Water the plants", "due": today() }),
        );
        super::assert_succeeded(&answered, "the API made the task");
        session.settle();
        moves(&mut session)
    };
    let (todo, done) = &first;
    assert_ne!(todo, done, "each command says what it moves the task to");
    for said in [todo, done] {
        assert!(
            said.ends_with("\u{1f}set_status"),
            "each still ends at the action it runs: {said:?}"
        );
    }
    let mut again = super::Session::in_store(super::TASKS, "ada", &storage, Window::live);
    again.settle();
    assert_eq!(
        moves(&mut again),
        first,
        "and says the same after a restart"
    );
}
