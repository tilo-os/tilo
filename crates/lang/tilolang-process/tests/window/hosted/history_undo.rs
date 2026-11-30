//! One undo, as the platform's history verb (`collab_types::history::verbs`): `undo(v)`
//! on a step, which the tilolang host running the instance applies to the workspace's store.

use super::Session;

const TASKS: &str = "so.tilo.tasks";

fn titled(title: &str) -> serde_json::Map<String, serde_json::Value> {
    let mut arguments = serde_json::Map::new();
    arguments.insert("title".to_owned(), title.into());
    arguments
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

/// The versions of the task titled `title`, oldest first.
fn versions_of(session: &Session, title: &str) -> Vec<tilolang_tilo::runtime::store::Version> {
    use tilolang_tilo::runtime::store::Store as _;
    session
        .instance_host()
        .store()
        .versions(&task(session, title))
        .expect("the task's history")
}

/// The invocation of the person's own step whose arguments name `title`.
fn persons_step(session: &Session, title: &str) -> String {
    versions_of(session, title)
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

/// The person adds a task and takes back exactly that step with `undo(v)`, as a view names it.
#[test]
fn undo_named_from_a_view_takes_back_that_step() {
    let mut window = Session::tasks();
    let root = root(&mut window);
    let add = action(&window, &root, "new_task");
    // The tilolang host publishes the history verbs every app has on the app's own resource.
    let record = tilolang_tilo::naming::package_resource_id(TASKS);
    window
        .invoke(None, None, &root, &add, &titled("Call the landlord"))
        .unwrap();
    assert_eq!(titles(&mut window), ["Call the landlord"]);

    // `undo(v)` on the person's own step: exactly that step comes back, and nothing else.
    let person = persons_step(&window, "Call the landlord");
    let mut undo_step = serde_json::Map::new();
    undo_step.insert("step".to_owned(), person.into());
    window
        .invoke(None, None, &record, "undo", &undo_step)
        .unwrap();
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
    let mut window = Session::tasks();
    let root = root(&mut window);
    let add = action(&window, &root, "new_task");
    let record = tilolang_tilo::naming::package_resource_id(TASKS);
    window
        .invoke(None, None, &root, &add, &titled("Call the landlord"))
        .unwrap();
    let mut named = serde_json::Map::new();
    named.insert("name".to_owned(), "Before the move".into());
    window
        .invoke(None, None, &record, "checkpoint", &named)
        .unwrap();
    window
        .invoke(None, None, &root, &add, &titled("Pack the boxes"))
        .unwrap();
    assert_eq!(titles(&mut window), ["Call the landlord", "Pack the boxes"]);

    // By its name: everything goes back to the version, one task added after it gone.
    let mut restore = serde_json::Map::new();
    restore.insert("version".to_owned(), "Before the move".into());
    window
        .invoke(None, None, &record, "restore", &restore)
        .unwrap();
    assert_eq!(titles(&mut window), ["Call the landlord"]);
    let mut one = serde_json::Map::new();
    one.insert("steps".to_owned(), 1.into());
    window.invoke(None, None, &record, "undo", &one).unwrap();
    assert_eq!(
        titles(&mut window),
        ["Call the landlord", "Pack the boxes"],
        "the undo brings the task the restore took back"
    );

    // By a review of what differs: the task alone goes back, and its undo returns it.
    let checkpoint = history(&mut window, &record)
        .into_iter()
        .find(|version| version["action"] == "checkpoint")
        .expect("history lists the checkpoint")["change"]
        .as_str()
        .expect("the checkpoint names its change")
        .to_owned();
    let packing =
        tilolang_tilo::naming::resource_id(TASKS, &task(&window, "Pack the boxes").id_string());
    let mut asked = serde_json::Map::new();
    asked.insert("version".to_owned(), checkpoint.into());
    asked.insert("paths".to_owned(), serde_json::json!([packing]));
    let review = window
        .invoke(None, None, &record, "review-restore", &asked)
        .expect("the review")
        .value
        .expect("the review answers");
    let mut reviewed = serde_json::Map::new();
    reviewed.insert("review".to_owned(), review["review"].clone());
    window
        .invoke(None, None, &record, "restore-reviewed", &reviewed)
        .unwrap();
    assert_eq!(titles(&mut window), ["Call the landlord"]);
    window.invoke(None, None, &record, "undo", &one).unwrap();
    assert_eq!(titles(&mut window), ["Call the landlord", "Pack the boxes"]);
}

/// The versions the app's history lists, oldest first, as the `history` verb answers them.
fn history(session: &mut Session, record: &str) -> Vec<serde_json::Value> {
    let answered = session
        .invoke(None, None, record, "history", &serde_json::Map::new())
        .expect("the app's history");
    answered.value.expect("the history answers its versions")["versions"]
        .as_array()
        .expect("the history lists versions")
        .clone()
}

/// The person names the version their tasks stand at, adds another task, and goes back to the
/// named version through the system's history verbs: history lists the checkpoint, a review says
/// what differs and goes stale when the tasks change, the restore brings the tasks back as they
/// stood, and their undo takes the restore back.
#[test]
fn a_checkpoint_is_restored_after_a_review_and_undo_takes_the_restore_back() {
    let mut window = Session::tasks();
    let root = root(&mut window);
    let add = action(&window, &root, "new_task");
    let record = tilolang_tilo::naming::package_resource_id(TASKS);
    window
        .invoke(None, None, &root, &add, &titled("Call the landlord"))
        .unwrap();
    let mut named = serde_json::Map::new();
    named.insert("name".to_owned(), "Before the move".into());
    window
        .invoke(None, None, &record, "checkpoint", &named)
        .unwrap();
    window
        .invoke(None, None, &root, &add, &titled("Pack the boxes"))
        .unwrap();
    assert_eq!(titles(&mut window), ["Call the landlord", "Pack the boxes"]);

    // History lists the checkpoint as a version, by the person who named it.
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

    // A review of going back names the task made since; a task added after it makes it stale.
    let packing =
        tilolang_tilo::naming::resource_id(TASKS, &task(&window, "Pack the boxes").id_string());
    let mut asked = serde_json::Map::new();
    asked.insert("version".to_owned(), change.into());
    asked.insert("paths".to_owned(), serde_json::json!([packing]));
    let review = |window: &mut Session| {
        window
            .invoke(None, None, &record, "review-restore", &asked)
            .expect("the review")
            .value
            .expect("the review answers")
    };
    let stale = review(&mut window);
    assert_eq!(stale["items"], serde_json::json!([{ "item": packing }]));
    window
        .invoke(None, None, &root, &add, &titled("Book the van"))
        .unwrap();
    let mut reviewed = serde_json::Map::new();
    reviewed.insert("review".to_owned(), stale["review"].clone());
    let refused = window
        .invoke(None, None, &record, "restore-reviewed", &reviewed)
        .unwrap_err();
    assert!(refused.contains("review it again"), "{refused}");
    assert_eq!(
        titles(&mut window),
        ["Call the landlord", "Pack the boxes", "Book the van"],
        "a stale review restores nothing"
    );
    let fresh = review(&mut window);
    reviewed.insert("review".to_owned(), fresh["review"].clone());
    window
        .invoke(None, None, &record, "restore-reviewed", &reviewed)
        .unwrap();
    assert_eq!(
        titles(&mut window),
        ["Call the landlord", "Book the van"],
        "the reviewed task alone goes back"
    );

    // A restore of everything to the checkpoint, by its name.
    let mut restore = serde_json::Map::new();
    restore.insert("version".to_owned(), "Before the move".into());
    window
        .invoke(None, None, &record, "restore", &restore)
        .unwrap();
    assert_eq!(titles(&mut window), ["Call the landlord"]);
    assert!(
        history(&mut window, &record)
            .iter()
            .any(|version| version["action"] == "restore"),
        "history lists the restore as a step"
    );

    // The person's undo takes the restore back.
    let mut one = serde_json::Map::new();
    one.insert("steps".to_owned(), 1.into());
    window.invoke(None, None, &record, "undo", &one).unwrap();
    assert_eq!(titles(&mut window), ["Call the landlord", "Book the van"]);
}

/// What the app's history answers `verb` with, asked of the record `record` with `asked`.
fn asked_of_history(
    session: &mut Session,
    record: &str,
    verb: &str,
    asked: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Value {
    session
        .invoke(None, None, record, verb, asked)
        .unwrap_or_else(|why| panic!("{verb} answers: {why:?}"))
        .value
        .unwrap_or(serde_json::Value::Null)
}

/// The items a diff from the version `from` to now names.
fn differing(session: &mut Session, record: &str, from: &str) -> Vec<String> {
    let mut asked = serde_json::Map::new();
    asked.insert("from".to_owned(), from.into());
    let compared = asked_of_history(session, record, "diff", &asked);
    compared["items"]
        .as_array()
        .unwrap_or_else(|| panic!("a diff lists what differs: {compared}"))
        .iter()
        .map(|item| item["item"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// A Tasks window's history: the person names the version the tasks stand at, adds a task, and
/// asks what differs from it (the added task, and nothing once they go back), then restores it.
#[test]
fn a_tasks_window_says_what_differs_from_its_checkpoint_and_goes_back_to_it() {
    let mut window = Session::tasks();
    let root = root(&mut window);
    let add = action(&window, &root, "new_task");
    let record = tilolang_tilo::naming::package_resource_id(TASKS);
    window
        .invoke(None, None, &root, &add, &titled("Call the landlord"))
        .unwrap();
    let mut named = serde_json::Map::new();
    named.insert("name".to_owned(), "Before the move".into());
    asked_of_history(&mut window, &record, "checkpoint", &named);
    window
        .invoke(None, None, &root, &add, &titled("Pack the boxes"))
        .unwrap();
    let packing =
        tilolang_tilo::naming::resource_id(TASKS, &task(&window, "Pack the boxes").id_string());
    let differs = differing(&mut window, &record, "Before the move");
    assert!(
        differs.contains(&packing),
        "the task added since differs: {differs:?}"
    );
    let mut restore = serde_json::Map::new();
    restore.insert("version".to_owned(), "Before the move".into());
    asked_of_history(&mut window, &record, "restore", &restore);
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

const TERMINAL: &str = "so.tilo.terminal";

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
    let mut target = serde_json::Map::new();
    target.insert("target".to_owned(), "environment".into());
    window
        .invoke(None, None, &session, "record_target", &target)
        .unwrap();
    let mut named = serde_json::Map::new();
    named.insert("name".to_owned(), "In the environment".into());
    asked_of_history(&mut window, &record, "checkpoint", &named);
    target.insert("target".to_owned(), "host".into());
    window
        .invoke(None, None, &session, "record_target", &target)
        .unwrap();
    assert_eq!(terminal_target(&window), "host");
    let differs = differing(&mut window, &record, "In the environment");
    assert!(
        differs.contains(&session),
        "the window's session differs: {differs:?}"
    );
    let mut restore = serde_json::Map::new();
    restore.insert("version".to_owned(), "In the environment".into());
    asked_of_history(&mut window, &record, "restore", &restore);
    assert_eq!(
        terminal_target(&window),
        "environment",
        "the window runs where it did at the version"
    );
}
