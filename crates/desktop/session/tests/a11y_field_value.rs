//! A field's value is what assistive technology hears: what a person types into a tilolang app's
//! own window is read back from the field's accessibility node by the session's `says`, as a
//! screen reader reads it — not only the field's name.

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

/// The app whose window's field the person writes in: its note editor's title is a field of the
/// note itself, so the app names it by the field's own word rather than by a placeholder.
const APP: &str = "so.tilo.notes";

/// What a person presses to get that field: a new note's title is where they write first.
const NEW: &str = "New note";

/// The field's own word, which the app voices for it.
const FIELD: &str = "Title";

/// The words the person types into it.
const WORDS: &str = "Packing list for Zanzibar";

/// Whether the session says `words` anywhere, as a screen reader reads it: a name, a description
/// or a value of anything it shows.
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

/// Press `name` as assistive technology does.
fn press(device: &Device, name: &str) {
    let answer = device.ask(&json!({"op": "click_named", "name": name}));
    assert!(
        answer.get("err").is_none(),
        "{} presses {name:?}: {answer}\n{}",
        device.label,
        device.diagnostic()
    );
}

/// A person opens the app, makes a note, presses its title field and types: those words are what
/// the field says to assistive technology, so a screen reader — and a walk — reads them back.
#[test]
fn a_field_says_what_a_person_typed_into_it() {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    crate::common::dev_apps::install_named(&device.store(), &[APP]);
    device.start();
    device.open(APP);
    device.wait_for_window(APP);

    let new = drawn(&device, NEW, std::time::Duration::from_secs(30));
    press(
        &device,
        new["name"]
            .as_str()
            .unwrap_or_else(|| panic!("the control's name: {new}")),
    );
    let field = drawn(&device, FIELD, std::time::Duration::from_secs(30));
    press(
        &device,
        field["name"]
            .as_str()
            .unwrap_or_else(|| panic!("the field's name: {field}")),
    );
    device.type_text(WORDS);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !says(&device, WORDS) {
        assert!(
            std::time::Instant::now() < deadline,
            "{} says the field's value, {WORDS}:\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
