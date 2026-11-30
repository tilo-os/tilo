//! The person's session has their device's daemon decide a launch of each app they can open
//! ahead of their open, so an open waits for no decision. When the apps they can open change, the
//! decisions kept are let go and made again: no process ever ran for one, and the device says so
//! with why, never that the app ended as it ran.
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

use crate::common::people::Person;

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
