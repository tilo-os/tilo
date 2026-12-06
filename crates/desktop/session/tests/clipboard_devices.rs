//! What the person copies on one of their devices pastes on the next: each copy is a record of
//! their own workspace and its bytes are the record's content, so a picture larger than a setting
//! holds crosses as any record's picture does. Both devices run their real sessions and daemons as
//! the same person.

#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use serde_json::json;
use tilo_compositor::clipboard_history::Copy;

use crate::common::people::two_devices_of_one_person;

#[test]
fn a_picture_copied_on_one_device_pastes_on_the_other() {
    let (_site, _ada, laptop, desk) = two_devices_of_one_person();
    let started = Instant::now();
    // Each step says when it is reached: a run stopped by its time limit says how far it got.
    let reached = |step: &str| eprintln!("{step} after {:?}", started.elapsed());
    reached("both devices up");
    // A screenshot's worth of picture: past the 64 KiB one setting holds.
    let picture: Vec<u8> = (0..200 * 1024u32)
        .map(|at| u8::try_from(at % 251).unwrap_or(0))
        .collect();
    // An app on the laptop copies it, as any app copies through the session's clipboard.
    assert!(
        laptop.clipboard().copy("image/png", &picture),
        "the laptop's clipboard takes the picture"
    );
    let key = Copy::new("image/png", picture.clone(), 0).key();
    let listed = |device: &crate::common::people::Device| {
        device.state()["state"]["clipboard_copies"]
            .as_array()
            .is_some_and(|copies| copies.iter().any(|copy| copy["key"] == json!(key)))
    };
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = tilo_test_env::hang_deadline();
        while !done() {
            assert!(
                Instant::now() < deadline,
                "{what} never happened:\nlaptop: {}\ndesk: {}",
                laptop.diagnostic(),
                desk.diagnostic()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    until("the picture in the laptop's history", &|| listed(&laptop));
    reached("the picture in the laptop's history");
    until("the picture in the desk's history", &|| listed(&desk));
    reached("the picture in the desk's history");

    // On the desk the person pastes it from their history; what lands on the desk's clipboard is
    // the picture, byte for byte.
    let paste = tilo_test_env::wait_for("the desk publishing its clipboard's paste", || {
        desk.offered("session:clipboard", "paste")
    });
    let on_desk = desk.clipboard();
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let receipt = desk.act_wait(&paste, &json!({ "copy": key }));
        assert!(receipt.get("error").is_none(), "desk: {receipt}");
        if on_desk
            .paste(&["image/png"])
            .is_some_and(|(mime, bytes)| mime == "image/png" && bytes == picture)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the laptop's picture never pasted on the desk:\nlaptop: {}\ndesk: {}",
            laptop.diagnostic(),
            desk.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
