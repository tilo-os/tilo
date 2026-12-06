//! A window opened on one of a person's own devices is one window in the workspace's layout: the
//! other device opens its own instance of the app in the same tab, and closing it on either device
//! closes it everywhere.
//!
//! Two devices of one person, joined to one workspace a site serves, each running the installed
//! Tasks. The walk `same-apps` says the same in a real session pair.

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

use crate::common::people::{Device, at, two_devices_of_one_person_running};

/// The app the window is of.
const APP: &str = "so.tilo.tasks";

/// The rows the shell of `device` lists of `app`'s windows, as its own layout holds them.
fn rows(device: &Device, app: &str) -> Vec<Value> {
    let answer = device.ask(&json!({"op": "windows", "app_id": app}));
    answer["answer"]["windows"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("{} lists its windows: {answer}", device.label))
}

/// Wait until `device` shows a drawn window of `app`.
fn wait_for_drawn(device: &Device, app: &str) {
    let deadline = Instant::now() + Duration::from_secs(90);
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

/// Wait until `device` lists no window of `app`.
#[track_caller]
fn wait_for_gone(device: &Device, app: &str, within: Duration) {
    let deadline = Instant::now() + within;
    loop {
        let listed = rows(device, app);
        if listed.is_empty() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{} still shows the window: {}\n{}",
            device.label,
            json!(listed),
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_window_opened_on_one_of_the_persons_devices_is_one_tab_and_closes_on_both() {
    let (site, _ada, laptop, phone) = two_devices_of_one_person_running(&[APP]);
    for device in [&laptop, &phone] {
        device.wait_holding(&site.workspace);
        device.wait_showing(&site.workspace);
    }

    // The laptop opens Tasks, and the phone shows it too: the workspace's one window of it, in
    // one tab, each device drawing its own instance.
    laptop.open(APP);
    wait_for_drawn(&laptop, APP);
    wait_for_drawn(&phone, APP);
    let tab = rows(&laptop, APP)[0]["tab"].clone();
    assert_eq!(
        rows(&phone, APP)[0]["tab"],
        tab,
        "the phone shows the window in the tab the workspace holds for it: laptop {}, phone {}",
        json!(rows(&laptop, APP)),
        json!(rows(&phone, APP))
    );

    // The person closes it on the phone, by the tab, as the shell does: the laptop loses it too.
    let closed = phone.act(
        &at("so.tilo.session", "desktop:shell", "close-tab"),
        &json!({ "tab": tab.to_string() }),
    );
    assert!(
        closed.get("error").is_none(),
        "{} closes the window: {closed}\n{}",
        phone.label,
        phone.diagnostic()
    );
    wait_for_gone(&phone, APP, Duration::from_secs(10));
    wait_for_gone(&laptop, APP, Duration::from_secs(10));
    // And the phone's tab stays closed: one the record lays back in here is one its close never
    // took out of the workspace's layout.
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        rows(&phone, APP).is_empty(),
        "the phone's closed window came back: {}",
        json!(rows(&phone, APP))
    );
}
