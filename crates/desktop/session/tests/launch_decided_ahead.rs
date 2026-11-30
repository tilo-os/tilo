//! The person's session has their device's daemon decide a launch of each app they can open
//! ahead of their open, so an open waits for no decision. When the apps they can open change, the
//! decisions kept are let go and made again: no process ever ran for one, and the device says so
//! with why, never that the app ended as it ran.
//!
//! Reading the device's apps again and finding the same packages changes nothing: a device left
//! idle orders no launch of any app nobody opened.
//!
//! Both programs are the real ones: the person's computer runs its daemon and their session,
//! which write one log.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::time::Duration;

use crate::common::people::{Person, log_sessions_at};

/// How long the session is given to have Chat decided ahead, and to let that decision go once
/// Passwords is installed beside it.
const WITHIN: Duration = Duration::from_secs(30);

/// What the daemon says of a launch it ordered of the shell that no process ever ran.
const STARTED_NONE: &str = "a launch ordered of the shell started no process";

#[test]
fn a_launch_decided_ahead_and_let_go_is_no_app_that_ended() {
    let person = Person::new("Ada");
    let mut computer = person.device("the person's computer");
    computer.install_chat();
    computer.start();
    // The person installs a second app: the apps they can open change, and the launch of Chat
    // decided ahead is let go to be decided again.
    computer.install_passwords();
    let let_go = tilo_test_env::wait_for_within(
        "the launch of Chat decided ahead is let go once Passwords is installed",
        WITHIN,
        || {
            computer
                .log()
                .lines()
                .find(|line| line.contains(STARTED_NONE) && line.contains("so.tilo.chat"))
                .map(str::to_owned)
        },
    );
    assert!(
        let_go.contains("decided ahead of an open that never came"),
        "the device says why no process started: {let_go}"
    );
    let ended: Vec<String> = computer
        .log()
        .lines()
        .filter(|line| line.contains("an app ended as it ran"))
        .map(str::to_owned)
        .collect();
    assert!(
        ended.is_empty(),
        "no app ran, so none ended:\n{}",
        ended.join("\n")
    );
}

/// What the session says of each launch its daemon decided ahead, and of each time it read the
/// device's apps again.
const DECIDED: &str = "a launch was decided ahead";
const READ_AGAIN: &str = "the app lists were read again";

/// How many lines of the computer's log say `what` of `app`.
fn said(log: &str, what: &str, app: &str) -> usize {
    log.lines()
        .filter(|line| line.contains(what) && line.contains(app))
        .count()
}

#[test]
fn reading_the_same_apps_again_orders_no_launch() {
    log_sessions_at("info,tilo_session::launches=debug,tilo_session::lists=debug");
    let person = Person::new("Ada");
    let mut computer = person.device("the person's computer");
    computer.install_chat();
    computer.install_passwords();
    computer.start();
    tilo_test_env::wait_for_within("Chat and Passwords to be decided ahead", WITHIN, || {
        let log = computer.log();
        (said(&log, DECIDED, "so.tilo.chat") > 0 && said(&log, DECIDED, "so.tilo.passwords") > 0)
            .then_some(())
    });
    // The store's directory changes without any package in it changing, as it does when the
    // device keeps its own notes beside the packages: each change is a reading of the same apps.
    for round in 0..3 {
        let read = said(&computer.log(), READ_AGAIN, "");
        let note = computer.store().join(format!("note-{round}"));
        std::fs::write(&note, "kept").expect("a note is written beside the packages");
        std::fs::remove_file(&note).expect("the note is removed");
        tilo_test_env::wait_for_within("the session to read its apps again", WITHIN, || {
            (said(&computer.log(), READ_AGAIN, "") > read).then_some(())
        });
    }
    // An install is a change, which lets every decision kept go once, to be made again: the line
    // that proves every reading before it was taken up, as the session takes them in order.
    computer.install_shortcuts();
    tilo_test_env::wait_for_within(
        "every app to be decided again once Shortcuts is installed",
        WITHIN,
        || {
            let log = computer.log();
            let again = |app| said(&log, DECIDED, app) > 1 && said(&log, STARTED_NONE, app) > 0;
            (said(&log, DECIDED, "so.tilo.shortcuts") > 0
                && again("so.tilo.chat")
                && again("so.tilo.passwords"))
            .then_some(())
        },
    );
    let log = computer.log();
    for app in ["so.tilo.chat", "so.tilo.passwords"] {
        assert_eq!(
            (said(&log, STARTED_NONE, app), said(&log, DECIDED, app)),
            (1, 2),
            "{app} was decided ahead once before the install and once after it, and let go only \
             for the install, never for a reading of the same apps:\n{}",
            log.lines()
                .filter(|line| line.contains(app))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}
