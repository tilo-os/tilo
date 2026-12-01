//! An agent's step makes a task in Tasks while no Tasks window is open on the person's device:
//! the host runs the package the device installed with no window, the step reaches that instance,
//! and the task is among the app's tasks in the workspace — read there by another device of the
//! person, and shown by the window a person opens afterwards.
//!
//! Nothing opens Tasks first. The step is the agent's own: the workspace's `start` of the closed
//! app runs it without a window and names the instance (`run_windowless`), and Tasks' `new_task`
//! is then delivered to that instance's own published action. The claims are read off the
//! session's own catalogue of the app's resources, off the shell, and off the controls the app's
//! window exposes, never off the step's answer alone.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the devices live \
              until their sessions end"
)]

use std::time::Instant;

use crate::common::people::{
    Device, Person, Site, join_together, shows_window, start_action, target,
};
use serde_json::{Value, json};
use tilo_actions::remote::{CatalogueRow, RemoteActionTarget};
use tilo_server_protocol::workspaces::Role;

/// The app whose task the step makes.
pub(crate) const APP: &str = "so.tilo.tasks";
/// What the kinds of the app's resources start with.
const KINDS: &str = "tl.so.tilo.tasks";
/// The kind a task of the app is published under.
const TASK: &str = "tl.so.tilo.tasks.Task";
/// The task the agent's step makes.
const TITLE: &str = "Book the ferry";

/// The titles of the tasks `device` reads in the workspace's Tasks, each once, in the order its
/// session lists them. A task is known by its kind, whoever publishes it: Tasks' own instance (a
/// window, or one an agent started without one) lists its tasks among its rows, and the session
/// that serves the app's records with no instance running lists them under the board that holds
/// them, as the session's own resources. Every Tasks resource that holds others is read into.
pub(crate) fn titles(device: &Device) -> Vec<String> {
    titles_of(&tasks_rows(device))
}

/// The titles of the tasks among `rows`, each once, in the order they are listed.
fn titles_of(rows: &[(String, CatalogueRow)]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (_, row) in rows {
        if row.resource.kind == TASK && !found.iter().any(|title| title == &row.resource.label) {
            found.push(row.resource.label.clone());
        }
    }
    found
}

/// Every row of Tasks' resources `device` lists, each with the level it was listed under (empty
/// for the top), read down from the top through every Tasks resource that holds others.
fn tasks_rows(device: &Device) -> Vec<(String, CatalogueRow)> {
    let mut rows = Vec::new();
    let mut read: Vec<String> = Vec::new();
    let mut under: Vec<Option<String>> = vec![None];
    while let Some(parent) = under.pop() {
        let listed = match &parent {
            None => device.actions(),
            Some(parent) => device.children(parent),
        };
        for row in listed {
            if !row.resource.kind.starts_with(KINDS) {
                continue;
            }
            if row.has_children && !read.contains(&row.resource.id) {
                read.push(row.resource.id.clone());
                under.push(Some(row.resource.id.clone()));
            }
            rows.push((parent.clone().unwrap_or_default(), row));
        }
    }
    rows
}

/// `rows` of Tasks, one resource a line, for a failure to say what was listed.
fn listed_tasks(rows: &[(String, CatalogueRow)]) -> String {
    let mut lines: Vec<String> = rows
        .iter()
        .map(|(under, row)| {
            format!(
                "  under {under:?}: {} {} {:?} by {} of {} (holds rows: {})",
                row.resource.kind,
                row.resource.id,
                row.resource.label,
                row.provider,
                row.app_id,
                row.has_children
            )
        })
        .collect();
    lines.dedup();
    lines.join("\n")
}

/// Wait until `device` reads a task titled [`TITLE`]. Each look lists every Tasks resource the
/// device offers, a level at a time, and every row of it is decided as the person's: the looks
/// are spaced further apart the longer the task takes, as the suite's other waits are, so they
/// never keep the device's broker from taking the task in.
fn wait_for_the_task(device: &Device) {
    let deadline = tilo_test_env::hang_deadline();
    let mut pause = std::time::Duration::from_millis(10);
    let mut last: Vec<(String, CatalogueRow)> = Vec::new();
    loop {
        // A look the device never answers fails with what it listed last and what it said of
        // content and of Tasks' records too.
        let rows = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tasks_rows(device)))
            .unwrap_or_else(|failed| {
                let why = failed
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| failed.downcast_ref::<&str>().map(|why| (*why).to_owned()))
                    .unwrap_or_default();
                panic!(
                    "{why}\n{} read {:?} last; of Tasks it listed:\n{}\n\
                     what it said of surfaces, content asked for and Tasks' records:\n{}",
                    device.label,
                    titles_of(&last),
                    listed_tasks(&last),
                    said_of_content(device)
                )
            });
        let read = titles_of(&rows);
        if read.iter().any(|title| title == TITLE) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{} reads {read:?} instead of a task titled {TITLE:?}; of Tasks it lists:\n{}\n\
             what it said of surfaces, content asked for and Tasks' records:\n{}\n{}",
            device.label,
            listed_tasks(&rows),
            said_of_content(device),
            device.diagnostic()
        );
        last = rows;
        std::thread::sleep(pause.min(deadline.saturating_duration_since(Instant::now())));
        pause = pause
            .saturating_mul(2)
            .min(std::time::Duration::from_millis(500));
    }
}

/// What `device` logged of app surfaces, of content asked of it and of Tasks' records: a task the
/// workspace's host holds until a member hands it the surface the task was written with reaches
/// no other device until then, and a record that came is held, landed or refused, and these lines
/// say where that stopped.
fn said_of_content(device: &Device) -> String {
    device
        .log()
        .lines()
        .filter(|line| {
            line.contains("tilo_workspace_service::workspaces::content")
                || line.contains("tilo_workspace_service::workspaces::surfaces")
                || line.contains("tilo_workspace_service::workspaces::resources")
                || line.contains("content asked")
                || line.contains("ask for content")
                || line.contains(KINDS)
                || line.contains("held message")
                || line.contains("may not send")
                || line.contains("is not made again")
                || line.contains("holds none of a root")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Tasks' `new_task` as the instance `peer` publishes it: what the agent's step names, once that
/// instance offers it.
fn published_new_task(device: &Device, peer: u64) -> RemoteActionTarget {
    let wanted = peer.to_string();
    let mut listed = None;
    tilo_test_env::wait_until(
        format!("{} publishes Tasks' new_task", device.label),
        || {
            listed = device
                .actions()
                .iter()
                .find(|row| {
                    row.provider == wanted
                        && row.app_id == APP
                        && row
                            .action
                            .as_ref()
                            .is_some_and(|action| action.address.action == "new_task")
                })
                .map(target);
            listed.is_some()
        },
    );
    listed.expect("Tasks' new_task is published by the instance the host started")
}

/// Invoke `action` on `device` with `args` and wait for what it answered.
fn step(device: &Device, action: &RemoteActionTarget, args: &Value) -> Value {
    let id = &action.address;
    let answer = device.act_wait(action, args);
    match answer["update"]["state"].as_str() {
        Some("succeeded") => answer["update"]["output"]["value"].clone(),
        Some("failed") => panic!(
            "{} {id:?} failed: {}\n{answer}\n{}",
            device.label,
            answer["update"]["output"]["error"],
            device.diagnostic()
        ),
        other => panic!(
            "{} {id:?} ended as {other:?}: {answer}\n{}",
            device.label,
            device.diagnostic()
        ),
    }
}

#[test]
fn an_agents_step_makes_a_task_with_tasks_closed_and_the_persons_devices_read_it() {
    // Every step here waits for something a person waits seconds for: a test that never sees one
    // fails within five minutes of its start, not after a bound for each wait in turn.
    tilo_test_env::whole_test_within(std::time::Duration::from_secs(300));
    // The devices say at debug how they answer the content the workspace's host asks them for,
    // and what their stores wait for: what a task that reaches no other device stopped at.
    crate::common::people::log_sessions_at(
        "info,tilo_peer_state::direct=debug,tilo_peer_state::join_transport=debug,\
         tilo_workspace_service::workspaces::content=debug,\
         tilo_workspace_service::workspaces::surfaces=debug,\
         tilo_workspace_service::workspaces::resources=debug,tilo_peer_state::state::held=debug,\
         tilolang_tilo::host=debug",
    );
    let ada = Person::new("Ada");
    let site = Site::start(&ada, "Studio");
    site.publish(Role::Editor);
    let mut laptop = ada.device("Ada's laptop");
    let mut phone = ada.device("Ada's phone");
    // Each device installs Tasks alone: what the step and the reads are about. Every other app
    // of the development session would bring its own records, surfaces and channels for both
    // devices and the site to take in and judge, none of which the test reads.
    for device in [&laptop, &phone] {
        device.install_named_apps(&[APP]);
    }
    // The workspace's entry admits both, and neither joins through the other: both sessions boot
    // before either is waited for.
    let hers = site.admit(ada.public);
    let her_phones = site.admit(ada.public);
    join_together(
        &mut [&mut laptop, &mut phone],
        &[hers.as_str(), her_phones.as_str()],
    );
    for device in [&laptop, &phone] {
        device.wait_holding(&site.workspace);
        // The shell shows the workspace: what the API acts in.
        device.wait_showing(&site.workspace);
    }

    // Nothing opened Tasks: the shell shows no window of it, and the app holds no task.
    assert!(
        !shows_window(&laptop, APP),
        "the laptop shows no window of Tasks before the step"
    );
    assert_eq!(
        titles(&laptop),
        Vec::<String>::new(),
        "Tasks holds no task yet"
    );

    // The step an agent takes: the workspace's `start` of the closed app, which runs it with no
    // window and names the instance.
    let started = step(&laptop, &start_action(&site.workspace, APP), &json!({}));
    let peer = started["peer_id"]
        .as_u64()
        .unwrap_or_else(|| panic!("the start names the instance it ran: {started}"));
    assert!(
        !shows_window(&laptop, APP),
        "the start ran Tasks without a window: {:?}",
        laptop.ask(&json!({"op": "windows"}))
    );

    // Then the app's own `new_task`, delivered to the instance's published action: what the
    // agent's step asks of the app it found running.
    step(
        &laptop,
        &published_new_task(&laptop, peer),
        &json!({"title": TITLE}),
    );
    assert!(
        !shows_window(&laptop, APP),
        "the instance that made the task shows no window"
    );
    wait_for_the_task(&laptop);

    // Another device of the person reads the same task: what the step recorded reaches the phone
    // through the workspace, with no window of Tasks anywhere.
    wait_for_the_task(&phone);
    assert!(
        !shows_window(&phone, APP),
        "the other device shows no window of Tasks"
    );

    // A person who opens Tasks afterwards sees the task listed: the window draws the record the
    // workspace held, and the task is among the resources the window's instance publishes.
    laptop.open(APP);
    laptop.wait_for_window(APP);
    tilo_test_env::wait_until("Tasks' window to publish the task", || {
        laptop.actions().iter().any(|row| {
            row.provider.parse::<u64>().is_ok()
                && serde_json::to_string(row).is_ok_and(|row| row.contains(TITLE))
        })
    });
}
