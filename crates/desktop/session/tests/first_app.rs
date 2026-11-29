//! A person's first computer opens its first app in the workspace its daemon founds for them, named
//! as it was founded, while the founding may still be under way.
//!
//! An open asked before the founding landed used to be refused by the service ("this device does
//! not hold that workspace") and its window stayed empty, and the workspace was named by its id
//! until governance answered. Both are races with the founding, so this starts the first computers
//! of fresh people one after another and opens an app as the first thing each session does.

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

/// The app each fresh session opens first: a window of the session's own, as a person's first app
/// is.
const APP: &str = "so.tilo.passwords";

/// The name a person's first workspace is founded under, which every surface names it by from the
/// first frame.
const WORKSPACE: &str = "Home";

/// How many first computers this runs. The first open of about one session in three used to arrive
/// before the founding; each is a fresh person whose daemon founds their workspace, which takes
/// tens of seconds, so these few stay well inside the test's time limit.
const SESSIONS: u32 = 3;

#[test]
fn a_first_computers_first_app_opens_in_the_workspace_founded_for_the_person() {
    for at in 0..SESSIONS {
        let person = Person::new("Ada");
        let label = format!("fresh session {at}");
        let mut device = person.device(&label);
        device.install_passwords();
        device.start();
        // The first thing this session does is open an app, while the person's workspace may still
        // be being founded: the open waits for the founding and lands in that workspace, and
        // nothing of it is refused.
        device.open(APP);
        device.wait_for_window(APP);
        // The person's workspace is the one in front, and it is the only one: what opened is what
        // landed in it.
        let seed = device.showing().expect("a workspace in front");
        assert_eq!(
            device.on_shell(),
            vec![seed.clone()],
            "{label}: the shell's one workspace is the one in front"
        );
        let windows = device.ask(&json!({"op": "windows"}));
        let window = windows["answer"]["windows"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["app_id"] == APP).cloned())
            .unwrap_or_default();
        assert_eq!(
            window["workspace"],
            json!(WORKSPACE),
            "{label}: {APP} opened in the person's workspace, named as it was founded and never by \
             its id: {windows}\n{}",
            device.diagnostic()
        );
        assert!(
            window["rect"].is_array(),
            "{label}: {APP}'s window came and drew: {windows}\n{}",
            device.diagnostic()
        );
        device.stop();
    }
}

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

/// A device let into the person's account while their other one is closed has no copy of their
/// workspace to start in: its shell draws at once, with the toolkit's waiting state where the
/// workspace's parts stand rather than a workspace that may not be theirs, and founds nothing.
/// Once the other device is back, the copy arrives and the shell shows the person's workspace.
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
    took("letting the phone in");
    laptop.start();
    let theirs = laptop
        .showing()
        .expect("a workspace in front on the laptop");
    laptop.wait_holding(&theirs);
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

    laptop.start();
    took("the laptop's start again");
    phone.wait_showing(&theirs);
    took("the person's workspace reaching the phone");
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
