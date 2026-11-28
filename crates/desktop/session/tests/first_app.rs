//! A device let into the person's account while their other one is closed has no copy of their
//! workspace to start in: its shell draws at once, with the toolkit's waiting state where the
//! workspace's parts stand, and founds nothing. An app the person opens meanwhile waits with the
//! shell, and lands in their workspace once its copy arrives, named as it was founded and never by
//! its id. The phone cannot have the workspace before the laptop is back, so the open always comes
//! first.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion"
)]

use serde_json::json;

use crate::common::people::Person;

/// The app the phone opens while it waits: a window of the session's own, as a person's first app
/// is.
const APP: &str = "so.tilo.passwords";


/// Whether the shell on `device` says `words` anywhere, as a screen reader reads it.
fn says(device: &crate::common::people::Device, words: &str) -> bool {
    let answer = device.ask(&json!({"op": "says", "text": words}));
    answer["answer"]["says"]
        .as_bool()
        .unwrap_or_else(|| panic!("{} answers `says` with {answer}", device.label))
}

/// Keep what `device` draws now as `name`.png in `TL_SHELL_SHOTS`, when a run asks for pictures.
fn shot(device: &crate::common::people::Device, name: &str) {
    if let Some(directory) = std::env::var_os("TL_SHELL_SHOTS") {
        let png = std::path::Path::new(&directory).join(format!("{name}.png"));
        let answer = device.ask(&json!({"op": "snapshot", "path": png.to_str().unwrap()}));
        assert!(answer.get("ok").is_some(), "the snapshot is kept: {answer}");
    }
}

#[test]
fn a_let_in_devices_shell_waits_for_the_persons_workspace_that_arrives_late() {
    // How long each step took, said as it ends: what a failed run spent its time on.
    let mut since = std::time::Instant::now();
    let mut took = |step: &str| {
        eprintln!("late copy: {step} took {:.1?}", since.elapsed());
        since = std::time::Instant::now();
    };
    let ada = Person::new("Ada");
    let mut laptop = ada.device("Ada's laptop");
    took("the person and their first device");
    // The phone is let in while the laptop runs no session of its own: the laptop's daemon is the
    // one issuing the ticket then, and nothing else holds its home.
    let mut phone = ada.device("Ada's phone");
    phone.install_passwords();
    took("letting the phone in");
    laptop.start();
    // The person's own workspace, which their first device's daemon founds: the one in front there,
    // and the only one.
    let theirs = tilo_test_env::wait_for("the daemon naming the person's own workspace", || {
        let named = laptop.daemon_workspace();
        (!named.is_empty()).then_some(named)
    });
    laptop.wait_holding(&theirs);
    assert_eq!(
        laptop.showing(),
        Some(theirs.clone()),
        "the laptop shows the person's own workspace: {}",
        laptop.diagnostic()
    );
    assert_eq!(
        laptop.on_shell(),
        vec![theirs.clone()],
        "the laptop lists the person's own workspace, and no other: {}",
        laptop.diagnostic()
    );
    took("the laptop's start and its workspace");
    laptop.stop();

    phone.start();
    took("the phone's start");
    // The shell is up and drawn: the bar stands, and what is bound to the workspace waits.
    assert!(
        says(&phone, "Loading"),
        "the phone's shell draws the waiting state while the person's workspace is on its way:\n{}",
        phone.diagnostic()
    );
    assert!(
        !says(&phone, "Start something"),
        "the phone draws no workspace of its own while the person's is on its way:\n{}",
        phone.diagnostic()
    );
    assert_eq!(
        phone.held(),
        Vec::<String>::new(),
        "the phone founds no workspace before the daemon says which is the person's:\n{}",
        phone.diagnostic()
    );
    shot(&phone, "late-copy-waiting");

    // The person opens an app while the phone waits: the shell already stands in their own
    // workspace, whose copy is not here yet, and the open waits with it and goes there once the
    // copy arrives, refused nowhere on the way.
    assert_eq!(
        phone.showing(),
        Some(theirs.clone()),
        "the waiting shell stands in the person's own workspace:\n{}",
        phone.diagnostic()
    );
    let opening = phone.open_meanwhile(APP);
    laptop.start();
    took("the laptop's start again");
    phone.wait_showing(&theirs);
    took("the person's workspace reaching the phone");
    let opened = opening.join().expect("the open's thread ends");
    assert_eq!(
        opened,
        Ok(()),
        "{APP}, opened while the phone waited, is refused nowhere:\n{}",
        phone.diagnostic()
    );
    phone.wait_for_window(APP);
    let windows = phone.ask(&json!({"op": "windows"}));
    let window = windows["answer"]["windows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["app_id"] == APP).cloned())
        .unwrap_or_default();
    assert_eq!(
        window["workspace"],
        json!(ada.name),
        "{APP}, opened while the phone waited, is in the person's workspace, named after them \
         and never by its id: {windows}\n{}",
        phone.diagnostic()
    );
    assert!(
        window["rect"].is_array(),
        "{APP}'s window came and drew: {windows}\n{}",
        phone.diagnostic()
    );
    tilo_test_env::wait_until(
        "the phone draws the person's workspace in place of the waiting state",
        || !says(&phone, "Loading"),
    );
    shot(&phone, "late-copy-arrived");
    assert_eq!(
        phone.on_shell(),
        vec![theirs],
        "the person's workspace is the phone's one workspace, with none beside it:\n{}",
        phone.diagnostic()
    );
    phone.stop();
    laptop.stop();
}
