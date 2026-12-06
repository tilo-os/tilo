//! A tilolang window keeps the render channel it opens with, takes a screenshot promptly, and
//! draws the appearance the person chose.
//!
//! A window process connects to its workspace's render service before it is bound to an app. When
//! the broker moves the window to another service — a workspace whose membership settles after
//! the window did — the old channel is closed and the window draws its first frame again on a new
//! one. A screenshot settles every surface's draws before it reads back, so a draw that does not
//! finish can hold the picture.
//!
//! The appearance is switched as a person presses it, without waiting for the call's receipt: the
//! window draws the new theme on its next frame, with the session's store the record of it, and
//! the switch leaves the app's instance link open.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::time::{Duration, Instant};

use serde_json::json;

use crate::common::people::{Device, Person};

/// The tilolang app whose window this test opens.
const APP: &str = "so.tilo.tasks";

/// How long a screenshot may take. A settled capture of the headless desktop takes about a
/// second; a surface whose draw cannot finish held one for fifteen.
const PROMPT: Duration = Duration::from_secs(5);

/// Install `APP` and the runtimes it draws on into `device`'s store, before its session starts,
/// as a device carrying the tree's seeded tilolang apps holds them.
fn install(device: &mut Device) {
    let installed = crate::common::dev_apps::install_named(&device.store(), &["so.tilo.tasks"]);
    assert_eq!(installed, ["so.tilo.tasks"], "Tasks is installed");
    crate::common::dev_apps::install_runtimes(&device.directory().join("data/tilo-apps/runtimes"));
    let trusted = crate::common::dev_apps::runtimes().trusted.clone();
    device.env("TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE", trusted);
    device.seed_apps();
}

/// Start `device`'s session and wait until it holds the workspace in front: an open reaches a
/// workspace the device has joined, not one a start is still finding.
fn start(device: &mut Device) {
    device.start();
    // A start that joins gives up the workspace it started with for the one it joined: the
    // workspace to wait for is the one the device keeps, then shows.
    let held = tilo_test_env::wait_for(format!("{} to hold a workspace", device.label), || {
        device.held().into_iter().next()
    });
    device.wait_showing(&held);
}

/// Keep what `device` shows now as `name`.png, and answer how long the session took to settle it
/// and write it.
fn screenshot(device: &Device, name: &str) -> Duration {
    let picture = device.directory().join(format!("{name}.png"));
    let began = Instant::now();
    let answer = device.ask(&json!({
        "op": "snapshot",
        "path": picture.to_str().expect("a path the session reads"),
    }));
    let took = began.elapsed();
    assert!(
        answer.get("ok").is_some(),
        "the screenshot {name} is kept: {answer}\n{}",
        device.warnings()
    );
    took
}

/// The frames the compositor has taken of `APP`'s window: what a wait for the window to draw
/// again reads.
fn window_frames(device: &Device) -> u64 {
    let answer = device.ask(&json!({"op": "windows", "app_id": APP}));
    answer["answer"]["windows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["app_id"] == APP))
        .and_then(|row| row["frames"].as_u64())
        .unwrap_or_else(|| panic!("{APP}'s window is in {}'s list: {answer}", device.label))
}

/// The appearance setter, as the catalogue offers it: read once, so a switch later in the test
/// needs no another listing of everything the session offers.
fn appearance_setter(device: &Device) -> tilo_actions::remote::RemoteActionTarget {
    tilo_test_env::wait_for(
        format!("{} to publish the appearance's set-dark-mode", device.label),
        || device.offered("settings/appearance", "set-dark-mode"),
    )
}

/// Choose the person's appearance, dark or light, as Settings' setter does: the mode every window
/// and the shell read. The call is not held for its receipt: a person's press does not wait for
/// the record of it, and the window must draw the theme they chose either way.
fn choose(device: &Device, setter: &tilo_actions::remote::RemoteActionTarget, dark: bool) {
    let answer = device.act(setter, &json!({ "on": dark }));
    assert!(
        answer.get("error").is_none(),
        "{} switches the appearance: {answer}\n{}",
        device.label,
        device.warnings()
    );
}

/// What the picture at `name.png` shows in the middle of the display: the ground the app's
/// window draws on, which is the theme.
fn ground(device: &Device, name: &str) -> [u8; 4] {
    let path = device.directory().join(format!("{name}.png"));
    let picture = image::open(&path)
        .unwrap_or_else(|error| panic!("{} reads: {error}", path.display()))
        .into_rgba8();
    picture
        .get_pixel(picture.width() / 2, picture.height() / 2)
        .0
}

/// Whether `ground` is a dark theme's: the light themes' grounds are near white.
fn dark(ground: [u8; 4]) -> bool {
    u32::from(ground[0]) + u32::from(ground[1]) + u32::from(ground[2]) < 3 * 128
}

#[test]
fn a_tl_windows_first_screenshot_is_prompt_and_its_render_channel_stays() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The broker says which service it places a window on, and when a workspace changes hands,
    // below `warn`: what a dropped channel's cause is read from.
    crate::common::people::log_sessions_at(
        "warn,tilo_render_service=info,tilo_session::render=info",
    );
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    install(&mut device);
    start(&mut device);

    let opened_at = device.log().lines().count();
    device.open(APP);
    device.wait_for_window(APP);
    // The window draws on the service the broker placed it on, and its log says it never asked
    // for another: a channel that went away is what the first frame would have lost.
    let placed = tilo_test_env::wait_for(format!("the broker to place {APP}'s window"), || {
        device
            .log()
            .lines()
            .skip(opened_at)
            .find(|line| line.contains("app connected app=tilolang-window workspace="))
            .map(str::to_owned)
    });
    eprintln!("{APP}'s window draws on {}", placed.trim());
    let first = screenshot(&device, "first-shot");
    assert!(
        first < PROMPT,
        "the screenshot right after {APP} opened took {first:?}, not under {PROMPT:?}\n{}",
        device.warnings()
    );

    let log = device.log();
    assert!(
        !log.contains("render service gone"),
        "{APP}'s window kept its render channel from its first frame\n{}",
        device.warnings()
    );
    device.stop();
}

#[test]
fn a_screenshot_after_a_theme_switch_shows_the_new_theme() {
    let _settled = tilo_ui_base::motion::testing::settled();
    crate::common::people::log_sessions_at("warn,tilo_render_service=info");
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    install(&mut device);
    start(&mut device);
    device.open(APP);
    device.wait_for_window(APP);

    let appearance = appearance_setter(&device);
    // The walk's shots are of the light theme unless a step says dark.
    choose(&device, &appearance, false);
    let light = screenshot(&device, "theme-light");
    let light_ground = ground(&device, "theme-light");
    eprintln!("theme: light shot {light:?}, ground {light_ground:?}");
    assert!(
        !dark(light_ground),
        "the light theme's shot is light: {light_ground:?}\n{}",
        device.warnings()
    );

    // The press is not held for its receipt: the window draws the change on its next frame,
    // never when the device's daemon records the call.
    let before = window_frames(&device);
    let switched = Instant::now();
    choose(&device, &appearance, true);
    tilo_test_env::wait_for(
        format!("{APP}'s window to draw again in the dark theme"),
        || (window_frames(&device) > before).then_some(()),
    );
    let dark_at = switched.elapsed();
    let dark_shot = screenshot(&device, "theme-dark");
    let dark_ground = ground(&device, "theme-dark");
    eprintln!("theme: dark drawn at {dark_at:?}, shot {dark_shot:?}, ground {dark_ground:?}");
    assert!(
        dark(dark_ground),
        "the screenshot after the switch shows the dark theme: {dark_ground:?}\n{}",
        device.warnings()
    );

    // Back to light: the other direction must land too.
    let before = window_frames(&device);
    let switched = Instant::now();
    choose(&device, &appearance, false);
    tilo_test_env::wait_for(
        format!("{APP}'s window to draw again in the light theme"),
        || (window_frames(&device) > before).then_some(()),
    );
    let back_at = switched.elapsed();
    let light_again = screenshot(&device, "theme-light-again");
    let light_again_ground = ground(&device, "theme-light-again");
    eprintln!(
        "theme: light again drawn at {back_at:?}, shot {light_again:?}, ground {light_again_ground:?}"
    );
    assert!(
        !dark(light_again_ground),
        "the screenshot after switching back shows the light theme: {light_again_ground:?}\n{}",
        device.warnings()
    );

    // The switch is the settings' alone: the window's instance link stays open, so what its app
    // sends keeps reaching it after the appearance changed.
    let log = device.log();
    for lost in [
        format!("a window refused what its app sent app={APP}"),
        format!("the app's connection failed app={APP}"),
    ] {
        assert!(
            !log.contains(&lost),
            "{APP}'s instance link stayed open across the appearance switch: `{lost}`\n{}",
            device.warnings()
        );
    }
    device.stop();
}
