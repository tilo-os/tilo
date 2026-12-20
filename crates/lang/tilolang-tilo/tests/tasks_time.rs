//! A task's moment and its reminder: setting the time of day it is due at moves the reminder
//! that was set for the old moment with it, and a task with no day made a moment is due on the
//! day the moment names.

use tilolang_runtime::Value;

use crate::fixtures::Replica;
use crate::tasks::{call, create, read, workspace};

/// The moment a task holds in `field`, as its page reads it.
fn moment(r: &Replica, task: &Value, field: &str) -> Option<String> {
    match read(r, task, field) {
        Value::Opt(Some(held)) => match *held {
            Value::Text(at) => Some(at),
            other => panic!("a moment: {other:?}"),
        },
        Value::Opt(None) => None,
        other => panic!("a moment: {other:?}"),
    }
}

/// "Actually make it seven": a task made a later time of day keeps its reminder, which was set
/// for the old moment, on the new one; the day it is due stays.
#[test]
fn a_task_made_a_later_time_takes_its_reminder_with_its_moment() {
    let (ada, root) = workspace();
    let made = call(&ada, "new_task", create(&root, "Call mum"));
    call(
        &ada,
        "schedule",
        vec![made.clone(), Value::some(Value::text("2026-11-18"))],
    );
    call(
        &ada,
        "set_time",
        vec![
            made.clone(),
            Value::some(Value::text("2026-11-18T17:00:00Z")),
        ],
    );
    call(
        &ada,
        "remind_at",
        vec![made.clone(), Value::text("2026-11-18T17:00:00Z")],
    );
    ada.commit();
    call(
        &ada,
        "set_time",
        vec![
            made.clone(),
            Value::some(Value::text("2026-11-18T19:00:00Z")),
        ],
    );
    assert_eq!(
        moment(&ada, &made, "at").as_deref(),
        Some("2026-11-18T19:00:00Z"),
        "the moment it was made"
    );
    assert_eq!(
        moment(&ada, &made, "remind").as_deref(),
        Some("2026-11-18T19:00:00Z"),
        "the reminder that was set for the old moment moved with it"
    );
    assert_eq!(
        read(&ada, &made, "due"),
        Value::some(Value::text("2026-11-18")),
        "the day it is due stays"
    );
}

/// A task with no day made a moment is due on the day the moment names: a time of day is always
/// a task's moment on a day, never one with none.
#[test]
fn a_task_with_no_day_made_a_moment_is_due_on_that_day() {
    let (ada, root) = workspace();
    let made = call(&ada, "new_task", create(&root, "Call mum"));
    ada.commit();
    assert_eq!(read(&ada, &made, "due"), Value::none(), "it names no day");
    call(
        &ada,
        "set_time",
        vec![
            made.clone(),
            Value::some(Value::text("2026-11-18T19:00:00Z")),
        ],
    );
    assert_eq!(
        moment(&ada, &made, "at").as_deref(),
        Some("2026-11-18T19:00:00Z"),
        "its moment"
    );
    assert_eq!(
        read(&ada, &made, "due"),
        Value::some(Value::text("2026-11-18")),
        "the day the moment names"
    );
}

#[test]
fn clearing_either_way_then_scheduling_cannot_restore_a_stale_due_moment() {
    let (ada, root) = workspace();
    for clear in ["due_clear", "schedule"] {
        let task = call(&ada, "new_task", create(&root, "Collect the lights"));
        let at = Value::some(Value::text("2025-12-22T12:30:00Z"));
        call(&ada, "set_time", vec![task.clone(), at.clone()]);
        let reminder = Value::text("2025-12-21T09:00:00Z");
        call(&ada, "remind_at", vec![task.clone(), reminder.clone()]);
        ada.commit();
        let mut args = vec![task.clone()];
        if clear == "schedule" {
            args.push(Value::none());
        }
        call(&ada, clear, args);
        ada.commit();
        assert_eq!(read(&ada, &task, "due"), Value::none());
        assert_eq!(read(&ada, &task, "at"), Value::none());
        assert_eq!(read(&ada, &task, "remind"), Value::some(reminder));
        let day = Value::some(Value::text("2025-12-24"));
        call(&ada, "schedule", vec![task.clone(), day.clone()]);
        ada.commit();
        assert_eq!(read(&ada, &task, "due"), day);
        assert_eq!(read(&ada, &task, "at"), Value::none());
        call(&ada, "set_time", vec![task.clone(), at]);
        assert_eq!(
            moment(&ada, &task, "at").as_deref(),
            Some("2025-12-24T12:30:00Z")
        );
    }
}

#[test]
fn an_explicit_time_names_the_workspace_day_and_moves_with_it() {
    use crate::tasks::APP;
    use tilolang_tilo::meta::MetaExt as _;
    use tilolang_tilo::publish::PlanRequest;

    let (ada, root) = workspace();
    let untouched = call(&ada, "new_task", create(&root, "Count chairs"));
    let meta = ada.host.package(APP).unwrap().meta;
    for input in ["2025-12-23T01:15:00+05:30", "2025-12-22T15:45:00-04:00"] {
        let task = call(&ada, "new_task", create(&root, "Close the hall"));
        let Value::Ref(at) = &task else {
            panic!("a task")
        };
        ada.carry_out(&PlanRequest {
            app: APP,
            kind: &meta.kind_of("Task"),
            action_id: &crate::fixtures::action_id(&meta, "set_time"),
            resource: Some(&at.target.id_string()),
            args: &serde_json::Map::from_iter([("at".to_owned(), serde_json::json!(input))]),
            caller: None,
            from: None,
        })
        .unwrap();
        ada.commit();
        assert_eq!(
            read(&ada, &task, "due"),
            Value::some(Value::text("2025-12-22"))
        );
        let day = Value::some(Value::text("2025-12-24"));
        ada.carry_out(&PlanRequest {
            app: APP,
            kind: &meta.kind_of("Task"),
            action_id: tilolang_tilo::action::EDIT_TEXT_ACTION,
            resource: Some(&at.target.id_string()),
            args: &serde_json::Map::from_iter([
                ("field".to_owned(), serde_json::json!("due")),
                ("value".to_owned(), serde_json::json!("2025-12-24")),
            ]),
            caller: None,
            from: None,
        })
        .unwrap();
        let mut args = create(&root, "Return the lights");
        args[3] = day.clone();
        args[4] = Value::some(Value::text("2025-12-22T19:45:00Z"));
        let other = call(&ada, "new_task", args);
        ada.commit();
        for item in [task, other] {
            assert_eq!(read(&ada, &item, "due"), day);
            assert_eq!(
                moment(&ada, &item, "at").as_deref(),
                Some("2025-12-24T19:45:00Z")
            );
        }
    }
    assert_eq!(read(&ada, &untouched, "due"), Value::none());
    assert_eq!(read(&ada, &untouched, "at"), Value::none());
}

#[test]
fn a_time_alone_uses_the_local_day_and_keeps_the_local_hour_when_moved() {
    let (ada, root) = workspace();
    ada.host.set_zone(|| 9 * 3600);
    // 19:45 UTC is already 04:45 the following day in Tokyo.
    let mut args = create(&root, "Open the hall");
    args[4] = Value::some(Value::text("2025-12-22T19:45:00Z"));
    let task = call(&ada, "new_task", args);
    ada.commit();
    assert_eq!(moment(&ada, &task, "due").as_deref(), Some("2025-12-23"));
    assert_eq!(
        moment(&ada, &task, "at").as_deref(),
        Some("2025-12-22T19:45:00Z")
    );
    call(
        &ada,
        "schedule",
        vec![task.clone(), Value::some(Value::text("2025-12-24"))],
    );
    ada.commit();
    assert_eq!(moment(&ada, &task, "due").as_deref(), Some("2025-12-24"));
    assert_eq!(
        moment(&ada, &task, "at").as_deref(),
        Some("2025-12-23T19:45:00Z")
    );
}

#[test]
fn no_date_keeps_a_matching_reminder_but_no_time_clears_it() {
    let (ada, root) = workspace();
    let when = "2026-11-18T17:00:00Z";
    for clear_date in [true, false] {
        let task = call(&ada, "new_task", create(&root, "Collect the lanterns"));
        call(
            &ada,
            "set_time",
            vec![task.clone(), Value::some(Value::text(when))],
        );
        call(&ada, "remind_at", vec![task.clone(), Value::text(when)]);
        ada.commit();
        assert_eq!(moment(&ada, &task, "at").as_deref(), Some(when));
        assert_eq!(moment(&ada, &task, "remind").as_deref(), Some(when));
        if clear_date {
            call(&ada, "due_clear", vec![task.clone()]);
        } else {
            call(&ada, "set_time", vec![task.clone(), Value::none()]);
        }
        ada.commit();
        assert_eq!(read(&ada, &task, "at"), Value::none());
        if clear_date {
            assert_eq!(read(&ada, &task, "due"), Value::none());
            assert_eq!(moment(&ada, &task, "remind").as_deref(), Some(when));
            call(&ada, "remind_clear", vec![task.clone()]);
            ada.commit();
        } else {
            assert_eq!(moment(&ada, &task, "due").as_deref(), Some("2026-11-18"));
        }
        assert_eq!(read(&ada, &task, "remind"), Value::none());
    }
}

#[test]
fn no_date_explains_the_reminder_in_the_first_sentence() {
    use std::sync::Arc;
    use tilolang_tilo::meta::MetaExt as _;
    use tilolang_tilo::publish::{Planner, action_type};

    let (ada, _) = workspace();
    let meta = ada.host.package(crate::tasks::APP).unwrap().meta;
    let clear = meta.actions.iter().find(|a| a.name == "due_clear").unwrap();
    let planner: Arc<dyn Planner> = Arc::new(crate::common::NoPlanner);
    let kind = meta.kind_of("Task");
    let english = action_type(
        &meta,
        &kind,
        clear,
        &planner,
        &tilolang_runtime::SourceWords,
    );
    assert_eq!(english.label, "No date");
    assert_eq!(
        tilo_ui_graph::component::first_line(english.description.as_deref().unwrap()),
        "Clears the due date and time but keeps any reminder."
    );
    let german = tilolang::messages::module_catalogue(include_str!(
        "../../../../apps/tl/tasks/locales/de-DE.ftl"
    ));
    tilo_ui_base::i18n::I18nManager::install(
        "en-US",
        "de-DE",
        &[("en-US", ""), ("de-DE", &german)],
    )
    .unwrap();
    let translated = action_type(&meta, &kind, clear, &planner, &crate::common::ToolkitWords);
    assert_eq!(translated.label, "Kein Datum");
    assert_eq!(
        tilo_ui_graph::component::first_line(translated.description.as_deref().unwrap()),
        "Entfernt Fälligkeitsdatum und Uhrzeit, behält aber die Erinnerung bei."
    );
}
