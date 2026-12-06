//! A device the person added by a ticket ("Add a device") is one of their devices: what either
//! writes of the workspace's layout the other reads. The laptop opened Notes; the phone added from
//! the laptop's ticket opens the Calculator, and the laptop shows it in the same tab; the phone
//! closes it and the laptop loses it.
//!
//! The walk `same-apps` starts this pair the same way, and what the phone writes there never
//! reached the laptop.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion, and the devices live until their \
              sessions end"
)]

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::common::people::{Device, Person, at};

/// The app the laptop opens: a window every device opens its own instance of, on the record.
const NOTES: &str = "so.tilo.notes";
/// The app the phone opens, which the laptop reads of the same layout.
const CALCULATOR: &str = "so.tilo.calculator";

/// The rows the shell of `device` lists of `app`'s windows, as its own layout holds them.
fn rows(device: &Device, app: &str) -> Vec<Value> {
    let answer = device.ask(&json!({"op": "windows", "app_id": app}));
    answer["answer"]["windows"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("{} lists its windows: {answer}", device.label))
}

/// Bring `workspace` to the front on `device`, as the person picking it on the shell does.
fn show(device: &Device, workspace: &str) {
    let shown = device.act(
        &at("so.tilo.session", "desktop:chrome", "switch-workspace"),
        &json!({ "workspace": workspace }),
    );
    assert!(
        shown.get("error").is_none(),
        "{} shows {workspace}: {shown}\n{}",
        device.label,
        device.diagnostic()
    );
    device.wait_showing(workspace);
}

/// Wait until `device` shows a drawn window of `app`.
fn wait_for_drawn(device: &Device, app: &str) {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        if rows(device, app).iter().any(|row| !row["rect"].is_null()) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{} never drew {app}; it lists {}\n{}",
            device.label,
            json!(rows(device, app)),
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_window_the_added_device_writes_is_on_the_laptop_and_closes_there() {
    let ada = Person::new("Ada");
    // The laptop made the person and serves their own workspace; the phone is added to it with a
    // ticket the laptop issues, as `tilo device add` does.
    let mut laptop = ada.device("Ada's laptop");
    let mut phone = ada.device("Ada's phone");
    for device in [&laptop, &phone] {
        device.install_named_apps(&[NOTES, CALCULATOR]);
    }
    laptop.start();
    let workspace = tilo_test_env::wait_for("the laptop showing its own workspace", || {
        laptop.showing().filter(|shown| !shown.is_empty())
    });
    phone.start();
    phone.wait_holding(&workspace);
    for device in [&laptop, &phone] {
        device.wait_apps_kept();
    }
    show(&phone, &workspace);

    // The laptop opens Notes: the phone reads it of the layout, as one window in one tab.
    laptop.open(NOTES);
    wait_for_drawn(&laptop, NOTES);
    wait_for_drawn(&phone, NOTES);
    let notes = rows(&laptop, NOTES)[0]["tab"].clone();
    assert_eq!(
        rows(&phone, NOTES)[0]["tab"],
        notes,
        "the phone shows the laptop's window in the tab the layout holds for it: laptop {}, \
         phone {}",
        json!(rows(&laptop, NOTES)),
        json!(rows(&phone, NOTES))
    );

    // The person closes the laptop's window on the phone, by the tab both show: one window in
    // the layout, so the laptop loses it.
    let closed = phone.act(
        &at("so.tilo.session", "desktop:shell", "close-tab"),
        &json!({ "tab": notes.to_string() }),
    );
    assert!(
        closed.get("error").is_none(),
        "{} closes the laptop's window: {closed}\n{}",
        phone.label,
        phone.diagnostic()
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !rows(&laptop, NOTES).is_empty() {
        assert!(
            Instant::now() < deadline,
            "{} still shows the window closed on the phone: {}\n{}",
            laptop.label,
            json!(rows(&laptop, NOTES)),
            laptop.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // The phone opens the Calculator, and the laptop shows it: the phone's write of the layout
    // reaches the device whose ticket added it.
    phone.open(CALCULATOR);
    wait_for_drawn(&phone, CALCULATOR);
    wait_for_drawn(&laptop, CALCULATOR);
    let calculator = rows(&phone, CALCULATOR)[0]["tab"].clone();
    assert_eq!(
        rows(&laptop, CALCULATOR)[0]["tab"],
        calculator,
        "the laptop shows the window the phone opened, in the tab the layout holds for it: \
         phone {}, laptop {}",
        json!(rows(&phone, CALCULATOR)),
        json!(rows(&laptop, CALCULATOR))
    );

    // The phone closes it, and the laptop loses it: closing a window anywhere closes it
    // everywhere.
    let closed = phone.act(
        &at("so.tilo.session", "desktop:shell", "close-tab"),
        &json!({ "tab": calculator.to_string() }),
    );
    assert!(
        closed.get("error").is_none(),
        "{} closes the window: {closed}\n{}",
        phone.label,
        phone.diagnostic()
    );
    let deadline = tilo_test_env::hang_deadline();
    while !rows(&laptop, CALCULATOR).is_empty() {
        assert!(
            Instant::now() < deadline,
            "{} still shows the window closed on the phone: {}\n{}",
            laptop.label,
            json!(rows(&laptop, CALCULATOR)),
            laptop.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
