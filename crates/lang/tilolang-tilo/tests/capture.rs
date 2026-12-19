//! Capture: an app's create action with one `Text` parameter run from
//! anywhere with one line a person typed. The API reads the words for the action's own field
//! types — a day, a moment, a person, a document — fills them, and titles the rest, so a palette
//! makes what the app's entry would. What it is made from, when it is made from something, is
//! the change's.

use crate::fixtures::Workspace;
use serde_json::{Value as Json, json};
use tilolang_runtime::rich::RichValue;
use tilolang_runtime::store::Store as _;
use tilolang_runtime::value::ResourceRef;
use tilolang_runtime::{Actor, InvokeOutcome, Value};
use tilolang_tilo::DynAction;
use tilolang_tilo::meta::MetaExt as _;

use crate::fixtures::Replica;

const TASKS_APP: &str = "so.tilo.tasks";
const CHAT_APP: &str = "so.tilo.chat";

/// The packages a window of these tests loads: the chat a line is captured from, and Tasks with
/// the apps it names.
fn packages() -> Vec<(&'static str, &'static str)> {
    let mut packages = crate::fixtures::TASKS_SET.to_vec();
    packages.insert(0, crate::fixtures::CHAT);
    packages
}

/// A Wednesday morning, so "fri" is a day still to come.
const NOW: &str = "2026-11-04T09:00:00Z";

/// `action` of `app` as the API plans it on the app's root, made from `from` when one is given.
fn planned(
    replica: &Replica,
    app: &str,
    action: &str,
    args: Json,
    from: Option<&ResourceRef>,
) -> DynAction {
    let package = replica.host.package(app).unwrap();
    let meta = &package.meta;
    let declared = meta
        .actions
        .iter()
        .find(|a| a.name == action)
        .unwrap_or_else(|| panic!("no action {action}"))
        .id
        .clone();
    let root = replica.host.root_of(app).unwrap().id_string();
    let kind = meta.kind_of("Tasks");
    let args = args.as_object().cloned().unwrap_or_default();
    replica
        .carry(app, &kind, &declared, Some(&root), &args, None, from)
        .unwrap()
}

/// The items of the Tasks root, in the order they were added.
fn tasks(replica: &Replica) -> Vec<ResourceRef> {
    let root = replica.host.root_of(TASKS_APP).unwrap();
    match replica.host.runtime().read(&root, "items").unwrap() {
        Value::List(items) => items
            .into_iter()
            .map(|item| match item {
                Value::Ref(r) => std::rc::Rc::unwrap_or_clone(r.target),
                other => panic!("not a resource: {other:?}"),
            })
            .collect(),
        other => panic!("not a list of tasks: {other:?}"),
    }
}

fn field(replica: &Replica, task: &ResourceRef, name: &str) -> Value {
    replica.host.runtime().read(task, name).unwrap()
}

/// The text an optional field holds, when it holds one.
fn some_text(value: Value) -> Option<String> {
    match value {
        Value::Opt(Some(inner)) => match *inner {
            Value::Text(text) => Some(text),
            other => panic!("not text: {other:?}"),
        },
        Value::Opt(None) => None,
        other => panic!("not an optional: {other:?}"),
    }
}

/// Runs `action` of `app` with `args`, as the app's own code does.
fn invoke(replica: &Replica, app: &str, action: &str, args: Vec<Value>) -> Value {
    let id = replica
        .host
        .package(app)
        .unwrap()
        .meta
        .actions
        .iter()
        .find(|a| a.name == action)
        .unwrap_or_else(|| panic!("no action {action}"))
        .id
        .clone();
    match replica
        .host
        .runtime()
        .invoke_action(
            &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            (id.as_str(), args),
        )
        .unwrap()
    {
        InvokeOutcome::Done(value) => value,
        other => panic!("{action}: {other:?}"),
    }
}

/// The id of the Tasks entry action: the create action that takes the line a person types.
fn create(replica: &Replica) -> String {
    let meta = replica.host.package(TASKS_APP).unwrap().meta;
    let action = meta
        .actions
        .iter()
        .find(|a| a.name == "new_task")
        .expect("Tasks has a create action");
    action.id.clone()
}

#[test]
fn one_line_from_anywhere_makes_the_task_its_words_say() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &packages());
    // Both roots exist, as they do once each app's window was opened in the workspace.
    let _ = ada.host.root_of(TASKS_APP).unwrap();
    ada.commit();
    ada.host.set_clock(|| NOW.to_owned());

    // The palette's one line, given to the action's entry parameter: the API reads the day and
    // the moment out of it, and what is left titles the task.
    let line = "Call the landlord fri 10am";
    let made = planned(&ada, TASKS_APP, "new_task", json!({ "title": line }), None);
    ada.commit();

    let today = tilolang::calendar::instant(NOW)
        .unwrap()
        .div_euclid(tilolang::calendar::DAY);
    let list = tasks(&ada);
    let [task] = list.as_slice() else {
        panic!("one task: {list:?}");
    };
    assert_eq!(field(&ada, task, "title"), Value::text("Call the landlord"));
    let due = some_text(field(&ada, task, "due")).expect("a day said: fri");
    let days =
        tilolang::calendar::instant(&format!("{due}T00:00:00Z")).unwrap() / tilolang::calendar::DAY;
    assert_eq!((days + 4).rem_euclid(7), 5, "{due} is a Friday");
    assert!(days >= today, "{due} is still to come");
    let at = some_text(field(&ada, task, "at")).expect("a moment said: 10am");
    assert_eq!(
        at,
        tilolang::calendar::time_text(days * tilolang::calendar::DAY + 10 * 3600),
        "ten in the morning of that Friday"
    );

    // What the invocation documents is the same, so a replay makes the same task without reading
    // the line again.
    assert_eq!(made.args.get("title"), Some(&json!("Call the landlord")));
    assert_eq!(made.args.get("due"), Some(&json!(due)));
    assert_eq!(made.args.get("at"), Some(&json!(at)));

    // A line of nothing the task says adds no task: capture never blocks on a field.
    let _ = planned(&ada, TASKS_APP, "new_task", json!({ "title": "" }), None);
    ada.commit();
    assert_eq!(tasks(&ada).len(), 1);
}

#[test]
fn a_structured_task_keeps_its_title_and_uses_only_the_supplied_schedule() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &packages());
    let root = ada.host.root_of(TASKS_APP).unwrap();
    ada.host.set_clock(|| NOW.to_owned());
    let project = invoke(
        &ada,
        TASKS_APP,
        "new_project",
        vec![
            Value::resource(&root),
            Value::Rich(RichValue::from_text("")),
        ],
    );
    ada.commit();
    let Value::Ref(reference) = &project else {
        panic!("new_project must return a project");
    };
    let id = reference.target.id_string();
    let title = "Review plans mon 10am";
    let notes = "Bring the drawings fri 2pm";
    for args in [
        json!({"title": title, "due": null}),
        json!({"title": title, "notes": ""}),
        json!({"title": title, "p": id}),
        json!({"title": title, "notes": notes}),
        json!({"title": title, "p": id, "notes": notes,
               "due": "2026-11-12", "at": "2026-11-12T15:30:00+02:00"}),
    ] {
        let _ = planned(&ada, TASKS_APP, "new_task", args, None);
        ada.commit();
    }
    let list = tasks(&ada);
    let [unset, defaulted, filed, annotated, scheduled] = list.as_slice() else {
        panic!("expected five tasks");
    };
    for task in &list {
        assert_eq!(field(&ada, task, "title"), Value::text(title));
    }
    for task in [unset, defaulted, filed, annotated] {
        assert_eq!(field(&ada, task, "due"), Value::none());
        assert_eq!(field(&ada, task, "at"), Value::none());
    }
    for task in [filed, scheduled] {
        let Value::Opt(Some(project)) = field(&ada, task, "project") else {
            panic!("expected the supplied project");
        };
        let Value::Ref(filed_in) = *project else {
            panic!("expected a project reference");
        };
        assert_eq!(filed_in.target.id_string(), id);
    }
    for task in [annotated, scheduled] {
        assert_eq!(
            field(&ada, task, "notes"),
            Value::Rich(RichValue::from_text(notes))
        );
    }
    assert_eq!(
        some_text(field(&ada, scheduled, "due")).as_deref(),
        Some("2026-11-12")
    );
    assert_eq!(
        some_text(field(&ada, scheduled, "at")).as_deref(),
        Some("2026-11-12T13:30:00Z")
    );
}

#[test]
fn a_task_captured_from_a_message_says_what_it_was_made_from() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &packages());
    let _ = ada.host.root_of(TASKS_APP).unwrap();
    // Bo says something in the channel `design`, and the palette captures a task from it.
    let chat = ada.host.root_of(CHAT_APP).unwrap();
    let category = invoke(
        &ada,
        CHAT_APP,
        "new_category",
        vec![Value::resource(&chat), Value::text("Team")],
    );
    let channel = invoke(
        &ada,
        CHAT_APP,
        "new_channel",
        vec![
            Value::resource(&chat),
            Value::text("design"),
            Value::text(""),
            Value::some(category),
        ],
    );
    let message = invoke(
        &ada,
        CHAT_APP,
        "send",
        vec![
            channel,
            Value::Rich(RichValue::from_text("can someone book the van?")),
            Value::none(),
        ],
    );
    ada.commit();
    let message = match message {
        Value::Ref(r) => std::rc::Rc::unwrap_or_clone(r.target),
        other => panic!("the message: {other:?}"),
    };

    // The palette's row names what it is made from with the arguments it sends (`$from`), and
    // the API reads it as the invocation's origin.
    let mut arguments = serde_json::Map::new();
    arguments.insert("title".to_owned(), json!("Book the van"));
    arguments.insert(
        tilo_actions::params::FROM_ARGUMENT.to_owned(),
        tilo_actions::params::MadeFrom {
            resource: message.id_string(),
            kind: tilolang_tilo::resources::kinds::kind_of_type(&message.ty),
        }
        .to_json(),
    );
    // It names the app whose message it is, which the dispatch decides a read of it in.
    let named =
        tilo_actions::params::MadeFrom::from_json(&arguments[tilo_actions::params::FROM_ARGUMENT])
            .unwrap();
    assert_eq!(named.app(), Some(CHAT_APP));
    // What the published action's builder does with the arguments the palette sends: the
    // resource it is made from, parsed from the one argument that names it.
    let from =
        tilo_actions::params::MadeFrom::from_json(&arguments[tilo_actions::params::FROM_ARGUMENT])
            .and_then(|from| {
                let ty = tilolang_tilo::resources::kinds::type_of_kind(&from.kind)?;
                ResourceRef::parse_id(&from.resource, ty)
            })
            .expect("the arguments name what the task is made from");
    let root = ada.host.root_of(TASKS_APP).unwrap();
    let root = root.id_string();
    let kind = ada.host.package(TASKS_APP).unwrap().meta.kind_of("Tasks");
    let made = create(&ada);
    ada.carry(
        TASKS_APP,
        &kind,
        &made,
        Some(&root),
        &arguments,
        None,
        Some(&from),
    )
    .unwrap();
    ada.commit();
    let list = tasks(&ada);
    let [task] = list.as_slice() else {
        panic!("one task: {list:?}");
    };
    assert_eq!(field(&ada, task, "title"), Value::text("Book the van"));
    // The change that made it says what it was made from, as "Make from this" does.
    assert_eq!(
        ada.host
            .store()
            .version_end(task, false)
            .unwrap()
            .unwrap()
            .from
            .map(|r| r.id_string()),
        Some(message.id_string())
    );
}
