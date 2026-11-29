//! A person presents a deck from a laptop plugged into a television, in the real session a
//! device's daemon starts and the real Slides package: the slide fills the television, and the
//! laptop shows the speaker's view (the slide, the next one, the notes and the clock), in the
//! light theme and the dark one.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    reason = "test fixtures: a failed step is the assertion, and the device lives until the \
              session ends"
)]

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use tilo_actions::remote::RemoteActionTarget;

use crate::common::people::{Device, Person};

const SLIDES: &str = "so.tilo.slides";

/// The window of `app` as the device lists it now.
fn window(device: &Device, app: &str) -> Option<Value> {
    device.ask(&json!({"op": "windows"}))["answer"]["windows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["app_id"] == app).cloned())
}

/// Each window the device lists, by its app and where it stands: what a failed step says of them.
fn windows(device: &Device) -> Vec<String> {
    device.ask(&json!({"op": "windows"}))["answer"]["windows"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| format!("{} {} at {}", row["app_id"], row["kind"], row["rect"]))
                .collect()
        })
        .unwrap_or_default()
}

/// Wait until the deck's window stopped drawing for a while.
fn settled(device: &Device) {
    let frames = || window(device, SLIDES).map_or(0, |row| row["frames"].as_u64().unwrap_or(0));
    let mut last = frames();
    let mut since = Instant::now();
    let deadline = Instant::now() + tilo_test_env::hang_bound();
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let now = frames();
        if now != last {
            last = now;
            since = Instant::now();
        } else if since.elapsed() >= Duration::from_millis(800) {
            return;
        }
        assert!(Instant::now() < deadline, "the deck's window settles");
    }
}

/// Both displays as they show now, kept as `name.png` where `TL_SHELL_SHOTS` names: the laptop
/// on the left, the television on the right.
fn shot(device: &Device, name: &str) -> image::RgbaImage {
    let path = device.directory().join(format!("{name}.png"));
    let answer = device.ask(&json!({"op": "snapshot", "path": path}));
    assert!(answer.get("err").is_none(), "the displays: {answer}");
    let picture = image::open(&path).expect("the picture reads").to_rgba8();
    if let Some(dir) = std::env::var_os("TL_SHELL_SHOTS") {
        std::fs::create_dir_all(&dir).expect("the captures' directory");
        picture
            .save(std::path::Path::new(&dir).join(format!("{name}.png")))
            .expect("the capture written");
    }
    picture
}

/// The controls `device` shows whose name is `name` or starts with it, drawn or not.
fn named(device: &Device, name: &str) -> Vec<Value> {
    let answer = device.ask(&json!({"op": "list_targets", "prefixes": [name]}));
    answer["targets"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("the laptop lists its controls: {answer}"))
}

/// Click the control `name` where it is drawn, as a person does.
#[track_caller]
fn press(device: &Device, name: &str) {
    let drawn = |target: &Value| {
        target["name"] == name
            && target["rect"].as_array().is_some_and(|rect| {
                rect.len() == 4
                    && rect[2].as_f64().is_some_and(|width| width > 0.0)
                    && rect[3].as_f64().is_some_and(|height| height > 0.0)
            })
    };
    let deadline = Instant::now() + tilo_test_env::hang_bound();
    let target = loop {
        let listed = named(device, name);
        if let Some(target) = listed.iter().find(|target| drawn(target)) {
            break target.clone();
        }
        if Instant::now() >= deadline {
            shot(
                device,
                &format!("slides-presenting-no-{}", name.replace(' ', "-")),
            );
            panic!(
                "the deck's {name} is drawn: the laptop lists {listed:?}; its windows: {:?}",
                windows(device)
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let at = |index: usize| target["rect"][index].as_f64().expect("a rect of numbers");
    let answer = device.ask(&json!({
        "op": "click_at",
        "x": at(0) + at(2) / 2.0,
        "y": at(1) + at(3) / 2.0,
    }));
    assert!(answer.get("err").is_none(), "the deck's {name}: {answer}");
}

/// Install `app`, as this run built it, in the workspace this device holds and shows, as the
/// Store installs it: its package handed to the workspace's own install action. A workspace takes
/// the writes of the apps it runs, so a deck's slides are kept only once it runs Slides.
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

/// The colour the television shows near its lower left corner, where a new slide holds no words.
fn television_ground(picture: &image::RgbaImage) -> [u8; 3] {
    let [r, g, b, _] = picture.get_pixel(1440 + 192, 972).0;
    [r, g, b]
}

/// Whether the laptop shows a good part of its picture in `colour`: the slide in the speaker's
/// view, at least as large as a thumbnail.
fn laptop_shows(picture: &image::RgbaImage, colour: [u8; 3]) -> bool {
    let laptop = image::imageops::crop_imm(picture, 0, 0, 1440, 900).to_image();
    laptop
        .pixels()
        .filter(|pixel| pixel.0[..3] == colour)
        .count()
        > 40_000
}

#[test]
fn presenting_a_deck_puts_the_slide_on_the_television_and_the_speakers_view_on_the_laptop() {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    device.session_args(&[
        "--connector",
        "eDP-1",
        "--size",
        "1440x900",
        "--output",
        "HDMI-A-1=1920x1080@1440,0",
    ]);
    crate::common::dev_apps::install_named(&device.store(), &[SLIDES]);
    crate::common::dev_apps::install_runtimes(&device.store().join("runtimes"));
    device.start();
    install_in_workspace(&device, SLIDES);
    device.open(SLIDES);
    device.wait_for_window(SLIDES);
    let switch = tilo_test_env::wait_for("the person's dark mode switch", || {
        device.offered("settings/appearance", "set-dark-mode")
    });

    // The person adds a slide and presents, pressing the deck's buttons where they are drawn.
    settled(&device);
    press(&device, "Add slide");
    settled(&device);
    let before = television_ground(&shot(&device, "slides-presenting-before"));
    press(&device, "Present");

    // The slide fills the television, and the laptop shows the speaker's view of the same slide.
    let deadline = Instant::now() + tilo_test_env::hang_bound();
    let slide = loop {
        let picture = shot(&device, "slides-presenting");
        let on_television = television_ground(&picture);
        if on_television != before && laptop_shows(&picture, on_television) {
            break on_television;
        }
        if Instant::now() >= deadline {
            shot(&device, "slides-presenting-not-presented");
            panic!(
                "the slide fills the television and the speaker's view stands on the laptop: the \
                 television shows {on_television:?} (before Present {before:?}); the windows: \
                 {:?}; its Present: {:?}",
                windows(&device),
                named(&device, "Present")
            );
        }
        std::thread::sleep(Duration::from_millis(500));
    };

    for (dark, theme) in [(false, "light"), (true, "dark")] {
        let answer = device.act_wait(&switch, &json!({ "on": dark }));
        assert!(answer.get("err").is_none(), "the {theme} theme: {answer}");
        settled(&device);
        let picture = shot(&device, &format!("slides-presenting-{theme}"));
        assert_eq!(
            (picture.width(), picture.height()),
            (3360, 1080),
            "both displays side by side"
        );
        // The slide keeps its own colours in either theme, on the television and the laptop.
        assert_eq!(
            television_ground(&picture),
            slide,
            "the slide fills the television in the {theme} theme"
        );
        assert!(
            laptop_shows(&picture, slide),
            "the laptop shows the speaker's view of the slide in the {theme} theme"
        );
        // The speaker's view and the slide are different pictures.
        let laptop = image::imageops::crop_imm(&picture, 0, 0, 1440, 900).to_image();
        let television = image::imageops::crop_imm(&picture, 1440, 0, 1440, 900).to_image();
        assert_ne!(
            laptop.as_raw(),
            television.as_raw(),
            "the laptop shows the speaker's view, not the slide again"
        );
    }
}
