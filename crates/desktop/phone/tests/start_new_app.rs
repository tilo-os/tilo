//! A person whose first Tilo device is this phone, started the way Android starts the app: its
//! own launch brings the device's daemon up in the process, before any window, and pressing
//! that page's Start new founds their person (`devices#found`) through the worker the app asks.
//! The phone then shows them signed in, with the workspace every person starts with.
//!
//! The daemon reads its places from the process's environment, so this binary is one test, as
//! `start_new.rs` is: what is different here is the launch the app runs, not the device's call.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

mod support;

tilo_automerge_isolate::test_worker!();

#[test]
fn a_phone_started_as_android_starts_it_starts_its_person() {
    let _home = support::Home::new();
    // What the APK's `android_main` does before it runs the window.
    tilo_phone::start().expect("the phone's device starts as its launch starts it");
    let files = tilo_phone::files().expect("the phone's device runs");
    let before = files
        .ask(|device| device.devices().map_err(|error| format!("{error:#}")))
        .expect("the worker answers")
        .expect("the phone reads its devices");
    assert!(
        !before.signed_in,
        "nothing starts a person by itself: the page shows where a ticket goes and Start new: \
         {before:?}"
    );

    // The page's Start new, asked as the worker asks it (`device.found` in `phone.tl`).
    files
        .ask(tilo_runtime::in_process::Device::found)
        .expect("the worker answers")
        .expect("the phone starts its person");

    let devices = support::until("the phone is its new person's", || {
        let devices = files
            .ask(|device| device.devices())
            .expect("the worker answers")
            .map_err(|error| format!("{error:#}"))?;
        if devices.signed_in && !devices.workspaces.is_empty() {
            Ok(devices)
        } else {
            Err(format!("{devices:?}"))
        }
    });
    assert!(
        devices.own.as_deref().is_some_and(|own| !own.is_empty()),
        "the person's own workspace started with the phone: {devices:?}"
    );
}
