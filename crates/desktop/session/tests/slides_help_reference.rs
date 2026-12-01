//! A window's open help sheet answers a press by the words it shows before the chrome behind it
//! that goes by the same ones: Close shuts the reference, and the deck stands as it was.
//!
//! The reference's Close and the window's own Close go by one word. A press by name reaches the
//! dialog the window shows first, as a person's screen reader does, because the window's open
//! dialog is what the person works in while it stands.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion, and the device lives until the \
              session ends"
)]

use serde_json::{Value, json};

use tilo_actions::remote::RemoteActionTarget;

use crate::common::people::{Device, Person};

const SLIDES: &str = "so.tilo.slides";

/// Install `app`, as this run built it, in the workspace this device holds and shows, as the
/// Store installs it: its package handed to the workspace's own install action. A workspace
/// takes the writes of the apps it runs, so a deck's slides are kept only once it runs Slides.
fn install_in_workspace(device: &Device, app: &str) {
    let workspace = tilo_test_env::wait_for("the workspace the laptop holds", || {
        device.ask(&json!({"op": "state_dump"}))["state"]["held_workspaces"]
            .as_array()
            .and_then(|held| held.first())
            .and_then(|held| held["workspace"].as_str().map(str::to_owned))
    });
    let package = crate::common::dev_apps::package(app);
    tilo_runtime::device::install_package(&package, &mut |verb, arguments| {
        let target = RemoteActionTarget::workspace_governance(&workspace, verb);
        let answer = device.act_wait(&target, &arguments);
        if answer.get("err").is_some() || answer["update"]["state"] == "failed" {
            return Err(answer.to_string());
        }
        Ok(answer)
    })
    .unwrap_or_else(|error| panic!("the person installs {app} in the workspace: {error}"));
}

/// Whether `target` is drawn anywhere: a control a window holds open but shows nowhere (a menu's
/// items while its menu is closed) stands nowhere, and a press aimed at it lands on nothing.
fn drawn(target: &Value) -> bool {
    target["rect"].as_array().is_some_and(|rect| {
        rect.len() == 4
            && rect[2].as_f64().is_some_and(|width| width > 0.0)
            && rect[3].as_f64().is_some_and(|height| height > 0.0)
    })
}

/// The controls `device` shows whose name is `name`.
fn named(device: &Device, name: &str) -> Vec<Value> {
    let answer = device.ask(&json!({"op": "list_targets", "names": [name]}));
    answer["targets"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("{} lists its controls: {answer}", device.label))
}

/// The window of `app` as the device lists it now.
fn window(device: &Device, app: &str) -> Option<Value> {
    device.ask(&json!({"op": "windows"}))["answer"]["windows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["app_id"] == app).cloned())
}

/// Wait until `device` draws a control whose name is `name`.
#[track_caller]
fn wait_drawn(device: &Device, name: &str) -> Value {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        if let Some(target) = named(device, name).into_iter().find(drawn) {
            return target;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{} never drew {name:?}\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Wait until the session shows two drawn controls named `Close`: the window's chrome, and the
/// reference's footer. The session knows the reference's by name from the moment the window told
/// it, which is what makes a press by those words reach the sheet and not the chrome.
#[track_caller]
fn wait_two_closes(device: &Device) -> Vec<Value> {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let closes: Vec<Value> = named(device, "Close").into_iter().filter(drawn).collect();
        if closes.len() >= 2 {
            return closes;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{} never showed the reference's Close beside the chrome's: {:?}\n{}",
            device.label,
            named(device, "Close"),
            device.diagnostic()
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Press the control named `name`, as a person's screen reader activates it: by its words,
/// wherever the window draws it.
#[track_caller]
fn press(device: &Device, name: &str) {
    wait_drawn(device, name);
    let answer = device.ask(&json!({"op": "click_named", "name": name}));
    assert!(
        answer.get("err").is_none(),
        "{} presses {name:?}: {answer}\n{}",
        device.label,
        device.diagnostic()
    );
}

/// A chord sent the moment after a press reaches what the press opened: the window's keys wait
/// for it to read the press, in order, never dropped. Text pressed, then Shift+F10 within a
/// person's typing speed, opens the words' menu inside the box the press made.
#[test]
fn a_chord_sent_right_after_a_press_reaches_what_it_opened() {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    crate::common::dev_apps::install_named(&device.store(), &[SLIDES]);
    crate::common::dev_apps::install_runtimes(&device.store().join("runtimes"));
    device.start();
    install_in_workspace(&device, SLIDES);
    device.open(SLIDES);
    device.wait_for_window(SLIDES);

    press(&device, "Add slide");
    press(&device, "Text");
    // The chord at once, with no wait for the app's answer: a person types that fast, and the
    // keys after a press belong to what it opens.
    let asked = std::time::Instant::now();
    for op in [
        json!({"op": "key_down", "key": "Shift"}),
        json!({"op": "key", "key": "F10"}),
        json!({"op": "key_up", "key": "Shift"}),
    ] {
        let answer = device.ask(&op);
        assert!(
            answer.get("err").is_none(),
            "{} sends the chord: {answer}\n{}",
            device.label,
            device.diagnostic()
        );
    }
    // The chord is sent with no wait for the app's answer, which costs at least the app's round
    // trip (hundreds of milliseconds here). The bound covers the control socket's own cost — a
    // connection and a session turn per request, tens of milliseconds on a shared node — and
    // still fails on any wait for the box: that wait is the answer itself.
    assert!(
        asked.elapsed() < std::time::Duration::from_millis(250),
        "the chord follows the press with no wait for the app's answer: {:?}",
        asked.elapsed()
    );

    // The box the press made took the chord: the words' menu stands in it.
    wait_drawn(&device, "Bold");
    wait_drawn(&device, "Italic");
    assert!(
        !named(&device, "Bold").is_empty(),
        "the words' menu stands in the box the press opened\n{}",
        device.diagnostic()
    );
}

/// The keyboard reference opens from the deck's Help, and its own Close shuts it while the deck
/// stands: the window's Close goes by the same word, and the dialog's answers first.
#[test]
fn the_references_close_shuts_it_and_the_deck_stays() {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    // The package this run built, and the runtime its window runs on, as a device the person
    // installed it on has them; no development session serves it, so its workspace host opens on
    // the person's own call.
    crate::common::dev_apps::install_named(&device.store(), &[SLIDES]);
    crate::common::dev_apps::install_runtimes(&device.store().join("runtimes"));
    device.start();
    install_in_workspace(&device, SLIDES);
    device.open(SLIDES);
    device.wait_for_window(SLIDES);

    press(&device, "Help");
    // The reference stands in the window: its own Close is the second one the session shows.
    wait_two_closes(&device);

    press(&device, "Close");

    // The reference shut, and the deck stands as it was: the window never went with it.
    assert!(
        window(&device, SLIDES).is_some(),
        "the deck's window stands after the reference's Close\n{}",
        device.diagnostic()
    );
    let deadline = tilo_test_env::hang_deadline();
    while named(&device, "Close").into_iter().filter(drawn).count() > 1 {
        assert!(
            std::time::Instant::now() < deadline,
            "the reference's Close is gone, the chrome's stands: {:?}\n{}",
            named(&device, "Close"),
            device.diagnostic()
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(
        named(&device, "Add slide").into_iter().any(|t| drawn(&t)),
        "the deck stands as it was\n{}",
        device.diagnostic()
    );
}
