//! A task marked done in the Tasks window is done in what the workspace publishes: the app's own
//! read, asked through the action API every device, member and agent uses, holds the new status.
//!
//! The window's box runs the app's action in the instance; what the rest of the workspace sees is
//! the resource the app publishes and the read action over it. A done change that never reaches
//! that read is one no other device or member would ever see, however finished the task looks on
//! the screen it was completed on.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test fixtures: a failed step is the assertion, and the device lives until the \
              session ends"
)]

use serde_json::{Value, json};

use crate::common::people::{Device, Person, target};

/// The app whose task is completed.
const TASKS: &str = "so.tilo.tasks";
/// What the person writes down to do.
const TASK: &str = "Buy milk";

/// Install Tasks in `device`'s store, as a device the person installed it on has it: the package
/// this run built, opened on an empty list as a person's own Tasks starts.
fn install(device: &Device) {
    let built = crate::common::dev_apps::install_named(&device.store(), &[TASKS]);
    assert_eq!(built, [TASKS], "{} installs Tasks", device.label);
    crate::common::dev_apps::install_runtimes(&device.store().join("runtimes"));
}

use crate::common::helpers::device_wait_drawn as wait_drawn;

use crate::common::helpers::device_click_target as click;

/// Whether the `status` of a task anywhere in `value` says done, as a read of the app's records
/// writes it: the case's name, as the runtime projects a record's enum.
fn holds_done(value: &Value) -> bool {
    let case = |status: &Value| {
        status.as_str() == Some("done")
            || status.get("variant").and_then(Value::as_str) == Some("done")
    };
    match value {
        Value::Object(fields) => {
            if fields.get("status").is_some_and(case) {
                return true;
            }
            fields.values().any(holds_done)
        }
        Value::Array(items) => items.iter().any(holds_done),
        _ => false,
    }
}

/// The `status` and `done` every task in `value` holds, for a failure to say what a read showed.
fn tasks_in(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            if let (Some(title), Some(status)) = (
                fields.get("title").and_then(Value::as_str),
                fields.get("status"),
            ) {
                found.push(format!(
                    "{title}: status {status}, done {}",
                    fields.get("done").cloned().unwrap_or(Value::Null)
                ));
            }
            for nested in fields.values() {
                tasks_in(nested, found);
            }
        }
        Value::Array(items) => {
            for nested in items {
                tasks_in(nested, found);
            }
        }
        _ => {}
    }
}

/// A person writes a task down in the window its app draws, marks it done with the box beside it,
/// and the workspace's read of the app's records holds it done: what another device or member
/// asks for sees the change.
#[test]
fn a_task_marked_done_in_its_window_is_done_in_what_the_workspace_publishes() {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    install(&device);
    device.start();
    device.open(TASKS);
    device.wait_for_window(TASKS);

    // A task written into the entry the list opens on: today's, where the window stands.
    let entry = wait_drawn(&device, "New task for today");
    click(&device, &entry);
    device.type_text(TASK);
    let answer = device.ask(&json!({"op": "key", "key": "Enter"}));
    assert!(
        answer.get("error").is_none(),
        "{} presses Enter: {answer}",
        device.label
    );
    wait_drawn(&device, TASK);

    // Click the drawn box just as we clicked the entry. Activating it by
    // name would ask as a program and could require the person's approval.
    let checkbox = wait_drawn(&device, &format!("Mark {TASK} done"));
    click(&device, &checkbox);

    // Every read the app publishes, asked as the person is, the way the walk reads it back: one
    // of them holds the task done.
    let deadline = tilo_test_env::hang_deadline();
    let mut tried: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    loop {
        tried.clear();
        seen.clear();
        for row in device.actions().into_iter().filter(|row| {
            row.app_id == TASKS
                && row
                    .action
                    .as_ref()
                    .is_some_and(|action| action.address.action == "read")
        }) {
            let resource = row
                .action
                .as_ref()
                .map_or_else(String::new, |action| action.address.resource.clone());
            // Each read is bound to the resource it is published on: the root's answers the
            // document with the tasks it holds, a row's the task itself.
            let read = device.act_wait(&target(&row), &json!({}));
            if holds_done(&read) {
                return;
            }
            tasks_in(&read, &mut seen);
            tried.push(format!("{resource}: {read}"));
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no read of {TASKS} holds {TASK} done after its box was pressed\n\
             tasks the reads show: {seen:?}\n\
             reads: {tried:?}\n{}",
            device.diagnostic()
        );
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}
