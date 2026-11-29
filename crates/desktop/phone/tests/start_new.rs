//! A person whose first Tilo device is this phone starts new: the phone's own device (the daemon
//! in this process, as the app starts it) founds their person (`devices#found`) and shows them
//! signed in, with the workspace every person starts with.
//!
//! The daemon reads its places from the process's environment, so this binary is one test, as
//! `ticket.rs` is.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

#[path = "common/carried.rs"]
mod carried;
mod server;
mod support;

tilo_automerge_isolate::test_worker!();

#[test]
fn a_first_phone_starts_its_person() {
    let _home = support::Home::new();
    // The APK carries Notes: the phone's first start installs it into its store, so the workspace
    // it founds runs Notes and the phone opens it from the install it verified.
    let scratch = tempfile::tempdir().unwrap();
    server::install_on_device(&server::notes_tapp(scratch.path()));
    carried::declare();
    let mut phone =
        tilo_runtime::in_process::Device::start(&support::profile()).expect("the phone's daemon");
    let before = support::shown(&phone);
    assert!(
        !before.signed_in,
        "nothing starts a person by itself: the phone shows where a ticket goes and Start new: \
         {before:?}"
    );

    phone.found().expect("the phone starts its person");

    let devices = support::until("the phone is its new person's", || {
        let devices = phone.devices().map_err(|error| format!("{error:#}"))?;
        if devices.signed_in && !devices.workspaces.is_empty() {
            Ok(devices)
        } else {
            Err(format!("{devices:?}"))
        }
    });
    // The person's own workspace started with the app this phone carries, and the phone opens it
    // from the install it verified: a carried app is installed where the workspace is founded.
    let own = devices.own.expect("the phone is in its own workspace");
    server::notes_listed(&phone, &own);
    let window = server::notes_window(&phone, &own);
    drop(window);
    new_note_runs_before_the_surface_is_known(&phone, &own);

    // Starting new again is no second person: the device answers as the one it started.
    phone
        .found()
        .expect("a phone that has its person goes on as that person");
    assert_eq!(
        phone
            .devices()
            .expect("the phone's device answers")
            .workspaces,
        devices.workspaces,
        "the person stays the one first started"
    );

    phone.stop().expect("the phone's daemon stops");
}

/// A phone knows an app's surface only once the app runs, so a window it opens first is handed
/// what the device says of the app's root actions alone, and asks of the rest as its records show
/// them. The empty state's New note is not refused for that: a press of it makes a note.
fn new_note_runs_before_the_surface_is_known(phone: &tilo_runtime::in_process::Device, own: &str) {
    let mut connection = support::until("the phone opens Notes", || {
        phone
            .window_connection(server::NOTES, own)
            .map_err(|error| format!("{error:#}"))
    });
    let root = tilo_actions::shown::declared_by(server::NOTES, &[]);
    connection
        .verdicts
        .retain(|decision| root.contains(&decision.action));
    let window = tilo_phone::view::open(
        server::NOTES,
        own,
        tilo_phone::view::Records::Workspace(connection),
    )
    .expect("Notes opens");
    let mut window = ui::headless::Driver::new(ui::State::new(), Box::new(window), (412, 915));
    support::until("the empty state's New note runs", || {
        let _ = window.poll_frame();
        let shown = window.inspection_json().unwrap_or_default();
        let shown = serde_json::from_str(&shown).map_err(|error| error.to_string())?;
        window.tap_named(&control_named(&shown, "New note").ok_or("no New note")?)
    });
    support::until("New note made a note", || {
        let _ = window.poll_frame();
        let view = window
            .widget_mut::<tilolang_process::window::hosted::HostedWindow>()
            .ok_or("no Notes window")?;
        server::note_in(view)
    });
}

/// What a person operates the control they read as `name` by, in the window's tree `shown`.
fn control_named(shown: &serde_json::Value, name: &str) -> Option<String> {
    if shown["name"] == name {
        return shown["action_target"].as_str().map(str::to_owned);
    }
    match shown {
        serde_json::Value::Object(fields) => fields.values().find_map(|v| control_named(v, name)),
        serde_json::Value::Array(items) => items.iter().find_map(|v| control_named(v, name)),
        _ => None,
    }
}
