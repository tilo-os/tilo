//! A person presents a deck from a laptop plugged into a television, in the real session a
//! device's daemon starts and the real Slides package: the slide fills the television, and the
//! laptop shows the speaker's view (the slide, its notes, the next one and the controls), in the
//! light theme and the dark one, on a wide laptop and a narrow one.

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

/// The laptop the deck is presented from: its panel's size, and what its pictures are called.
#[derive(Clone, Copy)]
struct Laptop {
    width: u32,
    height: u32,
    name: &'static str,
}

/// The television beside every laptop.
const TELEVISION: (u32, u32) = (1920, 1080);

/// Both displays as they show now, kept where `TL_SHELL_SHOTS` names as `name.png` (the laptop on
/// the left, the television on the right) and as each display's own picture,
/// `name-laptop.png` and `name-television.png`.
fn shot(device: &Device, laptop: Laptop, name: &str) -> image::RgbaImage {
    let path = device.directory().join(format!("{name}.png"));
    let answer = device.ask(&json!({"op": "snapshot", "path": path}));
    assert!(answer.get("err").is_none(), "the displays: {answer}");
    let picture = image::open(&path).expect("the picture reads").to_rgba8();
    if let Some(dir) = std::env::var_os("TL_SHELL_SHOTS") {
        let dir = std::path::Path::new(&dir);
        std::fs::create_dir_all(dir).expect("the captures' directory");
        picture
            .save(dir.join(format!("{name}.png")))
            .expect("the capture written");
        let (laptop_picture, television_picture) = displays(&picture, laptop);
        laptop_picture
            .save(dir.join(format!("{name}-laptop.png")))
            .expect("the laptop's capture written");
        television_picture
            .save(dir.join(format!("{name}-television.png")))
            .expect("the television's capture written");
    }
    picture
}

/// What each display shows in `picture`: the laptop's panel, and the television beside it.
fn displays(picture: &image::RgbaImage, laptop: Laptop) -> (image::RgbaImage, image::RgbaImage) {
    (
        image::imageops::crop_imm(picture, 0, 0, laptop.width, laptop.height).to_image(),
        image::imageops::crop_imm(picture, laptop.width, 0, TELEVISION.0, TELEVISION.1).to_image(),
    )
}

/// The controls `device` shows whose name is `name` or starts with it, drawn or not.
fn named(device: &Device, name: &str) -> Vec<Value> {
    let answer = device.ask(&json!({"op": "list_targets", "prefixes": [name]}));
    answer["targets"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("the laptop lists its controls: {answer}"))
}

/// The control `name` as the laptop draws it now, if it is drawn.
fn drawn(device: &Device, name: &str) -> Option<Value> {
    named(device, name).into_iter().find(|target| {
        target["name"] == name
            && target["rect"].as_array().is_some_and(|rect| {
                rect.len() == 4
                    && rect[2].as_f64().is_some_and(|width| width > 0.0)
                    && rect[3].as_f64().is_some_and(|height| height > 0.0)
            })
    })
}

/// Click the control `name` where it is drawn, as a person does.
#[track_caller]
fn press(device: &Device, name: &str) {
    let deadline = Instant::now() + tilo_test_env::hang_bound();
    let target = loop {
        if let Some(target) = drawn(device, name) {
            break target;
        }
        assert!(
            Instant::now() < deadline,
            "the deck's {name} is drawn: the laptop lists {:?}; its windows: {:?}",
            named(device, name),
            windows(device)
        );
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

/// The colour the television shows near its lower left corner, below every word on a slide.
fn television_ground(picture: &image::RgbaImage, laptop: Laptop) -> [u8; 3] {
    let [r, g, b, _] = picture
        .get_pixel(laptop.width + TELEVISION.0 / 10, TELEVISION.1 * 9 / 10)
        .0;
    [r, g, b]
}

/// Whether the laptop shows a good part of its picture in `colour`: the slide in the speaker's
/// view, at least as large as a thumbnail.
fn laptop_shows(picture: &image::RgbaImage, laptop: Laptop, colour: [u8; 3]) -> bool {
    displays(picture, laptop)
        .0
        .pixels()
        .filter(|pixel| pixel.0[..3] == colour)
        .count()
        > 40_000
}

/// The deck the person presents, written from an outline: its slides' titles, bodies and notes.
const OUTLINE: &str = r#"[
  {"title": "Quarterly review", "body": "Where the team stands, and what comes next", "notes": "Welcome everyone. Thank the team for the numbers on the next slide."},
  {"title": "What we shipped", "body": "- Presenting on two screens\n- Speaker notes beside the slide\n- A clock that pauses", "notes": "Show the television, then the laptop."},
  {"title": "Next quarter", "body": "- Decks that work offline\n- Rehearsing together"}
]"#;

/// Write the open deck from [`OUTLINE`], through the deck's own Add slides action, as an agent
/// asked for a deck does.
fn write_the_deck(device: &Device) {
    let add_slides = tilo_test_env::wait_for("the deck's Add slides", || {
        device
            .actions()
            .iter()
            .find(|row| {
                row.app_id == SLIDES
                    && row.action.as_ref().is_some_and(|offered| {
                        offered.address.action.replace('-', "_") == "add_slides"
                    })
            })
            .map(crate::common::people::target)
    });
    let answer = device.act_wait(&add_slides, &json!({ "outline": OUTLINE }));
    assert!(
        answer.get("err").is_none() && answer["update"]["state"] != "failed",
        "the deck is written: {answer}"
    );
}

/// Present a written deck from `laptop` with the television beside it, and check both displays in
/// the light theme and the dark one.
fn presents_from(laptop: Laptop) {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    let size = format!("{}x{}", laptop.width, laptop.height);
    let television = format!(
        "HDMI-A-1={}x{}@{},0",
        TELEVISION.0, TELEVISION.1, laptop.width
    );
    device.session_args(&[
        "--connector",
        "eDP-1",
        "--size",
        &size,
        "--output",
        &television,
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

    // The deck is written, and the person presents it.
    settled(&device);
    write_the_deck(&device);
    tilo_test_env::wait_for("the written deck in the window", || {
        drawn(&device, "Slide 3")
    });
    settled(&device);
    let name = format!("slides-presenting-{}", laptop.name);
    let before = television_ground(&shot(&device, laptop, &format!("{name}-before")), laptop);
    // A narrow laptop keeps Present in the toolbar's overflow; the person presses its key.
    if drawn(&device, "Present").is_some() {
        press(&device, "Present");
    } else {
        let answer = device.ask(&json!({"op": "key", "key": "p"}));
        assert!(
            answer.get("err").is_none(),
            "the deck's Present key: {answer}"
        );
    }

    // The slide fills the television, and the laptop shows the speaker's view of the same slide.
    let deadline = Instant::now() + tilo_test_env::hang_bound();
    let slide = loop {
        let picture = shot(&device, laptop, &name);
        let on_television = television_ground(&picture, laptop);
        if on_television != before && laptop_shows(&picture, laptop, on_television) {
            break on_television;
        }
        if Instant::now() >= deadline {
            shot(&device, laptop, &format!("{name}-not-presented"));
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
    // The speaker's view reads the slide's own notes and the slide that comes next.
    for shown in ["Current", "Next slide", "End"] {
        assert!(
            named(&device, shown)
                .iter()
                .any(|target| target["name"] == shown),
            "the speaker's view shows {shown}"
        );
    }

    for (dark, theme) in [(false, "light"), (true, "dark")] {
        let answer = device.act_wait(&switch, &json!({ "on": dark }));
        assert!(answer.get("err").is_none(), "the {theme} theme: {answer}");
        settled(&device);
        let picture = shot(&device, laptop, &format!("{name}-{theme}"));
        // The slide keeps its own colours in either theme, on the television and the laptop.
        assert_eq!(
            television_ground(&picture, laptop),
            slide,
            "the slide fills the television in the {theme} theme"
        );
        assert!(
            laptop_shows(&picture, laptop, slide),
            "the laptop shows the speaker's view of the slide in the {theme} theme"
        );
        let (laptop_picture, television_picture) = displays(&picture, laptop);
        assert_ne!(
            image::imageops::crop_imm(&laptop_picture, 0, 0, laptop.width, laptop.height / 2)
                .to_image()
                .as_raw(),
            image::imageops::crop_imm(&television_picture, 0, 0, laptop.width, laptop.height / 2)
                .to_image()
                .as_raw(),
            "the laptop shows the speaker's view, not the slide again"
        );
    }
}

#[test]
fn presenting_a_deck_puts_the_slide_on_the_television_and_the_speakers_view_on_the_laptop() {
    presents_from(Laptop {
        width: 1440,
        height: 900,
        name: "wide",
    });
}

#[test]
fn a_narrow_laptop_keeps_the_whole_speakers_view() {
    presents_from(Laptop {
        width: 1024,
        height: 768,
        name: "narrow",
    });
}
