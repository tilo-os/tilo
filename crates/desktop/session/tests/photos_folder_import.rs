//! A person choosing a folder for Photos' Import folder: the pictures in it are in the library
//! once they choose, and the window says how many arrived. The choice is the shell's own file
//! question, answered as a person answers it, so the app is handed the folder through the
//! session's chooser and reads what it holds.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "test fixtures: a failed step is the assertion"
)]

use serde_json::json;

use crate::common::people::{Device, Person};

/// A 1x1 PNG: a picture this device reads, small enough to keep in the test.
const PICTURE: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Whether the shell on `device` says `words` anywhere, as a screen reader reads it.
fn says(device: &Device, words: &str) -> bool {
    let answer = device.ask(&json!({"op": "says", "text": words}));
    answer["answer"]["says"]
        .as_bool()
        .unwrap_or_else(|| panic!("{} answers `says` with {answer}", device.label))
}

/// Wait until the shell on `device` says `words`: a window, a card or a banner that draws in a
/// frame of its own.
fn waits_for(device: &Device, words: &str) {
    tilo_test_env::wait_for(format!("{} saying {:?}", device.label, words), || {
        says(device, words).then_some(())
    });
}

/// Press the control called `name`, as the person does: `click_named` resolves it in the live
/// widget tree, so a control the window moved is still found by what it is.
fn press(device: &Device, name: &str) {
    let answer = device.ask(&json!({"op": "click_named", "name": name}));
    assert!(
        answer.get("ok").is_some(),
        "{} presses {name}: {answer}\n{}",
        device.label,
        device.log()
    );
}

/// Press the control called `name` where the session draws it: the shell's own sheet answers a
/// pointer, not the app's press, so its buttons are pressed at their place on the screen.
fn press_drawn(device: &Device, name: &str) {
    let answer = device.ask(&json!({"op": "list_targets"}));
    let target = answer["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|target| target["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("{} draws no {name}: {answer}", device.label));
    let rect = target["rect"]
        .as_array()
        .unwrap_or_else(|| panic!("{name} has no place: {target}"));
    let at = |index: usize| -> f64 {
        rect[index]
            .as_f64()
            .unwrap_or_else(|| panic!("{name} has no place: {target}"))
    };
    let answer = device.ask(&json!({
        "op": "click_at",
        "x": at(0) + at(2) / 2.0,
        "y": at(1) + at(3) / 2.0,
    }));
    assert!(
        answer.get("ok").is_some(),
        "{} presses {name} where it is drawn: {answer}\n{}",
        device.label,
        device.log()
    );
}

/// A folder of pictures under the session's home, where the person keeps theirs.
fn a_picture_folder(device: &Device) {
    let album = device.directory().join("home/Pictures/album");
    std::fs::create_dir_all(&album).expect("the person's folder of pictures");
    std::fs::write(album.join("one.png"), PICTURE).expect("a picture in it");
}

#[test]
fn the_pictures_in_the_folder_the_person_chooses_are_in_the_library() {
    let ada = Person::new("Ada");
    let mut laptop = ada.device("Ada's laptop");
    laptop.install_named_apps(&["so.tilo.photos"]);
    laptop.start();
    laptop.ready();
    a_picture_folder(&laptop);
    laptop.open("so.tilo.photos");
    // The app runs under the session's file rules, as it does on a person's device: what the
    // choice opens is read through the session, never by a name the app opens itself.
    laptop.wait_for_window("so.tilo.photos");
    assert!(
        laptop.log().contains("landlock: fully enforced"),
        "Photos runs under the session's landlock:\n{}",
        laptop.log()
    );
    waits_for(&laptop, "Your library is empty");

    // The window's Import folder asks the person for a folder; the question stands over it.
    press(&laptop, "Import folder");
    waits_for(&laptop, "Choose a folder for Import folder");

    // The person chooses the folder the question opened in: their home, whose pictures the app
    // reads as its own, through the session's chooser.
    press_drawn(&laptop, "Choose folder");

    // What they chose arrives: the import ends saying how many pictures it read, and the picture
    // is a photo in the library. A job that never ends says what its device saw of it.
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        waits_for(&laptop, "Imported 1 of 1");
    }));
    assert!(
        ended.is_ok(),
        "the import never ended; the device said:\n{}",
        laptop.log()
    );
    tilo_test_env::wait_for("the picture in the chosen folder in the library", || {
        says(&laptop, "one.png").then_some(())
    });
}
