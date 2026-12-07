//! One undo, as the platform's history verb (`collab_types::history::verbs`): `undo(v)`
//! on a step, which the tilolang host running the instance applies to the workspace's store.

use serde_json::{Value as Json, json};

use super::{Session, json_map};

const TASKS: &str = "so.tilo.tasks";
const TERMINAL: &str = "so.tilo.terminal";

fn tasks_setup() -> (Session, String, String, String) {
    let mut window = Session::tasks();
    let root = root(&mut window);
    let add = action(&window, &root, "new_task");
    let record = tilolang_tilo::naming::package_resource_id(TASKS);
    (window, root, add, record)
}

fn add_task(window: &mut Session, root: &str, add: &str, title: &str) {
    window
        .invoke(None, None, root, add, &json_map(json!({ "title": title })))
        .unwrap();
}

fn verb(session: &mut Session, record: &str, name: &str, args: Json) -> Json {
    session
        .invoke(None, None, record, name, &json_map(args))
        .unwrap_or_else(|why| panic!("{name} answers: {why:?}"))
        .value
        .unwrap_or(Json::Null)
}

/// The titles of the tasks in the root, in order.
fn titles(session: &mut Session) -> Vec<String> {
    use tilolang_tilo::runtime::Value;
    session.settle();
    let host = session.instance_host();
    let root = host.root_of(TASKS).expect("the tasks root");
    let Ok(Value::List(items)) = host.runtime().read(&root, "items") else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            Value::Ref(item) => match host.runtime().read(&item.target, "title") {
                Ok(Value::Text(title)) => Some(title),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The task titled `title`, as the workspace's store holds it.
fn task(session: &Session, title: &str) -> tilolang_tilo::runtime::value::ResourceRef {
    use tilolang_tilo::runtime::Value;
    let host = session.instance_host();
    let root = host.root_of(TASKS).expect("the tasks root");
    let Ok(Value::List(items)) = host.runtime().read(&root, "items") else {
        panic!("the workspace lists its tasks");
    };
    items
        .into_iter()
        .find_map(|item| match item {
            Value::Ref(item)
                if matches!(
                    host.runtime().read(&item.target, "title"),
                    Ok(Value::Text(said)) if said == title
                ) =>
            {
                Some((*item.target).clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the task naming {title}"))
}

/// The invocation of the person's own step whose arguments name `title`.
fn persons_step(session: &Session, title: &str) -> String {
    use tilolang_tilo::runtime::store::Store as _;
    session
        .instance_host()
        .store()
        .versions(&task(session, title))
        .expect("the task's history")
        .into_iter()
        .rev()
        .find(|version| {
            version.gesture.is_some()
                && version.who.as_ref().is_some_and(|who| {
                    let who = format!("{who:?}");
                    who.contains("ada") && !who.contains("helper")
                })
        })
        .and_then(|version| version.gesture)
        .unwrap_or_else(|| panic!("the person's own step naming {title}"))
}

/// The root the window shows (`tl:<app>:<id>`), once published.
fn root(session: &mut Session) -> String {
    session.settle();
    session
        .instance()
        .published()
        .iter()
        .find(|d| {
            d.address.resource.starts_with(&format!("tl:{TASKS}:")) && d.action_label == "New task"
        })
        .map(|d| d.address.resource.clone())
        .expect("the root is published")
}

/// The id of the action named `name` published on `resource`.
fn action(session: &Session, resource: &str, name: &str) -> String {
    session
        .instance()
        .published()
        .iter()
        .find(|d| d.address.resource == resource && d.address.action == name)
        .map_or_else(
            || panic!("{resource} publishes no `{name}`"),
            |d| d.address.action.clone(),
        )
}

fn history(session: &mut Session, record: &str) -> Vec<Json> {
    verb(session, record, "history", json!({}))["versions"]
        .as_array()
        .expect("the history lists versions")
        .clone()
}

fn differing(session: &mut Session, record: &str, from: &str) -> Vec<String> {
    let compared = verb(session, record, "diff", json!({ "from": from }));
    compared["items"]
        .as_array()
        .unwrap_or_else(|| panic!("a diff lists what differs: {compared}"))
        .iter()
        .map(|item| item["item"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The person adds a task and takes back exactly that step with `undo(v)`, as a view names it.
#[test]
fn undo_named_from_a_view_takes_back_that_step() {
    let (mut window, root, add, record) = tasks_setup();
    add_task(&mut window, &root, &add, "Call the landlord");
    assert_eq!(titles(&mut window), ["Call the landlord"]);

    let person = persons_step(&window, "Call the landlord");
    verb(&mut window, &record, "undo", json!({ "step": person }));
    assert_eq!(
        titles(&mut window),
        Vec::<String>::new(),
        "`undo(v)` takes back exactly the step the history named"
    );
}

/// The person names the version their tasks stand at, adds another task, and goes back to it:
/// by its name, and by a review of what differs. Each restore brings the tasks back as they
/// stood and the person's undo brings the added task back with it.
#[test]
fn a_person_restores_a_named_version_and_undoes_the_restore() {
    let (mut window, root, add, record) = tasks_setup();
    add_task(&mut window, &root, &add, "Call the landlord");
    verb(
        &mut window,
        &record,
        "checkpoint",
        json!({ "name": "Before the move" }),
    );
    add_task(&mut window, &root, &add, "Pack the boxes");
    assert_eq!(titles(&mut window), ["Call the landlord", "Pack the boxes"]);

    verb(
        &mut window,
        &record,
        "restore",
        json!({ "version": "Before the move" }),
    );
    assert_eq!(titles(&mut window), ["Call the landlord"]);
    verb(&mut window, &record, "undo", json!({ "steps": 1 }));
    assert_eq!(
        titles(&mut window),
        ["Call the landlord", "Pack the boxes"],
        "the undo brings the task the restore took back"
    );

    let checkpoint = history(&mut window, &record)
        .into_iter()
        .find(|version| version["action"] == "checkpoint")
        .expect("history lists the checkpoint")["change"]
        .as_str()
        .expect("the checkpoint names its change")
        .to_owned();
    let packing =
        tilolang_tilo::naming::resource_id(TASKS, &task(&window, "Pack the boxes").id_string());
    let review = verb(
        &mut window,
        &record,
        "review-restore",
        json!({ "version": checkpoint, "paths": [packing] }),
    );
    verb(
        &mut window,
        &record,
        "restore-reviewed",
        json!({ "review": review["review"] }),
    );
    assert_eq!(titles(&mut window), ["Call the landlord"]);
    verb(&mut window, &record, "undo", json!({ "steps": 1 }));
    assert_eq!(titles(&mut window), ["Call the landlord", "Pack the boxes"]);
}

/// The person names the version their tasks stand at, adds another task, and goes back to the
/// named version through the system's history verbs: history lists the checkpoint, a review says
/// what differs and goes stale when the tasks change, the restore brings the tasks back as they
/// stood, and their undo takes the restore back.
#[test]
fn a_checkpoint_is_restored_after_a_review_and_undo_takes_the_restore_back() {
    let (mut window, root, add, record) = tasks_setup();
    add_task(&mut window, &root, &add, "Call the landlord");
    verb(
        &mut window,
        &record,
        "checkpoint",
        json!({ "name": "Before the move" }),
    );
    add_task(&mut window, &root, &add, "Pack the boxes");
    assert_eq!(titles(&mut window), ["Call the landlord", "Pack the boxes"]);

    let versions = history(&mut window, &record);
    let checkpoint = versions
        .iter()
        .find(|version| version["action"] == "checkpoint")
        .unwrap_or_else(|| panic!("history lists the checkpoint: {versions:#?}"));
    assert_eq!(checkpoint["named"], "Before the move");
    let said = checkpoint["sentence"].as_str().unwrap_or_default();
    assert!(
        said.contains("Before the move"),
        "history says the checkpoint's name: {said}"
    );
    let change = checkpoint["change"].as_str().unwrap().to_owned();

    let packing =
        tilolang_tilo::naming::resource_id(TASKS, &task(&window, "Pack the boxes").id_string());
    let review = |window: &mut Session| {
        verb(
            window,
            &record,
            "review-restore",
            json!({ "version": change, "paths": [packing] }),
        )
    };
    let stale = review(&mut window);
    assert_eq!(stale["items"], json!([{ "item": packing }]));
    add_task(&mut window, &root, &add, "Book the van");
    let refused = window
        .invoke(
            None,
            None,
            &record,
            "restore-reviewed",
            &json_map(json!({ "review": stale["review"] })),
        )
        .unwrap_err();
    assert!(refused.contains("review it again"), "{refused}");
    assert_eq!(
        titles(&mut window),
        ["Call the landlord", "Pack the boxes", "Book the van"],
        "a stale review restores nothing"
    );
    let fresh = review(&mut window);
    verb(
        &mut window,
        &record,
        "restore-reviewed",
        json!({ "review": fresh["review"] }),
    );
    assert_eq!(
        titles(&mut window),
        ["Call the landlord", "Book the van"],
        "the reviewed task alone goes back"
    );

    verb(
        &mut window,
        &record,
        "restore",
        json!({ "version": "Before the move" }),
    );
    assert_eq!(titles(&mut window), ["Call the landlord"]);
    assert!(
        history(&mut window, &record)
            .iter()
            .any(|version| version["action"] == "restore"),
        "history lists the restore as a step"
    );

    verb(&mut window, &record, "undo", json!({ "steps": 1 }));
    assert_eq!(titles(&mut window), ["Call the landlord", "Book the van"]);
}

/// A Tasks window's history: the person names the version the tasks stand at, adds a task, and
/// asks what differs from it (the added task, and nothing once they go back), then restores it.
#[test]
fn a_tasks_window_says_what_differs_from_its_checkpoint_and_goes_back_to_it() {
    let (mut window, root, add, record) = tasks_setup();
    add_task(&mut window, &root, &add, "Call the landlord");
    verb(
        &mut window,
        &record,
        "checkpoint",
        json!({ "name": "Before the move" }),
    );
    add_task(&mut window, &root, &add, "Pack the boxes");
    let packing =
        tilolang_tilo::naming::resource_id(TASKS, &task(&window, "Pack the boxes").id_string());
    let differs = differing(&mut window, &record, "Before the move");
    assert!(
        differs.contains(&packing),
        "the task added since differs: {differs:?}"
    );
    verb(
        &mut window,
        &record,
        "restore",
        json!({ "version": "Before the move" }),
    );
    assert_eq!(titles(&mut window), ["Call the landlord"]);
    assert!(
        !differing(&mut window, &record, "Before the move").contains(&packing),
        "once restored, the task added since differs no more"
    );
}

/// Where a Terminal window's session runs, as the window keeps it.
fn terminal_target(session: &Session) -> String {
    use tilolang_tilo::runtime::Value;
    let host = session.instance_host();
    let root = host.root_of(TERMINAL).expect("the window's session");
    match host.runtime().read(&root, "target") {
        Ok(Value::Text(target)) => target,
        other => panic!("the session's target reads {other:?}"),
    }
}

/// A Terminal window's history: the person names the version the window's session stands at,
/// moves it to their own shell, asks what differs (the session), and goes back to the version.
#[test]
fn a_terminal_window_says_what_differs_from_its_checkpoint_and_goes_back_to_it() {
    let mut window = Session::new(TERMINAL, "ada");
    window.settle();
    let session = window
        .instance()
        .published()
        .iter()
        .find(|d| {
            d.address.resource.starts_with(&format!("tl:{TERMINAL}:"))
                && d.address.action == "record_target"
        })
        .map(|d| d.address.resource.clone())
        .expect("the window's session is published");
    let record = tilolang_tilo::naming::package_resource_id(TERMINAL);
    verb(
        &mut window,
        &session,
        "record_target",
        json!({ "target": "environment" }),
    );
    verb(
        &mut window,
        &record,
        "checkpoint",
        json!({ "name": "In the environment" }),
    );
    verb(
        &mut window,
        &session,
        "record_target",
        json!({ "target": "host" }),
    );
    assert_eq!(terminal_target(&window), "host");
    let differs = differing(&mut window, &record, "In the environment");
    assert!(
        differs.contains(&session),
        "the window's session differs: {differs:?}"
    );
    verb(
        &mut window,
        &record,
        "restore",
        json!({ "version": "In the environment" }),
    );
    assert_eq!(
        terminal_target(&window),
        "environment",
        "the window runs where it did at the version"
    );
}
