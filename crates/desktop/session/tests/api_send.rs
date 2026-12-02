//! A request api-tester sends is a press the app runs as the person's own: the request reaches an
//! address nothing answers, and the window says why it failed. The send carries the sign-in the
//! person stored on this device, so the secret is resolved through the device before the request
//! goes; a link that never answers leaves the window waiting for an answer that cannot come.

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

/// The app whose Send button the person presses.
const APP: &str = "so.tilo.api-tester";

/// The address nothing answers: the walk's own request.
const URL: &str = "http://127.0.0.1:9/users";

/// The words the window says when the request could not be completed.
const WHY: &str = "Couldn't complete the request";

fn says(device: &Device, words: &str) -> bool {
    let answer = device.ask(&json!({"op": "says", "text": words}));
    answer["answer"]["says"]
        .as_bool()
        .unwrap_or_else(|| panic!("{} answers `says` with {answer}", device.label))
}

fn drawn(device: &Device, prefixes: &[&str]) -> Value {
    tilo_test_env::wait_for(format!("{} draws {prefixes:?}", device.label), || {
        let answer = device.ask(&json!({"op": "list_targets", "prefixes": prefixes}));
        answer["targets"]
            .as_array()
            .and_then(|rows| rows.first())
            .cloned()
    })
}

/// Press `target` where it is drawn, as the person's pointer presses it.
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

/// Press the first control named one of `prefixes`, once it is drawn.
fn press_any(device: &Device, prefixes: &[&str]) {
    let target = drawn(device, prefixes);
    press_at(device, &target);
}

/// Wait until the window says `words`, as the suite's hang bound alone bounds it: the answer
/// itself is what the test waits on, never a window of its own.
fn wait_until(device: &Device, words: &str, what: String) {
    tilo_test_env::wait_for(what, || says(device, words).then_some(()));
}

/// A person sends a request with the sign-in they kept on this device; the request reaches an
/// address nothing answers, and the window says why it failed.
#[test]
fn a_pressed_send_shows_why_the_request_failed() {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    crate::common::dev_apps::install_named(&device.store(), &[APP]);
    device.start();
    device.open(APP);
    device.wait_for_window(APP);

    // The request, typed into the field and committed before it is sent: the app titles the
    // request by its last segment once the field's value is the request's.
    press_any(&device, &["Enter a URL", "Request URL"]);
    device.type_text(URL);
    wait_until(&device, "/users", "the request is the one typed".to_owned());

    // The sign-in the person keeps on this device: a Bearer token stored through the sheet.
    press_any(&device, &["Auth"]);
    press_any(&device, &["Bearer Token"]);
    press_any(&device, &["Set the token"]);
    wait_until(
        &device,
        "Set the sign-in",
        "the sign-in sheet is open".to_owned(),
    );
    device.type_text("a-walk-token");
    press_any(&device, &["Store"]);
    wait_until(
        &device,
        "A sign-in is kept",
        "the sign-in is kept".to_owned(),
    );

    press_any(&device, &["Send"]);
    wait_until(
        &device,
        WHY,
        format!("{} says why the request failed", device.label),
    );
}
