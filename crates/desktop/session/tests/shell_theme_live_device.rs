//! The person's appearance reaches the shell of a real session their device's daemon started:
//! the settings service's own dark-mode switch, the one Quick Settings' tile and
//! `tilo do set-dark-mode` run, restyles the bar as the person watches, with no restart.
//!
//! The session here is the real program its daemon started ([`crate::common::people::Device`]),
//! on its own loop: nothing steps it by hand, so a theme that reaches the shell only when
//! something else wakes the session fails here.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "test fixtures: a failed step is the assertion, and the device lives until the \
              session ends"
)]

use std::time::{Duration, Instant};

use serde_json::json;

use crate::common::people::{Device, Person};

/// How long a theme switch may take to reach the shell's own drawing: a person sees it at once.
const SWITCH: Duration = Duration::from_secs(2);

/// Whether the session's shell draws dark now.
fn draws_dark(device: &Device) -> Option<bool> {
    device
        .ask(&json!({ "op": "settings" }))
        .get("draws_dark")?
        .as_bool()
}

/// How light the bar's ground reads, from a picture of the whole display: 0 is black, 1 is white.
fn bar_ground(device: &Device, name: &str) -> f64 {
    let path = device.directory().join(format!("{name}.png"));
    let answer = device.ask(&json!({ "op": "snapshot", "path": path }));
    assert!(
        answer.get("error").is_none(),
        "{} shows its display: {answer}",
        device.label
    );
    let shot = image::open(&path)
        .unwrap_or_else(|error| panic!("{} reads: {error}", path.display()))
        .to_rgba8();
    // The bar's band across the top of the display, above where the tallest bar the person's size
    // setting draws ends.
    let band = (48.0 * f64::from(shot.width()) / f64::from(crate::common::WIDTH))
        .round()
        .max(1.0) as u32;
    let mut counts = std::collections::HashMap::<[u8; 3], usize>::new();
    for y in 0..shot.height().min(band) {
        for x in 0..shot.width() {
            let [r, g, b, _] = shot.get_pixel(x, y).0;
            *counts.entry([r, g, b]).or_default() += 1;
        }
    }
    let [r, g, b] = counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(colour, _)| colour)
        .expect("the bar has pixels");
    let channel = |value: u8| {
        let value = f64::from(value) / 255.0;
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

/// The person switches dark mode with the appearance section's own `set-dark-mode`, as Quick
/// Settings' tile does, and the shell draws it within [`SWITCH`].
fn switched(device: &Device, switch: &tilo_actions::remote::RemoteActionTarget, on: bool) {
    let asked = Instant::now();
    let answer = device.act_wait(switch, &json!({ "on": on }));
    assert!(
        answer.get("error").is_none(),
        "{} switches dark mode {on}: {answer}",
        device.label
    );
    while draws_dark(device) != Some(on) {
        assert!(
            asked.elapsed() < SWITCH,
            "{}'s shell drew the {} theme in the {:?} after the switch; it still says it draws \
             {:?}\n{}",
            device.label,
            if on { "dark" } else { "light" },
            SWITCH,
            draws_dark(device),
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The shell a device's daemon runs follows the appearance the person sets: its bar's ground
/// turns light from dark and dark again, on the same session, as the person switches.
#[test]
fn the_shell_its_daemon_runs_follows_the_persons_appearance_live() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    device.start();
    let switch = tilo_test_env::wait_for("the person's dark mode switch", || {
        device.offered("settings/appearance", "set-dark-mode")
    });

    // The theme the device starts in is the host's to choose; the switch is what this holds.
    switched(&device, &switch, false);
    // The switch reached the shell the daemon runs: it says it draws light, and its bar's ground
    // is drawn light, without the session starting again.
    let light = bar_ground(&device, "shell-light");
    assert!(
        light > 0.5,
        "{}'s bar draws the light theme the person switched to: its ground reads {light:.2}",
        device.label
    );

    switched(&device, &switch, true);
    let dark = bar_ground(&device, "shell-dark");
    assert!(
        dark < 0.2,
        "{}'s bar draws the dark theme again: its ground reads {dark:.2}",
        device.label
    );
}
