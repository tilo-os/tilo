#![allow(clippy::unwrap_used, clippy::panic, reason = "test assertions")]

use std::sync::Arc;
use std::sync::mpsc;

use tilo_action_line_serve::{CallLanes as _, Take};
use tilo_actions::remote::RemoteActionMessage;
use tilo_actions::remote::shell::ShellOpen;

use crate::control_line::ControlLine;
use tilo_action_line_serve::shells::{Allowed, AppShells, Asker, Out};

/// The device's own shell, as an open asks for it: `agent` when it says an agent asks.
fn host(agent: bool) -> ShellOpen {
    ShellOpen {
        target: serde_json::json!({"kind": "host"}),
        cols: 80,
        rows: 24,
        agent,
        ..ShellOpen::default()
    }
}

/// What the lane answers `asker`'s open of `open` with, once it has.
fn answer_to_open(asker: Asker, allowed: Allowed, open: ShellOpen) -> serde_json::Value {
    // A runtime that is not there: an open that reaches it is unavailable, never refused.
    let ush: &'static ControlLine = Box::leak(Box::new(ControlLine::at(
        std::env::temp_dir().join("no-shell-runtime-here.sock"),
    )));
    let (said, heard) = mpsc::channel();
    let out: Out = Arc::new(move |line| {
        let _ = said.send(line);
    });
    let shells = AppShells::new(
        "workspace",
        asker,
        allowed,
        Arc::new(super::Runtime(ush)),
        out,
    );
    let open = RemoteActionMessage::ShellOpenRequest {
        correlation: 7,
        open,
    };
    let line = match shells.take(&open) {
        Take::Answer(line) => line,
        Take::Silent => heard
            .recv_timeout(tilo_test_env::hang_bound())
            .expect("the open is answered"),
        Take::NotCall => panic!("the lane takes a shell's open"),
    };
    let line: serde_json::Value = serde_json::from_str(&line).unwrap();
    line.pointer("/message/ShellOpenResponse/result")
        .cloned()
        .unwrap_or_else(|| panic!("no open answer: {line}"))
}

/// A workspace other people are members of runs its programs in a VM on a host: an app's open
/// is refused in the words the computer gives, before the shell runtime is asked anything.
#[test]
fn a_shell_the_computer_does_not_run_is_refused_before_the_runtime_is_asked() {
    let words = "this computer runs only its own person's workspace's programs";
    let refused = answer_to_open(
        Asker::Person,
        Arc::new(move || Err(words.to_owned())),
        host(false),
    );
    assert_eq!(
        refused.pointer("/Err/Refused/reason"),
        Some(&serde_json::Value::from(words)),
        "{refused}"
    );

    let asked = answer_to_open(Asker::Person, Arc::new(|| Ok(())), host(false));
    assert!(
        asked.pointer("/Err/Unavailable").is_some(),
        "an allowed open goes on to the runtime: {asked}"
    );
}

/// This computer's own shell is the person's alone: an app that asks for it is refused whatever
/// its open says of who asks, and so is an open that says an agent asks, even from the person's
/// Terminal; the shell runtime is never asked. The person's own open goes on to it, and an app's
/// open of the workspace's environment does too.
#[test]
fn only_the_person_opens_the_computers_own_shell() {
    let reason = |answer: &serde_json::Value| {
        answer
            .pointer("/Err/Refused/reason")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let app = || Asker::App("org.example.notes".to_owned());

    let refused = answer_to_open(app(), Arc::new(|| Ok(())), host(false));
    assert_eq!(
        reason(&refused).as_deref(),
        Some(
            "org.example.notes may not open this computer's own shell: only Terminal opens it, \
             for the person whose computer this is"
        ),
        "{refused}"
    );
    let agent = answer_to_open(Asker::Person, Arc::new(|| Ok(())), host(true));
    assert_eq!(
        reason(&agent).as_deref(),
        Some("Agents may not open this computer's own shell"),
        "{agent}"
    );

    let person = answer_to_open(Asker::Person, Arc::new(|| Ok(())), host(false));
    assert!(
        person.pointer("/Err/Unavailable").is_some(),
        "the person's own open goes on to the runtime: {person}"
    );
    let environment = ShellOpen {
        target: serde_json::json!({"kind": "environment", "record": "work"}),
        ..host(false)
    };
    let theirs = answer_to_open(app(), Arc::new(|| Ok(())), environment);
    assert!(
        theirs.pointer("/Err/Unavailable").is_some(),
        "an app's open of an environment goes on to the runtime: {theirs}"
    );
}
