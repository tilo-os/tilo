//! A place down Files' side is a press the app runs as the person's own: the folder opens in the
//! window and the workspace keeps the change. A press the session signs but the workspace reads as
//! another action's is refused, and the window stays where it stood.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion"
)]

use serde_json::{Value, json};

use crate::common::people::{Device, Person};

/// The app whose sidebar place the person presses.
const APP: &str = "so.tilo.file-explorer";

/// The place the press opens: the recent files, whose own empty state says the window stands
/// there — words nothing else on the window says.
const PLACE: &str = "Recent";

/// The words the place shows when the window stands in it.
const OPENED: &str = "No recent files yet";

use crate::common::helpers::device_says as says;

/// The first control `device` shows whose name starts with `prefix`, once it draws one.
fn drawn(device: &Device, prefix: &str, deadline: std::time::Duration) -> Value {
    let end = std::time::Instant::now() + deadline;
    loop {
        let answer = device.ask(&json!({"op": "list_targets", "prefixes": [prefix]}));
        if let Some(target) = answer["targets"].as_array().and_then(|rows| rows.first()) {
            return target.clone();
        }
        assert!(
            std::time::Instant::now() < end,
            "{} draws {prefix:?}:\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

use crate::common::helpers::device_click_target as press_at;

/// A person presses a place in Files' sidebar and the window opens it: the press writes the
/// folder the window stands in, as the person whose device signed the press, and the window
/// shows that folder's own page.
#[test]
fn a_pressed_place_opens_in_the_window() {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    crate::common::dev_apps::install_named(&device.store(), &[APP]);
    device.start();
    device.open(APP);
    device.wait_for_window(APP);
    assert!(
        !says(&device, OPENED),
        "the window opens on the workspace's folder, not the place:\n{}",
        device.diagnostic()
    );
    let place = drawn(&device, PLACE, std::time::Duration::from_secs(30));
    press_at(&device, &place);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !says(&device, OPENED) {
        assert!(
            std::time::Instant::now() < deadline,
            "{} opens {PLACE:?} when its place is pressed:\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
