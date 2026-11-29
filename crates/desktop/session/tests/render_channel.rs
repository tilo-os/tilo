//! A tilolang window keeps the render channel it opens with, and a screenshot taken right after
//! it opens is prompt.
//!
//! A window process connects to its workspace's render service before it is bound to an app. When
//! the broker moves the window to another service — a workspace whose membership settles after
//! the window did — the old channel is closed and the window draws its first frame again on a new
//! one. A screenshot settles every surface's draws before it reads back, so a draw that does not
//! finish can hold the picture for as long as the surface takes to draw again.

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
    device.start();
    tilo_test_env::wait_for(format!("{} showing a workspace", device.label), || {
        device.showing().filter(|showing| !showing.is_empty())
    });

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
