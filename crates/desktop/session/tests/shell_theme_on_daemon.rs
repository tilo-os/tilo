//! The person's appearance reaches the shell a device's daemon runs: the settings service's own
//! published setters, the ones Settings' Appearance page and Quick Settings run, restyle the
//! shell as it stands — its bar's ground, its labels and its dock — with no restart.
//!
//! The session here is the shell of a device daemon of the test's own
//! ([`crate::common::on_its_daemon_with`]), the way a person's computer runs it. A change kept in
//! the person's workspace round-trips through the daemon, so a shell that reads the settings only
//! where it starts draws the old theme until it starts again; this proves it follows the change
//! where it lands.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use std::time::Duration;

use serde_json::{Map, Value, json};
use tilo_compositor::{OutputConfig, Screenshot};
use tilo_session::{Options, Session};

const WIDTH: i32 = crate::common::WIDTH;
const HEIGHT: i32 = crate::common::HEIGHT;
/// The person's appearance section, as the settings service publishes it.
const APPEARANCE: &str = "settings/appearance";

/// The person's settings, kept by the shell of a device daemon of the test's own: where a person's
/// settings are kept on the computer they use.
fn session(root: &std::path::Path) -> Session {
    let mut session = crate::common::on_its_daemon_with(
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
        |_device| Options {
            services: vec![Box::new(settings_sections::service::SettingsService::new())],
            collab: false,
            app_socket: tilo_session::AppSocket::At(root.join("app_wire.sock")),
            ..Options::default()
        },
    );
    session.step(Duration::from_millis(1)).expect("a pass");
    session
}

fn step(session: &mut Session, frames: usize) {
    for _ in 0..frames {
        session.step(Duration::from_millis(1)).expect("step");
    }
}

/// Set the field `field` of the appearance section through the field's own published setter: what
/// Settings' Appearance page and Quick Settings run.
fn set_field(session: &mut Session, field: &str, value: &Value) {
    let arguments: Map<String, Value> = json!({ "value": value })
        .as_object()
        .expect("an object")
        .clone();
    session
        .invoke(
            APPEARANCE,
            &settings_store::workspace::verb(field),
            &arguments,
        )
        .unwrap_or_else(|error| panic!("set {field}: {error:?}"));
}

/// How light the bar's ground reads: 0 is black, 1 is white.
fn grounds(session: &mut Session) -> f64 {
    let shot = session
        .compositor()
        .screenshot("HEADLESS-1")
        .expect("the session draws its display");
    relative_luminance(&bar_ground(&shot))
}

/// The colour most of the bar band's pixels are: the ground a person reads the bar on.
fn bar_ground(shot: &Screenshot) -> [u8; 3] {
    let scale = f64::from(shot.width) / f64::from(WIDTH);
    let band = 48.0 * scale;
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    for y in 0..shot.height.min(u32::try_from(band as i64).unwrap_or(0)) {
        for x in 0..shot.width {
            if let Some(pixel) = shot.pixel(x, y) {
                *counts.entry([pixel[0], pixel[1], pixel[2]]).or_default() += 1;
            }
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(color, _)| color)
        .expect("the bar has pixels")
}

/// How light a pixel reads, on the WCAG scale: 0 is black, 1 is white.
fn relative_luminance(pixel: &[u8]) -> f64 {
    let channel = |value: u8| {
        let value = f64::from(value) / 255.0;
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(pixel[0]) + 0.7152 * channel(pixel[1]) + 0.0722 * channel(pixel[2])
}

/// The appearance the shell draws follows the person's setting as it lands, on the shell a
/// device's daemon runs: choosing the light theme and its mode restyles the bar live, and
/// choosing the dark one restyles it back, with no session started between the two.
#[test]
fn a_setting_chosen_in_settings_restyles_the_shell_its_daemon_runs() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = session(root.path());
    // The settings service publishes on a pass of its own, once the daemon serves its person.
    crate::common::wait_for(
        &mut session,
        "the settings the session publishes",
        |session| session.read(APPEARANCE),
    );
    step(&mut session, 60);

    // The session's presentation theme is the fixture one, which is dark; the light theme the
    // person chooses must reach the bar as it stands.
    let before = grounds(&mut session);
    set_field(&mut session, "light_theme", &json!("paper-light"));
    set_field(&mut session, "mode", &json!("light"));
    step(&mut session, 200);
    let light = grounds(&mut session);
    assert!(
        light > 0.5,
        "the bar's ground turns light when the person chooses the light theme: {before} to {light}"
    );

    set_field(&mut session, "dark_theme", &json!("tilo-dark"));
    set_field(&mut session, "mode", &json!("dark"));
    step(&mut session, 200);
    let dark = grounds(&mut session);
    assert!(
        dark < 0.2,
        "the bar's ground turns dark when the person chooses the dark theme: {light} to {dark}"
    );
}
