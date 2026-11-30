//! A person answers the question an app asks before its process starts, then clicks a text field
//! in the app's own window and types: the words reach the field, and a screen reader hears them.
//!
//! An app whose package declares the internet it reaches is asked about it when it first starts
//! in a workspace. Its window reaches no network of its own, so it draws while the question
//! stands; the question is the shell's own card, answered with a pointer press where it stands.
//! What the person types next is the field they clicked, in the app's window, never the card's or
//! the shell's behind it — and what the window says of its own content, the field's value
//! included, is what assistive technology reads of it.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the device lives until the \
              session ends"
)]

use std::time::Duration;

use serde_json::{Value, json};

use crate::common::people::{Device, Person};

/// The app whose own window the person types into: Remote Desktop declares the internet it
/// reaches.
const APP: &str = "so.tilo.remote";
/// What the person calls the first connection they add.
const NAME: &str = "Build box";

/// Whether `target` is drawn anywhere: a control a window holds open but shows nowhere (a menu's
/// items while its menu is closed) stands nowhere, and a click aimed at it lands on nothing.
fn drawn(target: &Value) -> bool {
    target["rect"].as_array().is_some_and(|rect| {
        rect.len() == 4
            && rect[2].as_f64().is_some_and(|width| width > 0.0)
            && rect[3].as_f64().is_some_and(|height| height > 0.0)
    })
}

/// The controls `device` shows whose name is `name` or starts with it, drawn or not.
fn named(device: &Device, name: &str) -> Vec<Value> {
    let answer = device.ask(&json!({"op": "list_targets", "prefixes": [name]}));
    answer["targets"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("{} lists its controls: {answer}", device.label))
}

/// Wait until `device` draws a control whose name is `name` or starts with it, at a place that
/// has not moved between two readings: a window still arriving moves its controls from one pass
/// to the next, and a press aimed where one stood a moment ago lands where it no longer stands.
#[track_caller]
fn wait_still(device: &Device, name: &str) -> Value {
    let deadline = tilo_test_env::hang_deadline();
    let mut last: Option<Value> = None;
    loop {
        let target = named(device, name).into_iter().find(drawn);
        if let Some(target) = target {
            let rect = target.get("rect").cloned();
            if last.is_some() && last == rect {
                return target;
            }
            last = rect;
        } else {
            last = None;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{} never held {name:?} still\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// Click the first drawn control whose name is `name` or starts with it, where the session draws
/// it, as the person at `device` does with the pointer.
#[track_caller]
fn click(device: &Device, name: &str) -> Value {
    let target = wait_still(device, name);
    let rect = target["rect"]
        .as_array()
        .unwrap_or_else(|| panic!("{}'s control has a place: {target}", device.label));
    let at = |index: usize| {
        rect[index]
            .as_f64()
            .unwrap_or_else(|| panic!("a rect of numbers: {target}"))
    };
    let answer = device.ask(&json!({
        "op": "click_at",
        "x": at(0) + at(2) / 2.0,
        "y": at(1) + at(3) / 2.0,
    }));
    assert!(
        answer.get("err").is_none(),
        "{} clicks {:?} where it stands: {answer}\n{}",
        device.label,
        target["name"],
        device.diagnostic()
    );
    target
}

/// Whether the session says `words` anywhere, as a screen reader hears it: the shell's own parts,
/// and every app's window, whose fields say what the person typed into them.
fn says(device: &Device, words: &str) -> bool {
    let answer = device.ask(&json!({"op": "says", "text": words}));
    answer["answer"]["says"]
        .as_bool()
        .unwrap_or_else(|| panic!("{} answers `says` with {answer}", device.label))
}

/// A person whose Remote Desktop is installed: the app asks about the internet the first time it
/// starts in their workspace.
fn opening_remote() -> Device {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    // The runtimes a tilolang app's window starts on, and the app package this run built.
    crate::common::dev_apps::install_runtimes(&device.store().join("runtimes"));
    crate::common::dev_apps::install_tree_app("remote", &device.store());
    device.start();
    device
}

/// A person answers the question the app asks before its process starts, then clicks a field in
/// the app's window and types: the words reach the field and are what a screen reader hears.
#[test]
fn a_tl_apps_field_takes_typing_after_the_launch_question_is_answered() {
    let device = opening_remote();
    // Remote has no saved connections, so it asks for the first and starts nothing until it has
    // its yes. The open waits for the person, so the question is answered while it does.
    let opening = device.open_meanwhile(APP);
    let allow = wait_still(&device, "Allow");
    assert!(
        allow["name"].is_string(),
        "the question offers an Allow: {allow}\n{}",
        device.diagnostic()
    );
    click(&device, "Allow");
    let opened = opening.join().expect("the open's thread ends");
    assert_eq!(
        opened,
        Ok(()),
        "{APP} starts once the person allows it:\n{}",
        device.diagnostic()
    );
    device.wait_for_window(APP);

    // Remote has no saved connection, so the person starts one: the form it opens holds the
    // Name field they type into.
    click(&device, "New connection");
    // The person names the first connection: they click the Name field and type into it.
    click(&device, "Name");
    device.type_text(NAME);
    tilo_test_env::wait_for("the Name field to hold what the person typed", || {
        says(&device, NAME).then_some(())
    });
    assert!(
        says(&device, NAME),
        "the words the person typed reach the field they clicked, and a screen reader hears \
         them: {NAME}\n{}",
        device.diagnostic()
    );
}
