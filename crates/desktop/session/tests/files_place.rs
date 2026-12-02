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

/// Whether the session says `words` anywhere, as a screen reader reads it.
fn says(device: &Device, words: &str) -> bool {
    let answer = device.ask(&json!({"op": "says", "text": words}));
    answer["answer"]["says"]
        .as_bool()
        .unwrap_or_else(|| panic!("{} answers `says` with {answer}", device.label))
}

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

/// Press `target` where it is drawn, as the person's pointer presses it: an assistive activation
/// names no press of theirs, so only a pointer press runs the call as their own.
fn press_at(device: &Device, target: &Value) {
    let rect = target["rect"]
        .as_array()
        .unwrap_or_else(|| panic!("the control's rect: {target}"));
    let (x, y, width, height) = (
        rect[0].as_f64().expect("the rect's x"),
        rect[1].as_f64().expect("the rect's y"),
        rect[2].as_f64().expect("the rect's width"),
        rect[3].as_f64().expect("the rect's height"),
    );
    let answer = device.ask(&json!({
        "op": "click_at",
        "x": x + width / 2.0,
        "y": y + height / 2.0,
    }));
    assert!(
        answer.get("err").is_none(),
        "{} presses {target} at ({x}, {y}): {answer}\n{}",
        device.label,
        device.diagnostic()
    );
}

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
