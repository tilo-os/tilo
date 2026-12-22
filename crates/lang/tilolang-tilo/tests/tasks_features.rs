//! Every capability of the Rust Tasks app, through the tilolang Tasks' own actions and views: a
//! fast test per capability, so a port that loses one fails here rather than in a person's use.

use std::collections::BTreeMap;
use std::rc::Rc;

use tilolang_runtime::blob::FileValue;
use tilolang_runtime::value::EnumValue;
use tilolang_runtime::{Actor, InvokeOutcome, Value};
use tilolang_tilo::host::RootView;
use tilolang_tilo::runtime::ids::MemberId;

use crate::fixtures::Replica;
use crate::tasks::{APP, call, create, items, key_of, read, target, workspace};

/// The value of the declared enum `ty_name`'s case `name`, as the app's own ids name it.
fn case(ada: &Replica, ty_name: &str, name: &str) -> Value {
    let meta = &ada.host.package(APP).unwrap().meta;
    let ty = meta
        .enums
        .iter()
        .find(|ty| ty.name == ty_name)
        .unwrap_or_else(|| panic!("the {ty_name} enum"));
    let found = ty
        .variants
        .iter()
        .find(|case| case.name == name)
        .unwrap_or_else(|| panic!("no {ty_name} case {name}"));
    Value::Enum(EnumValue {
        ty: ty.id.clone(),
        variant: found.id.clone(),
        fields: BTreeMap::new(),
    })
}

/// The name of the case an enum value is.
fn case_name(ada: &Replica, value: &Value) -> String {
    let meta = &ada.host.package(APP).unwrap().meta;
    let Value::Enum(value) = value else {
        panic!("an enum value: {value:?}")
    };
    let ty = meta.enums.iter().find(|ty| ty.id == value.ty).unwrap();
    ty.variants
        .iter()
        .find(|variant| variant.id == value.variant)
        .unwrap()
        .name
        .clone()
}

/// The package a declared type named `ty_name` is in: the app's own, or the standard library's.
fn package_of_type(ada: &Replica, ty_name: &str) -> tilolang_runtime::meta::Meta {
    let meta = ada.host.package(APP).unwrap().meta;
    if meta.types.iter().any(|ty| ty.name == ty_name) {
        return meta;
    }
    ada.host.package("tilo.std").unwrap().meta
}

fn none() -> Value {
    Value::Opt(None)
}

fn some(value: Value) -> Value {
    Value::Opt(Some(Box::new(value)))
}

fn int(value: i64) -> Value {
    Value::Int(value)
}

fn task(ada: &Replica, root: &Value, title: &str) -> Value {
    call(ada, "new_task", create(root, title))
}

fn plan(ada: &Replica, root: &Value, name: &str) -> Value {
    let made = call(ada, "new_project", vec![root.clone()]);
    call(ada, "rename", vec![made.clone(), Value::text(name)]);
    made
}

fn listed(r: &Replica, at: &Value, field: &str) -> Vec<Value> {
    let Value::Ref(at) = at else {
        panic!("a resource")
    };
    match r.host.runtime().read(&at.target, field).unwrap() {
        Value::List(items) => items,
        other => panic!("{field} reads a list: {other:?}"),
    }
}

/// The field `name` of the record value `value`.
fn field(ada: &Replica, value: &Value, ty_name: &str, name: &str) -> Option<Value> {
    let meta = package_of_type(ada, ty_name);
    let ty = meta.types.iter().find(|ty| ty.name == ty_name).unwrap();
    let field = ty.fields.iter().find(|field| field.name == name).unwrap();
    match value {
        Value::Rec(init) => init.fields.get(&field.id).cloned(),
        other => panic!("a record: {other:?}"),
    }
}

/// The case `task`'s status is, by name.
fn status(ada: &Replica, task: &Value) -> String {
    case_name(ada, &read(ada, task, "status"))
}

fn worker(ada: &Replica) -> Value {
    use tilolang_runtime::members::Member;
    crate::fixtures::stage_members(
        &ada.host,
        vec![
            Member::person("ada", tilo_actions::policy::Role::Owner),
            Member::agent("helper", "ada"),
        ],
        None,
    );
    some(Value::Actor(Actor::from(MemberId::agent("helper", "ada"))))
}

fn work_value(ada: &Replica, task: &Value, name: &str) -> Value {
    let Value::Opt(Some(work)) = read(ada, task, "work") else {
        panic!("the task keeps its work")
    };
    field(ada, &work, "Work", name).unwrap_or_else(|| panic!("no Work.{name}"))
}

fn piece(ada: &Replica, parent: &Value, name: &str) -> Value {
    call(ada, "add_subtask", vec![parent.clone(), Value::text(name)])
}

fn wait_for(ada: &Replica, task: &Value, kind: &str, what: &str, until: Value, event: &str) {
    call(
        ada,
        "wait",
        vec![
            task.clone(),
            Value::text(what),
            until,
            case(ada, "WaitKind", kind),
            Value::text(event),
        ],
    );
}

/// Advance the host and the clock its actions read together, with no window open.
fn reach_deadline(ada: &Replica, at: &'static str) {
    ada.host.set_clock(move || at.to_owned());
    ada.host
        .run_triggers(tilolang::calendar::instant(at).unwrap());
    ada.commit();
}

#[test]
fn a_task_has_a_number_a_status_and_moves_between_columns() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "First");
    let two = task(&ada, &root, "Second");
    assert_eq!(read(&ada, &one, "number"), int(1));
    assert_eq!(read(&ada, &two, "number"), int(2));
    assert_eq!(status(&ada, &one), "backlog");

    call(
        &ada,
        "set_status",
        vec![one.clone(), case(&ada, "Status", "in_progress"), int(0)],
    );
    ada.commit();
    assert_eq!(status(&ada, &one), "in_progress");
    assert_eq!(
        status(&ada, &two),
        "backlog",
        "the other task stays where it stood"
    );
}

#[test]
fn the_workspace_board_shows_a_column_for_every_status() {
    let (ada, root) = workspace();
    let _ = task(&ada, &root, "Backlogged");
    let working = task(&ada, &root, "Working");
    call(
        &ada,
        "set_status",
        vec![working, case(&ada, "Status", "in_progress"), int(0)],
    );
    ada.commit();
    let view = ada
        .host
        .open_layer(
            APP,
            &RootView {
                root: None,
                view: Some("board".to_owned()),
            },
        )
        .unwrap();
    let meta = &ada.host.package(APP).unwrap().meta;
    let cases = meta
        .enums
        .iter()
        .find(|ty| ty.name == "Status")
        .unwrap()
        .variants
        .len();
    assert_eq!(
        view.tree().of_kind("ui.BoardList").len(),
        cases,
        "one column for every status"
    );
    assert_eq!(
        view.tree().of_kind("ui.BoardCard").len(),
        2,
        "both tasks stand on the board"
    );
}

#[test]
fn a_project_is_a_project_or_an_area_and_names_its_people() {
    let (ada, root) = workspace();
    let made = plan(&ada, &root, "Move flat");
    call(
        &ada,
        "set_kind",
        vec![made.clone(), case(&ada, "Kind", "area")],
    );
    call(
        &ada,
        "involve",
        vec![made.clone(), Value::text("Mia"), Value::text("mover")],
    );
    ada.commit();
    assert_eq!(case_name(&ada, &read(&ada, &made, "kind")), "area");
    let people = listed(&ada, &made, "people");
    assert_eq!(people.len(), 1);
    assert_eq!(read(&ada, &people[0], "name"), Value::text("Mia"));
    assert_eq!(read(&ada, &people[0], "role"), Value::text("mover"));
}

#[test]
fn an_estimate_is_set_and_cleared() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Sized");
    call(&ada, "estimate", vec![one.clone(), some(int(5))]);
    assert_eq!(read(&ada, &one, "estimate"), some(int(5)));
    call(&ada, "estimate", vec![one.clone(), none()]);
    assert_eq!(read(&ada, &one, "estimate"), none());
}

#[test]
fn a_file_is_attached_and_detached() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "With a file");
    let file = Value::File(Rc::new(FileValue::new(
        "plan.pdf",
        "application/pdf",
        42,
        "content-1",
    )));
    call(&ada, "attach", vec![one.clone(), file]);
    let held = listed(&ada, &one, "attachments");
    assert_eq!(held.len(), 1, "the file is attached");
    match &held[0] {
        Value::File(file) => assert_eq!(file.name, "plan.pdf"),
        other => panic!("an attachment is a file: {other:?}"),
    }
    call(&ada, "detach", vec![one.clone(), held[0].clone()]);
    assert!(
        listed(&ada, &one, "attachments").is_empty(),
        "and taken off again"
    );
}

/// A task is given only to someone of the workspace, or to the one giving it: a person the
/// workspace does not hold would be one nobody is doing the task. The refusal names them.
#[test]
fn a_task_is_given_only_to_a_member_or_the_one_giving_it() {
    use tilolang_runtime::RuntimeError;
    use tilolang_runtime::members::Member;
    let (ada, root) = workspace();
    crate::fixtures::stage_members(
        &ada.host,
        vec![
            Member::person("ada", tilo_actions::policy::Role::Owner),
            Member::person("bo", tilo_actions::policy::Role::Editor),
        ],
        None,
    );
    let who = |name: &str| Value::Actor(Actor::from(MemberId::person(name)));
    let one = task(&ada, &root, "Plan the trip");
    let give = |to: &Value| vec![one.clone(), some(to.clone())];
    // The same task added already given to someone: `new_task` takes its assignee sixth.
    let adding = |to: &Value| {
        let mut args = create(&root, "Call the bank");
        args[5] = some(to.clone());
        args
    };
    let refused = |action: &str, args: Vec<Value>| -> String {
        let id = ada
            .host
            .package(APP)
            .unwrap()
            .meta
            .actions
            .iter()
            .find(|a| a.name == action)
            .unwrap_or_else(|| panic!("no action {action}"))
            .id
            .clone();
        match ada
            .host
            .runtime()
            .invoke_action(&Actor::from(MemberId::person("ada")), (id.as_str(), args))
        {
            Err(RuntimeError::Trap(reason)) => reason,
            other => panic!("{action} is refused: {other:?}"),
        }
    };
    // The refusal is the trap the rule raises; its reason is the sentence.
    let given = refused("assign", give(&who("cy")));
    assert!(
        given.contains("cy is not in this workspace"),
        "a task is not given to someone the workspace does not hold: {given}"
    );
    let made = refused("new_task", adding(&who("cy")));
    assert!(
        made.contains("cy is not in this workspace"),
        "a task is not made for someone the workspace does not hold: {made}"
    );
    assert_eq!(items(&ada).len(), 1, "and the refused task is not kept");
    call(&ada, "assign", give(&who("bo")));
    ada.commit();
    assert_eq!(
        read(&ada, &one, "assignee"),
        some(who("bo")),
        "a member of the workspace takes it"
    );
    call(&ada, "assign", give(&who("ada")));
    ada.commit();
    assert_eq!(
        read(&ada, &one, "assignee"),
        some(who("ada")),
        "and so does the person giving it"
    );
    call(&ada, "new_task", adding(&who("bo")));
    ada.commit();
    assert_eq!(items(&ada).len(), 2, "a task is made for a member");
}

#[test]
fn giving_a_task_to_an_agent_keeps_who_gave_it_and_when() {
    use tilolang_runtime::members::Member;
    let (ada, root) = workspace();
    crate::fixtures::stage_members(
        &ada.host,
        vec![
            Member::person("ada", tilo_actions::policy::Role::Owner),
            Member::agent("helper", "ada"),
        ],
        None,
    );
    let one = task(&ada, &root, "Give me a hand");
    let helper = Value::Actor(Actor::from(tilolang_tilo::runtime::ids::MemberId::agent(
        "helper", "ada",
    )));
    call(&ada, "assign", vec![one.clone(), some(helper)]);
    ada.commit();
    match read(&ada, &one, "assigned_by") {
        Value::Opt(Some(held)) => match *held {
            Value::Actor(_) => {}
            other => panic!("assigned_by is an actor: {other:?}"),
        },
        other => panic!("assigned_by is set: {other:?}"),
    }
    match read(&ada, &one, "assigned_at") {
        Value::Opt(Some(held)) => match *held {
            Value::Text(_) => {}
            other => panic!("assigned_at is a time: {other:?}"),
        },
        other => panic!("assigned_at is set: {other:?}"),
    }
}

#[test]
fn a_batch_of_tasks_is_one_change_and_a_blank_one_makes_none() {
    let (ada, root) = workspace();
    let made = call(
        &ada,
        "new_tasks",
        vec![
            Value::List(vec![Value::text("One"), Value::text("Two")]),
            none(),
        ],
    );
    assert_eq!(items(&ada).len(), 2);
    assert_eq!(ada.commit(), 1, "adding a batch is one change, so one undo");
    let Value::List(made) = made else {
        panic!("the made tasks")
    };
    assert_eq!(made.len(), 2);

    let id = ada
        .host
        .package(APP)
        .unwrap()
        .meta
        .actions
        .iter()
        .find(|a| a.name == "new_tasks")
        .unwrap()
        .id
        .clone();
    let refused = ada.host.runtime().invoke_action(
        &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        (
            id.as_str(),
            vec![
                root,
                Value::List(vec![Value::text("Three"), Value::text("  ")]),
                none(),
            ],
        ),
    );
    let refused = match refused {
        Ok(outcome) => !matches!(outcome, InvokeOutcome::Done(_)),
        Err(_) => true,
    };
    assert!(refused, "a blank title refuses the batch whole");
    assert_eq!(items(&ada).len(), 2, "and adds nothing");
}

/// A task of a `new_tasks` tree: its title and the tasks under it.
fn new_task_node(ada: &Replica, title: &str, children: Vec<Value>) -> Value {
    let meta = &ada.host.package(APP).unwrap().meta;
    let ty = |name: &str| {
        meta.types
            .iter()
            .find(|ty| ty.name == name)
            .unwrap_or_else(|| panic!("the type {name}"))
            .id
            .clone()
    };
    let field_id = |ty_name: &str, field: &str| {
        let ty = meta.types.iter().find(|ty| ty.name == ty_name).unwrap();
        ty.fields
            .iter()
            .find(|f| f.name == field)
            .unwrap_or_else(|| panic!("{ty_name}.{field}"))
            .id
            .clone()
    };
    Value::Rec(tilolang_runtime::value::RecordInit {
        ty: ty("NewTask"),
        fields: [
            (field_id("NewTask", "title"), Value::text(title)),
            (field_id("NewTask", "children"), Value::List(children)),
        ]
        .into_iter()
        .collect(),
    })
}

#[test]
fn a_tree_of_tasks_is_one_change_with_each_step_under_its_task() {
    let (ada, _root) = workspace();
    let tree = Value::List(vec![new_task_node(
        &ada,
        "Pack the flat",
        vec![
            new_task_node(
                &ada,
                "Books",
                vec![new_task_node(&ada, "Paperbacks", Vec::new())],
            ),
            new_task_node(&ada, "Kitchen", Vec::new()),
        ],
    )]);
    let args = |titles: Vec<Value>, items: Value| {
        vec![Value::List(titles), none(), Value::Bool(false), items]
    };
    let made = call(&ada, "new_tasks", args(vec![Value::text("Solo")], tree));
    assert_eq!(ada.commit(), 1, "a tree is one change, so one undo");
    let Value::List(made) = made else {
        panic!("the made tasks")
    };
    let titles: Vec<Value> = made.iter().map(|task| read(&ada, task, "title")).collect();
    assert_eq!(
        titles,
        [
            Value::text("Solo"),
            Value::text("Pack the flat"),
            Value::text("Books"),
            Value::text("Paperbacks"),
            Value::text("Kitchen"),
        ],
        "the tree is made in reading order, each step under its task"
    );
    let parent_title = |task: &Value| {
        let Value::Ref(_) = task else {
            panic!("a task")
        };
        match read(&ada, task, "parent") {
            Value::Opt(Some(inner)) => match *inner {
                Value::Ref(found) => made
                    .iter()
                    .find(|other| {
                        target(other).as_deref() == Some(found.target.id_string().as_str())
                    })
                    .map(|other| read(&ada, other, "title")),
                other => panic!("a parent: {other:?}"),
            },
            Value::Opt(None) => None,
            other => panic!("a parent: {other:?}"),
        }
    };
    assert_eq!(
        parent_title(&made[1]),
        None,
        "the tree's top stands on its own"
    );
    assert_eq!(
        parent_title(&made[2]),
        Some(Value::text("Pack the flat")),
        "Books under the flat"
    );
    assert_eq!(
        parent_title(&made[3]),
        Some(Value::text("Books")),
        "Paperbacks under Books"
    );
    assert_eq!(
        parent_title(&made[4]),
        Some(Value::text("Pack the flat")),
        "Kitchen under the flat"
    );
    // A blank title anywhere refuses the whole call, so no half tree is made.
    let blank = Value::List(vec![new_task_node(
        &ada,
        "Pack the flat",
        vec![new_task_node(&ada, "  ", Vec::new())],
    )]);
    assert!(
        refused(&ada, "new_tasks", args(vec![Value::text("Solo")], blank)),
        "a blank step refuses the tree whole"
    );
    assert_eq!(items(&ada).len(), 5, "and adds nothing");
}

#[test]
fn moving_a_group_of_tasks_is_one_change() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "One");
    let two = task(&ada, &root, "Two");
    call(
        &ada,
        "set_status_many",
        vec![
            Value::List(vec![one.clone(), two.clone()]),
            case(&ada, "Status", "in_review"),
            int(0),
        ],
    );
    assert_eq!(ada.commit(), 1, "one change for the group");
    assert_eq!(status(&ada, &one), "in_review");
    assert_eq!(status(&ada, &two), "in_review");
}

#[test]
fn a_task_waits_and_goes_on_with_its_work_kept() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Waits for a reply");
    call(
        &ada,
        "wait",
        vec![
            one.clone(),
            Value::text("the venue's reply"),
            some(Value::text("2026-12-01T10:00:00Z")),
            case(&ada, "WaitKind", "reply"),
            Value::text(""),
        ],
    );
    assert_eq!(
        read(&ada, &one, "waiting_for"),
        Value::text("the venue's reply")
    );
    match read(&ada, &one, "work") {
        Value::Opt(Some(held)) => match *held {
            Value::Rec(_) => {}
            other => panic!("the work is a record: {other:?}"),
        },
        other => panic!("the work is kept: {other:?}"),
    }
    call(&ada, "resume", vec![one.clone(), Value::text("it came")]);
    ada.commit();
    assert_eq!(read(&ada, &one, "waiting_for"), Value::text(""));
    assert_eq!(read(&ada, &one, "waiting_until"), none());
}

/// Whether invoking `action` with `args` is refused: the action says why, or the platform does.
fn refused(ada: &Replica, action: &str, args: Vec<Value>) -> bool {
    let id = ada
        .host
        .package(APP)
        .unwrap()
        .meta
        .actions
        .iter()
        .find(|a| a.name == action)
        .unwrap_or_else(|| panic!("no action {action}"))
        .id
        .clone();
    match ada.host.runtime().invoke_action(
        &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        (id.as_str(), args),
    ) {
        Ok(outcome) => !matches!(outcome, InvokeOutcome::Done(_)),
        Err(_) => true,
    }
}

/// A session begins only where the task may still be worked: its money and its working time are
/// left, and its sessions were not lost too often in a row.
#[test]
fn a_session_begins_only_where_the_task_may_still_be_worked() {
    for (money, time) in [(true, false), (false, true)] {
        let (ada, root) = workspace();
        let one = task(&ada, &root, "Worked");
        call(
            &ada,
            "set_budget",
            vec![
                one.clone(),
                if money { some(int(10)) } else { none() },
                if time { some(int(10)) } else { none() },
                case(&ada, "BudgetBy", "person"),
            ],
        );
        call(
            &ada,
            "session_ended",
            vec![
                one.clone(),
                if money { int(10) } else { int(0) },
                if time { int(10) } else { int(0) },
            ],
        );
        assert!(
            refused(&ada, "session_began", vec![one.clone()]),
            "a spent budget begins no session"
        );
    }

    // A session lost twice in a row: the next one does not begin until its person says go on.
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Lost");
    for _ in 0..2 {
        call(&ada, "session_began", vec![one.clone()]);
        call(
            &ada,
            "stop",
            vec![
                one.clone(),
                case(&ada, "StoppedWhy", "lost_worker"),
                Value::text("the worker went away"),
            ],
        );
    }
    assert!(
        refused(&ada, "session_began", vec![one.clone()]),
        "two sessions lost in a row begin no third"
    );
    call(
        &ada,
        "resume",
        vec![one.clone(), Value::text("its person said go on")],
    );
    call(&ada, "session_began", vec![one.clone()]);
    assert!(
        !refused(&ada, "session_began", vec![one]),
        "told to go on, its sessions begin again"
    );
}

/// Work on a task's pieces ends its wait once every piece is through: closed, waiting for a
/// person to look, or stopped.
#[test]
fn work_on_the_pieces_resumes_the_task_once_they_are_all_through() {
    let (ada, root) = workspace();
    let parent = task(&ada, &root, "Parent");
    let one = call(
        &ada,
        "add_subtask",
        vec![parent.clone(), Value::text("One")],
    );
    let two = call(
        &ada,
        "add_subtask",
        vec![parent.clone(), Value::text("Two")],
    );
    call(
        &ada,
        "wait",
        vec![
            parent.clone(),
            Value::text("the pieces"),
            none(),
            case(&ada, "WaitKind", "pieces"),
            Value::text(""),
        ],
    );
    ada.commit();
    assert_eq!(
        read(&ada, &parent, "waiting_for"),
        Value::text("the pieces"),
        "the task waits for its pieces"
    );
    call(&ada, "check", vec![one]);
    ada.commit();
    assert_eq!(
        read(&ada, &parent, "waiting_for"),
        Value::text("the pieces"),
        "one piece through is not all of them"
    );
    call(&ada, "check", vec![two]);
    ada.commit();
    assert_eq!(
        read(&ada, &parent, "waiting_for"),
        Value::text(""),
        "the last piece through ends the wait"
    );
    let work = format!("{:?}", read(&ada, &parent, "work"));
    assert!(
        work.contains("the pieces are through"),
        "it says what made it go on: {work}"
    );
}

#[test]
fn the_last_review_or_stop_releases_only_one_turn_for_the_parent() {
    for stop_last in [false, true] {
        let (ada, root) = workspace();
        let mut args = create(&root, "Compare two independent findings");
        args[5] = worker(&ada);
        let parent = call(&ada, "new_task", args);
        let initial = read(&ada, &parent, "assignment_generation");
        assert!(matches!(&initial, Value::Opt(Some(id)) if !id.as_text().unwrap().is_empty()));
        let one = piece(&ada, &parent, "Check the assumptions");
        let two = piece(&ada, &parent, "Reproduce the numbers");
        wait_for(&ada, &parent, "pieces", "the reviewers", none(), "");
        ada.commit();

        let review = || {
            call(
                &ada,
                "set_status",
                vec![one.clone(), case(&ada, "Status", "in_review")],
            );
        };
        let stop = || {
            call(
                &ada,
                "stop",
                vec![
                    two.clone(),
                    case(&ada, "StoppedWhy", "failed"),
                    Value::text("The source was unavailable"),
                ],
            );
        };
        if stop_last {
            review();
        } else {
            stop();
        }
        ada.commit();
        assert_eq!(read(&ada, &parent, "assignment_generation"), initial);
        assert_eq!(
            read(&ada, &parent, "waiting_for"),
            Value::text("the reviewers")
        );
        if stop_last {
            stop();
        } else {
            review();
        }
        ada.commit();
        let woke = read(&ada, &parent, "assignment_generation");
        assert_ne!(woke, initial, "a new wake even on the same clock tick");
        assert_eq!(read(&ada, &parent, "waiting_for"), Value::text(""));
        assert_eq!(work_value(&ada, &parent, "waits"), Value::List(vec![]));
        call(&ada, "check", vec![one]);
        ada.commit();
        assert_eq!(read(&ada, &parent, "assignment_generation"), woke);
    }
}

#[test]
fn a_batch_of_reviews_keeps_the_other_wait_and_its_own_deadline() {
    let (ada, root) = workspace();
    let parent = task(&ada, &root, "Finish the agreement");
    call(&ada, "assign", vec![parent.clone(), worker(&ada)]);
    let initial = read(&ada, &parent, "assignment_generation");
    let one = piece(&ada, &parent, "Redline");
    let two = piece(&ada, &parent, "Proofread");
    let deadline = some(Value::text("2026-11-01T10:00:00Z"));
    wait_for(
        &ada,
        &parent,
        "pieces",
        "the reviewers",
        some(Value::text("2026-12-01T10:00:00Z")),
        "review",
    );
    wait_for(
        &ada,
        &parent,
        "reply",
        "the client",
        deadline.clone(),
        "mail",
    );
    ada.commit();
    call(
        &ada,
        "set_status_many",
        vec![
            Value::List(vec![one.clone(), two]),
            case(&ada, "Status", "in_review"),
        ],
    );
    ada.commit();
    assert_eq!(
        read(&ada, &parent, "waiting_for"),
        Value::text("the client")
    );
    assert_eq!(read(&ada, &parent, "waiting_on"), Value::text("mail"));
    assert_eq!(read(&ada, &parent, "waiting_until"), deadline);
    assert_eq!(work_value(&ada, &parent, "until"), deadline);
    let Value::List(waits) = work_value(&ada, &parent, "waits") else {
        panic!("the task's pending waits")
    };
    assert_eq!(waits.len(), 1);
    assert_eq!(
        field(&ada, &waits[0], "Wait", "what"),
        Some(Value::text("the client"))
    );
    call(&ada, "check", vec![one]);
    assert_eq!(
        read(&ada, &parent, "waiting_for"),
        Value::text("the client")
    );
    assert_eq!(read(&ada, &parent, "assignment_generation"), initial);
    call(
        &ada,
        "resume",
        vec![parent.clone(), Value::text("client replied")],
    );
    assert_ne!(read(&ada, &parent, "assignment_generation"), initial);
}

#[test]
fn a_piece_already_in_review_does_not_leave_its_parent_waiting() {
    let (ada, root) = workspace();
    let parent = task(&ada, &root, "Review the changes");
    let child = piece(&ada, &parent, "Numbers");
    call(
        &ada,
        "set_status",
        vec![child, case(&ada, "Status", "in_review")],
    );
    ada.commit();
    wait_for(&ada, &parent, "pieces", "the numbers", none(), "");
    assert_eq!(read(&ada, &parent, "waiting_for"), Value::text(""));
    assert_eq!(read(&ada, &parent, "assignment_generation"), none());
}

#[test]
fn each_deadline_expires_only_its_own_wait() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Research");
    call(&ada, "assign", vec![one.clone(), worker(&ada)]);
    let initial = read(&ada, &one, "assignment_generation");
    let early = "2026-10-29T10:05:00Z";
    let later = "2026-10-29T10:10:00Z";
    wait_for(&ada, &one, "reply", "approval", none(), "approval-event");
    wait_for(&ada, &one, "time", "later", some(Value::text(later)), "");
    wait_for(&ada, &one, "time", "earlier", some(Value::text(early)), "");
    ada.commit();
    assert_eq!(read(&ada, &one, "waiting_until"), some(Value::text(early)));
    reach_deadline(&ada, early);
    assert_eq!(read(&ada, &one, "waiting_until"), some(Value::text(later)));
    assert_eq!(read(&ada, &one, "waiting_for"), Value::text("later"));
    assert_eq!(read(&ada, &one, "assignment_generation"), initial);
    reach_deadline(&ada, later);
    assert_eq!(read(&ada, &one, "waiting_for"), Value::text("approval"));
    assert_eq!(
        read(&ada, &one, "waiting_on"),
        Value::text("approval-event")
    );
    assert_eq!(read(&ada, &one, "waiting_until"), none());
    assert_eq!(read(&ada, &one, "assignment_generation"), initial);
}

#[test]
fn a_deadline_wakes_only_active_waiters_and_only_once() {
    let (ada, root) = workspace();
    let active = task(&ada, &root, "Continue later");
    let paused = task(&ada, &root, "Do not continue");
    let both = Value::List(vec![active.clone(), paused.clone()]);
    call(&ada, "assign_many", vec![both, worker(&ada)]);
    let initial = read(&ada, &active, "assignment_generation");
    let kept = read(&ada, &paused, "assignment_generation");
    assert_ne!(initial, kept);
    let deadline = "2026-10-29T11:00:00Z";
    for task in [&active, &paused] {
        wait_for(
            &ada,
            task,
            "time",
            "this morning",
            some(Value::text(deadline)),
            "",
        );
    }
    call(
        &ada,
        "stop",
        vec![
            paused.clone(),
            case(&ada, "StoppedWhy", "person"),
            Value::text("Stop"),
        ],
    );
    ada.commit();
    reach_deadline(&ada, deadline);
    let resumed = read(&ada, &active, "assignment_generation");
    assert_ne!(resumed, initial);
    assert_eq!(read(&ada, &active, "waiting_for"), Value::text(""));
    assert_eq!(read(&ada, &paused, "assignment_generation"), kept);
    assert_ne!(work_value(&ada, &paused, "stopped"), none());
    reach_deadline(&ada, deadline);
    assert_eq!(read(&ada, &active, "assignment_generation"), resumed);
    assert_eq!(read(&ada, &paused, "assignment_generation"), kept);
}

#[test]
fn resuming_stopped_work_releases_a_new_assignment_and_clears_the_stop() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Review");
    let helper = worker(&ada);
    call(&ada, "assign", vec![one.clone(), helper.clone()]);
    let first = read(&ada, &one, "assignment_generation");
    call(&ada, "session_began", vec![one.clone()]);
    call(
        &ada,
        "stop",
        vec![
            one.clone(),
            case(&ada, "StoppedWhy", "person"),
            Value::text("Pause"),
        ],
    );
    ada.commit();
    assert_eq!(read(&ada, &one, "assignment_generation"), first);
    call(&ada, "resume", vec![one.clone(), Value::text("Proceed")]);
    let second = read(&ada, &one, "assignment_generation");
    assert_ne!(first, second);
    assert_eq!(work_value(&ada, &one, "stopped"), none());
    assert_eq!(work_value(&ada, &one, "lost"), int(0));
    assert!(refused(&ada, "resume", vec![one.clone()]));
    assert_eq!(read(&ada, &one, "assignment_generation"), second);
    call(&ada, "assign", vec![one.clone(), none()]);
    call(
        &ada,
        "assign_many",
        vec![Value::List(vec![one.clone()]), helper],
    );
    assert_ne!(read(&ada, &one, "assignment_generation"), second);
}

#[test]
fn duplicating_an_assignment_keeps_the_task_but_not_any_agent_session() {
    let (ada, root) = workspace();
    let source = task(&ada, &root, "Research");
    let child = piece(&ada, &source, "Sources");
    call(
        &ada,
        "assign_many",
        vec![Value::List(vec![source.clone(), child]), worker(&ada)],
    );
    call(
        &ada,
        "set_place",
        vec![
            source.clone(),
            Value::text("old work"),
            Value::text("old note"),
        ],
    );
    call(&ada, "session_began", vec![source.clone()]);
    wait_for(&ada, &source, "reply", "approval", none(), "decision");
    ada.commit();
    let copy = call(&ada, "duplicate", vec![source.clone()]);
    ada.commit();
    let child_copy = items(&ada)
        .into_iter()
        .find(|item| target(&read(&ada, item, "parent")) == target(&copy))
        .unwrap();
    assert_eq!(read(&ada, &copy, "title"), Value::text("Research"));
    assert_eq!(status(&ada, &copy), "backlog");
    for item in [&copy, &child_copy] {
        for name in [
            "work",
            "assignee",
            "assigned_by",
            "assigned_at",
            "assignment_generation",
            "waiting_until",
        ] {
            assert_eq!(read(&ada, item, name), none(), "the copy has no {name}");
        }
        for name in ["waiting_for", "waiting_on"] {
            assert_eq!(
                read(&ada, item, name),
                Value::text(""),
                "the copy has no {name}"
            );
        }
    }
    assert_eq!(read(&ada, &source, "waiting_on"), Value::text("decision"));
    assert_eq!(work_value(&ada, &source, "folder"), Value::text("old work"));
}

/// A task that lets one piece be in work at once takes no second piece given to an agent while
/// the first is worked.
#[test]
fn a_piece_beyond_what_its_task_allows_is_not_given_to_an_agent() {
    use tilolang_runtime::members::Member;
    let (ada, root) = workspace();
    crate::fixtures::stage_members(
        &ada.host,
        vec![
            Member::person("ada", tilo_actions::policy::Role::Owner),
            tilolang_runtime::members::Member::agent("helper", "ada"),
        ],
        None,
    );
    let parent = task(&ada, &root, "Parent");
    let one = call(
        &ada,
        "add_subtask",
        vec![parent.clone(), Value::text("One")],
    );
    let two = call(
        &ada,
        "add_subtask",
        vec![parent.clone(), Value::text("Two")],
    );
    call(&ada, "set_pieces_at_once", vec![parent, some(int(1))]);
    call(&ada, "session_began", vec![one.clone()]);
    ada.commit();
    let helper = MemberId::agent("helper", "ada");
    let give = |task: &Value| {
        vec![
            task.clone(),
            Value::Opt(Some(Box::new(Value::Actor(Actor::from(helper.clone()))))),
        ]
    };
    assert!(
        refused(&ada, "assign", give(&two)),
        "the second piece waits while the first is in work"
    );
    assert!(
        refused(
            &ada,
            "assign_many",
            vec![
                Value::List(vec![two.clone()]),
                some(Value::Actor(Actor::from(helper.clone())))
            ],
        ),
        "a group assignment must obey the same limit"
    );
    assert!(refused(&ada, "session_began", vec![two.clone()]));
    assert_eq!(read(&ada, &two, "work"), none());
    call(&ada, "check", vec![one]);
    ada.commit();
    call(&ada, "assign", give(&two));
    ada.commit();
    assert_eq!(
        read(&ada, &two, "assignee"),
        some(Value::Actor(Actor::from(helper))),
        "with the first piece through, the second is given"
    );
}

#[test]
fn a_tasks_work_records_its_budget_its_sessions_and_what_stopped_it() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Worked on");
    call(
        &ada,
        "set_budget",
        vec![
            one.clone(),
            some(int(2_000_000)),
            some(int(3_600_000)),
            case(&ada, "BudgetBy", "person"),
        ],
    );
    call(&ada, "session_began", vec![one.clone()]);
    call(
        &ada,
        "session_ended",
        vec![one.clone(), int(500_000), int(60_000)],
    );
    call(
        &ada,
        "stop",
        vec![
            one.clone(),
            case(&ada, "StoppedWhy", "budget"),
            Value::text("two sessions"),
        ],
    );
    ada.commit();
    match read(&ada, &one, "work") {
        Value::Opt(Some(held)) => match *held {
            Value::Rec(_) => {
                assert_eq!(
                    field(&ada, &held, "Work", "sessions"),
                    Some(int(1)),
                    "one session counted"
                );
                assert_eq!(
                    field(&ada, &held, "Work", "spent_micros"),
                    Some(int(500_000))
                );
                assert_eq!(field(&ada, &held, "Work", "worked_ms"), Some(int(60_000)));
                assert_eq!(field(&ada, &held, "Work", "lost"), Some(int(1)));
                match field(&ada, &held, "Work", "stopped") {
                    Some(Value::Opt(Some(_))) => {}
                    other => panic!("what stopped it is kept: {other:?}"),
                }
            }
            other => panic!("the work is a record: {other:?}"),
        },
        other => panic!("the work is kept: {other:?}"),
    }
}

#[test]
fn an_imported_issue_keeps_its_origin_and_imports_once() {
    let (ada, root) = workspace();
    let origin = call(
        &ada,
        "add_origin",
        vec![
            root.clone(),
            Value::text("Mia"),
            Value::text("GitHub"),
            Value::text(""),
            Value::text("https://example.test/issues/7"),
            Value::text("7"),
            none(),
            none(),
        ],
    );
    let made = call(
        &ada,
        "import_issue",
        vec![
            origin.clone(),
            Value::text("Fix the printer"),
            Value::text("7"),
            case(&ada, "Status", "todo"),
        ],
    );
    assert_eq!(read(&ada, &made, "title"), Value::text("Fix the printer"));
    match read(&ada, &made, "origin") {
        Value::Opt(Some(held)) => {
            // The origin is a resource of the workspace: the task refers to it.
            let Value::Ref(held) = *held else {
                panic!("the origin the task names: {held:?}");
            };
            assert_eq!(
                read(&ada, &Value::Ref(held), "reference"),
                some(Value::text("7"))
            );
        }
        other => panic!("its origin is kept: {other:?}"),
    }
    assert_eq!(
        read(&ada, &made, "url"),
        some(Value::text("https://example.test/issues/7"))
    );
    let again = call(
        &ada,
        "import_issue",
        vec![
            origin,
            Value::text("Fix the printer"),
            Value::text("7"),
            case(&ada, "Status", "todo"),
        ],
    );
    assert_eq!(
        listed(&ada, &root, "items").len(),
        1,
        "importing it again makes none"
    );
    assert_eq!(
        target_id(&again),
        target_id(&made),
        "and answers the task it made"
    );
}

fn target_id(value: &Value) -> Option<String> {
    match value {
        Value::Ref(r) => Some(r.target.id_string()),
        _ => None,
    }
}

#[test]
fn files_import_as_tasks_and_again_only_once() {
    let (ada, _root) = workspace();
    let file = Value::File(Rc::new(FileValue::new(
        "letter.eml",
        "message/rfc822",
        120,
        "content-2",
    )));
    let made = call(
        &ada,
        "import_files",
        vec![Value::List(vec![file.clone()]), none()],
    );
    let Value::List(made) = made else {
        panic!("the made tasks")
    };
    assert_eq!(made.len(), 1);
    assert_eq!(read(&ada, &made[0], "title"), Value::text("letter.eml"));
    let again = call(&ada, "import_files", vec![Value::List(vec![file]), none()]);
    let Value::List(again) = again else {
        panic!("the made tasks")
    };
    assert!(again.is_empty(), "the same file imports once");
    assert_eq!(items(&ada).len(), 1);
}

#[test]
fn a_projects_page_shows_its_people() {
    let (ada, root) = workspace();
    let made = plan(&ada, &root, "Launch");
    call(
        &ada,
        "involve",
        vec![made.clone(), Value::text("Bo"), Value::text("")],
    );
    ada.commit();
    let view = project_page(&ada, &made);
    let shown = format!("{:?}", view.tree());
    assert!(
        shown.contains("Bo"),
        "the project's people are on its page: {shown}"
    );
}

/// Remove beside someone on a project's page takes them off it: the page shows the others, and
/// says so once nobody is left.
#[test]
fn a_person_removed_from_a_projects_page_leaves_it() {
    let (ada, root) = workspace();
    let made = plan(&ada, &root, "Move flat");
    for (name, role) in [("Mia", "mover"), ("Bo", "packer")] {
        call(
            &ada,
            "involve",
            vec![made.clone(), Value::text(name), Value::text(role)],
        );
    }
    ada.commit();
    let remove_first = |ada: &Replica| {
        let view = project_page(ada, &made);
        let tree = view.tree();
        let remove = tree
            .of_kind("ui.Button")
            .into_iter()
            .find(|b| b.props.get("label") == Some(&Value::text("Remove")))
            .expect("each person has a Remove beside them")
            .key
            .clone();
        view.fire(&remove, "press").expect("Remove runs");
        ada.commit();
    };
    remove_first(&ada);
    let shown = format!("{:?}", project_page(&ada, &made).tree());
    assert!(!shown.contains("Mia"), "Mia is off the page: {shown}");
    assert!(shown.contains("Bo"), "Bo stays on it: {shown}");
    assert_eq!(listed(&ada, &made, "people").len(), 1);
    remove_first(&ada);
    let shown = format!("{:?}", project_page(&ada, &made).tree());
    assert!(
        shown.contains("Nobody yet."),
        "the page says nobody is left: {shown}"
    );
}

/// A project's page, drawn: what it is, who is involved in it and what each of them does, the
/// work that goes towards it, and the documents that work names.
fn project_page(ada: &Replica, project: &Value) -> tilolang_runtime::ViewInstance {
    let view_id = ada.view_id(APP, "project_page");
    ada.host
        .runtime()
        .open_view(
            &crate::fixtures::person(&ada.name),
            &view_id,
            vec![project.clone()],
        )
        .unwrap()
}

#[test]
fn a_projects_page_says_what_each_person_does_and_the_work_that_goes_towards_it() {
    let (ada, root) = workspace();
    let made = plan(&ada, &root, "Launch");
    ada.commit();
    let shown = format!("{:?}", project_page(&ada, &made).tree());
    assert!(
        shown.contains("Nobody yet."),
        "a project nobody is involved in says so: {shown}"
    );

    let post = call(
        &ada,
        "add_to",
        vec![made.clone(), Value::text("Write the launch post"), none()],
    );
    let step = call(
        &ada,
        "add_subtask",
        vec![post.clone(), Value::text("Outline")],
    );
    // The step works towards the project through the task it stands under, without naming it.
    call(&ada, "unfile", vec![step]);
    call(
        &ada,
        "involve",
        vec![made.clone(), Value::text("Bo"), Value::text("writes it")],
    );
    ada.commit();
    // A note that names the work is a document the project holds, read from the workspace's
    // links, never a copy kept on the project.
    let Value::Ref(post_at) = &post else {
        panic!("a task: {post:?}")
    };
    let (mark, title) = tilolang_tilo::instance::link_of(&ada.host, &post_at.target);
    let to_post =
        tilolang_runtime::rich::Reference::of_mark(&mark).expect("a reference to the task");
    let mut body = tilolang_runtime::rich::RichValue::from_text("The plan of ");
    body.push_reference(&title, &to_post);
    let notebook = Value::resource(&ada.host.root_of("so.tilo.notes").unwrap());
    let note = ada.call(
        "so.tilo.notes",
        "new_note",
        vec![notebook, Value::text("The launch plan")],
    );
    ada.commit();
    let Value::Ref(note_at) = &note else {
        panic!("a note: {note:?}")
    };
    let mut written = ada.host.open_resource(&note_at.target, None).unwrap();
    written.poll_patches().unwrap();
    let editor = key_of(&written, "ui.BlockEditor", &|_| true);
    written
        .edit(&editor, &Value::Rich(body))
        .expect("the note's body edits");
    written.poll_patches().unwrap();
    ada.commit();

    let shown = format!("{:?}", project_page(&ada, &made).tree());
    for wanted in [
        "writes it",
        "Outline",
        "The launch plan",
        "Nothing works towards this yet.",
    ] {
        if wanted == "Nothing works towards this yet." {
            assert!(
                !shown.contains(wanted),
                "the project holds work, so it does not say it holds none: {shown}"
            );
        } else {
            assert!(
                shown.contains(wanted),
                "the project's page shows {wanted}: {shown}"
            );
        }
    }
}

#[test]
fn a_task_page_shows_its_number_and_its_status() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Shown");
    call(
        &ada,
        "set_status",
        vec![one.clone(), case(&ada, "Status", "in_review"), int(0)],
    );
    ada.commit();
    let view_id = ada
        .host
        .package(APP)
        .unwrap()
        .meta
        .views
        .iter()
        .find(|view| view.name == "task_page")
        .unwrap()
        .id
        .clone();
    let view = ada
        .host
        .runtime()
        .open_view(
            &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            &view_id,
            vec![one],
        )
        .unwrap();
    let shown = format!("{:?}", view.tree());
    assert!(shown.contains("Shown"), "the page shows its title: {shown}");
    assert!(shown.contains("#1"), "and its number: {shown}");
}

/// The shared window bar carries the project name and actions across views.
/// A second title row would take space from the description on a narrow page.
#[test]
fn a_project_page_keeps_rename_and_view_switching_in_one_bar() {
    let (ada, root) = workspace();
    let made = plan(&ada, &root, "Launch");
    ada.commit();
    let Value::Ref(at) = &made else {
        panic!("a resource: {made:?}")
    };
    let mut view = ada.host.open_resource(&at.target, None).unwrap();
    view.poll_patches().unwrap();
    let tabs = key_of(&view, "ui.ViewTabs", &|_| true);
    let pages = view.tree().of_kind("ui.Segment").len();
    let mut found = None;
    for index in 0..pages {
        view.fire_with(
            &tabs,
            "change",
            Some(&Value::Int(i64::try_from(index).unwrap_or(i64::MAX))),
        )
        .unwrap();
        view.poll_patches().unwrap();
        let page = view
            .tree()
            .of_kind("ui.TextInput")
            .iter()
            .any(|input| input.props.get("placeholder") == Some(&Value::text("Add someone")));
        if page {
            found = Some(index);
            break;
        }
    }
    assert!(
        found.is_some(),
        "the project's page among the window's {pages} views"
    );
    let tree = view.tree();
    assert_eq!(tree.of_kind("ui.ViewTabs").len(), 1);
    assert!(
        tree.of_kind("ui.TextInput")
            .iter()
            .all(|input| input.props.get("title") != Some(&Value::Bool(true))),
        "the page does not repeat the window title"
    );
    for label in ["Rename…", "Delete project"] {
        assert!(
            tree.of_kind("ui.Button").iter().any(|item| {
                item.props.get("label") == Some(&Value::text(label))
                    && item.props.get("in_menu") == Some(&Value::Bool(true))
            }),
            "the window menu offers {label}"
        );
    }
}

/// The row that holds `key`, as the nearest one over it: what stands beside the node a page
/// shows reads off it.
fn row_holding<'a>(
    node: &'a tilolang_runtime::UiNode,
    key: &str,
) -> Option<&'a tilolang_runtime::UiNode> {
    if node.kind == "row" && node.children.iter().any(|child| child.key == key) {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| row_holding(child, key))
}

/// The number a task has stands with its facts, beside the pickers, not alone on a line under
/// its title where a narrow page wraps it there.
#[test]
fn a_task_pages_number_stands_with_its_facts() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Shown");
    ada.commit();
    let view = crate::tasks::task_page(&ada, &one);
    let number = view
        .tree()
        .of_kind("ui.Text")
        .into_iter()
        .find(|node| {
            node.props.get("value") == Some(&Value::text("#1"))
                || node.props.get("label") == Some(&Value::text("#1"))
        })
        .expect("the page shows its number");
    let facts = row_holding(view.tree(), &number.key).expect("the number stands in a row");
    assert!(
        !facts.of_kind("ui.MenuButton").is_empty(),
        "the number stands with the task's facts: {facts:#?}"
    );
}

/// A task's page offers one person to pick: its assignee. The hand that gave a task to an agent
/// is the app's bookkeeping, so it takes no second "No one" picker beside the first.
#[test]
fn a_task_page_offers_one_person_to_pick() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Shown");
    ada.commit();
    let view = crate::tasks::task_page(&ada, &one);
    let pickers = view.tree().of_kind("ui.PersonField");
    assert_eq!(pickers.len(), 1, "one person to pick: {:#?}", view.tree());
}

/// The page of a task keeps every command it offers behind the "…" beside its title: the host
/// reads what the task's type declares, so the page names them without the view drawing them.
#[test]
fn the_task_page_offers_the_tasks_commands_beside_its_title() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Shown");
    ada.commit();
    let view_id = ada
        .host
        .package(APP)
        .unwrap()
        .meta
        .views
        .iter()
        .find(|view| view.name == "task_page")
        .unwrap()
        .id
        .clone();
    let view = ada
        .host
        .runtime()
        .open_view(
            &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            &view_id,
            vec![one],
        )
        .unwrap();
    let more = view
        .tree()
        .of_kind("ui.MenuButton")
        .into_iter()
        .find(|node| node.key.ends_with("~more"))
        .unwrap_or_else(|| {
            panic!(
                "the page keeps its commands behind a \"…\": {:#?}",
                view.tree()
            )
        });
    let commands: Vec<String> = more
        .of_kind("ui.MenuItem")
        .into_iter()
        .filter_map(|item| match item.props.get("label") {
            Some(Value::Text(label)) => Some(label.clone()),
            _ => None,
        })
        .collect();
    for wanted in ["Complete", "Today", "Tomorrow", "No date", "High", "Delete"] {
        assert!(
            commands.iter().any(|command| command == wanted),
            "the page offers {wanted}: {commands:?}"
        );
    }
    assert!(
        commands.iter().any(|command| command.starts_with("Assign")),
        "the page offers the command that asks who does it: {commands:?}"
    );
}

#[test]
fn labels_are_given_to_one_task_and_to_a_group() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "One");
    let two = task(&ada, &root, "Two");
    call(&ada, "label", vec![one.clone(), Value::text("bug")]);
    call(
        &ada,
        "label_many",
        vec![
            Value::List(vec![one.clone(), two.clone()]),
            Value::text("office"),
        ],
    );
    ada.commit();
    let labels = |at: &Value| match read(&ada, at, "labels") {
        Value::List(names) => names
            .into_iter()
            .map(|name| match name {
                Value::Text(name) => name,
                other => panic!("a label: {other:?}"),
            })
            .collect::<Vec<_>>(),
        other => panic!("labels read a list: {other:?}"),
    };
    assert_eq!(labels(&one), ["bug", "office"]);
    assert_eq!(labels(&two), ["office"], "the group gets its label too");
    call(&ada, "unlabel", vec![one.clone(), Value::text("bug")]);
    assert_eq!(labels(&one), ["office"]);
}

#[test]
fn a_subtask_opens_a_closed_parent_and_moves_out_again() {
    let (ada, root) = workspace();
    let parent = task(&ada, &root, "Parent");
    call(
        &ada,
        "set_status",
        vec![parent.clone(), case(&ada, "Status", "done"), int(0)],
    );
    let child = call(
        &ada,
        "add_subtask",
        vec![parent.clone(), Value::text("Child")],
    );
    ada.commit();
    assert_eq!(
        status(&ada, &parent),
        "todo",
        "a closed task with work under it opens"
    );
    assert_eq!(
        status(&ada, &child),
        "todo",
        "and the step added under it is work to do"
    );
    call(&ada, "outdent", vec![child.clone()]);
    assert_eq!(
        read(&ada, &child, "parent"),
        none(),
        "it stands at the top again"
    );
}

#[test]
fn a_scheduled_task_can_leave_a_project_without_moving_to_the_inbox() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Confirm the delivery");
    let project = plan(&ada, &root, "Launch");
    call(&ada, "due_tomorrow", vec![one.clone()]);
    ada.commit();
    let due = read(&ada, &one, "due");
    let mut view = crate::tasks::task_page(&ada, &one);
    for (button, label) in [("Project", "No project"), ("Remind", "No reminder")] {
        let item = view
            .tree()
            .of_kind("ui.MenuButton")
            .into_iter()
            .find(|item| item.props.get("label") == Some(&Value::text(button)))
            .unwrap_or_else(|| panic!("the task offers {button}"))
            .of_kind("ui.MenuItem")
            .into_iter()
            .find(|item| item.props.get("label") == Some(&Value::text(label)))
            .unwrap_or_else(|| panic!("the task offers {label}"));
        assert_eq!(
            item.props.get("checked"),
            Some(&Value::Bool(true)),
            "{:?}",
            item.props
        );
        assert_eq!(item.props.get("disabled"), Some(&Value::Bool(true)));
    }
    for (label, expected) in [("Launch", target(&project)), ("No project", None)] {
        let key = key_of(&view, "ui.MenuItem", &|item| {
            item.props.get("label") == Some(&Value::text(label))
                && item.props.get("disabled") != Some(&Value::Bool(true))
        });
        view.fire_with(&key, "choose", None).unwrap();
        ada.commit();
        view.poll_patches().unwrap();
        assert_eq!(target(&read(&ada, &one, "project")), expected);
        assert_eq!(read(&ada, &one, "due"), due);
    }
}

#[test]
fn a_scheduled_task_keeps_one_time_and_shows_the_estimate_chosen_on_a_phone() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Confirm the delivery");
    call(
        &ada,
        "set_time",
        vec![
            one.clone(),
            Value::some(Value::text("2026-11-18T17:15:00Z")),
        ],
    );
    ada.commit();
    let mut view = crate::tasks::task_page(&ada, &one);
    for (index, width) in [20., 60., 22.].into_iter().enumerate() {
        view.set_space("", tilolang_runtime::Space::from_rem(width, 40.));
        view.poll_patches().unwrap();
        let times = view.tree().of_kind("ui.Button").into_iter().filter(|button| {
            matches!(button.props.get("label"), Some(Value::Text(text)) if text.contains(":15"))
        }).count();
        assert_eq!(times, 1, "scheduled time at {width} rem");
        if index == 0 {
            let choice = key_of(&view, "ui.MenuItem", &|item| {
                item.props.get("label") == Some(&Value::text("3"))
            });
            view.fire_with(&choice, "choose", None).unwrap();
            ada.commit();
            view.poll_patches().unwrap();
        }
        assert!(view.tree().of_kind("ui.MenuButton").iter().any(|button| {
            button.props.get("label") == Some(&Value::text("3 points"))
                && button.props.get("icon_only") != Some(&Value::Bool(true))
        }));
    }
}

#[test]
fn a_days_presets_and_a_reminder_move_with_the_task() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Due soon");
    call(&ada, "due_tomorrow", vec![one.clone()]);
    assert_eq!(read(&ada, &one, "due"), some(Value::text("2026-10-30")));
    call(&ada, "due_clear", vec![one.clone()]);
    assert_eq!(read(&ada, &one, "due"), none());
    call(
        &ada,
        "remind_at",
        vec![one.clone(), Value::text("2026-10-29T12:00:00Z")],
    );
    assert_eq!(
        read(&ada, &one, "remind"),
        some(Value::text("2026-10-29T12:00:00Z"))
    );
    call(&ada, "remind_clear", vec![one.clone()]);
    assert_eq!(read(&ada, &one, "remind"), none());
}

#[test]
fn priorities_are_set_and_cleared() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Ranked");
    call(&ada, "set_priority_high", vec![one.clone()]);
    assert_eq!(case_name(&ada, &read(&ada, &one, "priority")), "high");
    call(&ada, "set_priority_none", vec![one.clone()]);
    assert_eq!(case_name(&ada, &read(&ada, &one, "priority")), "none");
}

#[test]
fn duplicating_copies_the_subtree_and_deleting_takes_it() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "One");
    let _ = call(
        &ada,
        "add_subtask",
        vec![one.clone(), Value::text("Under it")],
    );
    ada.commit();
    let copy = call(&ada, "duplicate", vec![one.clone()]);
    assert_eq!(items(&ada).len(), 4, "the task and both tasks under it");
    assert_ne!(copy, one);
    call(&ada, "remove", vec![copy]);
    assert_eq!(items(&ada).len(), 2, "its subtree goes with it");
}

#[test]
fn a_tasks_note_is_written_in_notes_made_from_the_task() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Write me down");
    let _note = call(&ada, "write_note", vec![one]);
    ada.commit();
    let notebook = ada.host.root_of("so.tilo.notes").unwrap();
    let held = ada
        .host
        .runtime()
        .read(&notebook, "notes")
        .expect("the notebook reads");
    let Value::List(notes) = held else {
        panic!("the notebook lists its notes")
    };
    assert_eq!(notes.len(), 1, "one note holds the task's words");
    let _ = notes;
}

#[test]
fn the_home_window_offers_every_place_and_each_label_in_use() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Labelled");
    call(&ada, "label", vec![one, Value::text("bug")]);
    ada.commit();
    let view = ada.view(APP);
    let items: Vec<String> = view
        .tree()
        .of_kind("ui.NavItem")
        .iter()
        .filter_map(|node| match node.props.get("label") {
            Some(Value::Text(label)) => Some(label.clone()),
            _ => None,
        })
        .collect();
    for place in [
        "Tasks",
        "Inbox",
        "Today",
        "Upcoming",
        "Todos",
        "Nobody yet",
        "Agent work",
        "Waiting",
        "Done",
    ] {
        assert!(
            items.iter().any(|label| label == place),
            "{place} is a place: {items:?}"
        );
    }
    assert!(
        items.iter().any(|label| label == "bug"),
        "a label in use is a place: {items:?}"
    );
}

#[test]
fn a_waits_place_pieces_and_the_task_page_are_kept() {
    let (ada, root) = workspace();
    let one = task(&ada, &root, "Pieces");
    call(
        &ada,
        "set_place",
        vec![
            one.clone(),
            Value::text("files/the-work"),
            Value::text("notes/the-work"),
        ],
    );
    call(&ada, "set_pieces_at_once", vec![one.clone(), some(int(3))]);
    call(
        &ada,
        "wait",
        vec![
            one.clone(),
            Value::text("the pieces"),
            none(),
            case(&ada, "WaitKind", "pieces"),
            Value::text("automation-1"),
        ],
    );
    ada.commit();
    match read(&ada, &one, "work") {
        Value::Opt(Some(held)) => {
            assert_eq!(
                field(&ada, &held, "Work", "folder"),
                Some(Value::text("files/the-work"))
            );
            assert_eq!(
                field(&ada, &held, "Work", "pieces_at_once"),
                Some(some(int(3)))
            );
        }
        other => panic!("the work is kept: {other:?}"),
    }
    let view_id = ada
        .host
        .package(APP)
        .unwrap()
        .meta
        .views
        .iter()
        .find(|view| view.name == "task_page")
        .unwrap()
        .id
        .clone();
    let view = ada
        .host
        .runtime()
        .open_view(
            &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            &view_id,
            vec![one],
        )
        .unwrap();
    let shown = format!("{:?}", view.tree());
    assert!(
        shown.contains("files/the-work"),
        "the page says where its work is: {shown}"
    );
    assert!(
        view.tree()
            .of_kind("ui.RichInput")
            .iter()
            .any(|node| { node.props.get("placeholder") == Some(&Value::text("Add a comment")) })
            && !view
                .tree()
                .of_kind("ui.Section")
                .iter()
                .any(|node| { node.props.get("title") == Some(&Value::text("Discussion")) }),
        "an empty thread offers the first comment without a heading: {shown}"
    );
}

#[test]
fn a_subtask_typed_in_one_burst_is_one_task_with_the_whole_words() {
    let (ada, root) = workspace();
    let parent = task(&ada, &root, "Parent");
    ada.commit();
    let view_id = ada
        .host
        .package(APP)
        .unwrap()
        .meta
        .views
        .iter()
        .find(|view| view.name == "task_page")
        .unwrap()
        .id
        .clone();
    let mut view = ada
        .host
        .runtime()
        .open_view(
            &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            &view_id,
            vec![parent.clone()],
        )
        .unwrap();
    view.poll_patches().unwrap();
    let entry = crate::tasks::key_of(&view, "ui.TextInput", &|node| {
        node.props.get("placeholder") == Some(&Value::text("Add a subtask"))
    });
    // A burst arrives as one change: the field makes the step with the whole of it.
    view.fire_with(&entry, "begin", Some(&Value::text("Buy milk")))
        .unwrap();
    ada.commit();
    view.poll_patches().unwrap();
    let under = |ada: &Replica| -> Vec<String> {
        items(ada)
            .into_iter()
            .filter(|t| target(&read(ada, t, "parent")) == target(&parent))
            .map(|t| match read(ada, &t, "title") {
                Value::Text(title) => title,
                other => panic!("a title: {other:?}"),
            })
            .collect()
    };
    assert_eq!(
        under(&ada),
        ["Buy milk"],
        "one step, holding the whole burst, not its first letter"
    );
    // The field edits the record from then on: emptied, and left, the step goes.
    view.edit(&entry, &Value::text("")).unwrap();
    ada.commit();
    view.poll_patches().unwrap();
    view.fire_with(&entry, "blur", None).unwrap();
    ada.commit();
    assert!(
        under(&ada).is_empty(),
        "a step left empty is taken away: {:?}",
        under(&ada)
    );
}
