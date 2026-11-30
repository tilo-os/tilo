//! Where the bar's panels stand: a panel opened from the bar hangs over the windows against the
//! edge it belongs to, a gutter in from the window's own edge, never at the window's leading
//! gutter wherever the control that opened it stands.
//!
//! A phone has no room beside a panel, so there it takes the shell's width, between equal
//! gutters. The workspace menu is the bar's own menu: it hangs under its chip, lined up with the
//! chip's leading edge, at every width.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use std::time::Duration;

use serde_json::{Map, Value};
use tilo_compositor::OutputConfig;
use tilo_session::{Options, Session};

use crate::common::{PERSON, press, until};

/// The gap a panel keeps from the window's edge, as the shell lays it out.
const GUTTER: f64 = 8.0;
/// The width of the roster's panel on a desktop.
const PEOPLE_WIDTH: f64 = 400.0;
/// The width of the quick settings' panel on a desktop.
const QUICK_WIDTH: f64 = 360.0;

/// A session on `width` by `height` showing a workspace named `Work`, its shell laid out.
fn session_at(width: i32, height: i32) -> Session {
    let mut session = crate::common::headless_on(
        &[OutputConfig::new("HEADLESS-1", width, height)],
        Options {
            person: PERSON.to_owned(),
            collab: false,
            ..Options::default()
        },
    );
    session
        .handle()
        .replace_tree(crate::common::tree::layout_tree());
    until(&mut session, "the shell's bar", |session| {
        session.shell_control("Work").is_some()
    });
    session
}

/// The room of the panel `name` on the shell, as assistive technology reads it: the widest node
/// named so, which is the panel's box around the words and controls it holds. A panel still
/// arriving has no box yet, and the control that opened it is named alike, so only a box as wide
/// as a panel counts.
fn laid_out_panel(session: &Session, name: &str) -> Option<(f64, f64, f64, f64)> {
    session
        .shell_controls(name)
        .into_iter()
        .max_by(|a, b| (a.2 * a.3).total_cmp(&(b.2 * b.3)))
        .filter(|(_, _, width, height)| *width > 200.0 && *height > 0.0)
}

#[track_caller]
fn panel(session: &Session, name: &str) -> (f64, f64, f64, f64) {
    laid_out_panel(session, name)
        .unwrap_or_else(|| panic!("the shell shows a panel named {name}, laid out"))
}

/// `actual` stands where `expected` says, to the pixel the panel is laid out at.
#[track_caller]
fn near(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 0.5,
        "{what}: {actual} is not {expected}"
    );
}

/// Open who is here through the session's own action, and wait for its panel.
fn open_who_is_here(session: &mut Session) {
    session
        .invoke("session:people", "show", &Map::new())
        .expect("who is here opens");
    until(session, "the roster's panel", |session| {
        crate::common::shell_here(session) == "people"
            && laid_out_panel(session, "People").is_some()
    });
}

/// Show the surface `surface` over the shell through the layout's own `show-surface`, as the
/// bar's status does, and wait for it.
fn show(session: &mut Session, surface: &str) {
    session
        .invoke(
            "desktop:overlays",
            "show-surface",
            &Map::from_iter([("surface".to_owned(), Value::String(surface.to_owned()))]),
        )
        .expect("the surface opens");
    until(session, "the surface", |session| {
        crate::common::shell_here(session) == surface
    });
}

/// The bar's bottom edge, as the workspace chip's does: the row the bar stands in.
fn bar_bottom(session: &Session) -> f64 {
    session
        .shell_control("Work")
        .map_or(0.0, |(_, y, _, height)| y + height)
}

/// Who is here hangs at the window's trailing gutter, under the bar.
#[test]
fn who_is_here_stands_at_the_trailing_gutter() {
    let mut session = session_at(1280, 800);
    let bar = bar_bottom(&session);
    open_who_is_here(&mut session);
    let (x, y, width, height) = panel(&session, "People");
    near(x + width, 1280.0 - GUTTER, "the panel's trailing edge");
    near(width, PEOPLE_WIDTH, "the panel's width");
    assert!(
        y >= bar - 0.5,
        "the panel hangs under the bar, not over it: {y} against {bar}"
    );
    assert!(height > 0.0, "the panel is laid out");
}

/// The quick settings hang at the window's trailing gutter, under the bar.
#[test]
fn quick_settings_stand_at_the_trailing_gutter() {
    let mut session = session_at(1280, 800);
    let bar = bar_bottom(&session);
    show(&mut session, "quick-settings");
    until(&mut session, "the panel's heading", |session| {
        laid_out_panel(session, "Quick settings").is_some()
    });
    let (x, y, width, height) = panel(&session, "Quick settings");
    near(x + width, 1280.0 - GUTTER, "the panel's trailing edge");
    near(width, QUICK_WIDTH, "the panel's width");
    assert!(
        y >= bar - 0.5,
        "the panel hangs under the bar, not over it: {y} against {bar}"
    );
    assert!(height > 0.0, "the panel is laid out");
}

/// The workspace menu hangs under its chip, lined up with the chip's leading edge.
#[test]
fn the_workspace_menu_hangs_under_its_chip() {
    let mut session = session_at(1280, 800);
    let (chip_x, chip_y, _, chip_height) =
        session.shell_control("Work").expect("the workspace chip");
    press(&mut session, "Work");
    until(&mut session, "the workspace menu", |session| {
        session.shell_control("New workspace").is_some()
    });
    let (x, y, width, _) = session
        .shell_control("New workspace")
        .expect("the menu's first row");
    assert!(
        y >= chip_y + chip_height - 0.5,
        "the menu hangs under the chip: {y} against {}",
        chip_y + chip_height
    );
    assert!(
        x >= chip_x - 1.0 && x <= chip_x + 48.0,
        "the menu's rows stand at the chip's leading edge: {x} against {chip_x}"
    );
    assert!(
        x + width <= 1280.0,
        "the menu stays on the window: {} past its edge",
        x + width
    );
}

/// A phone has no room beside a panel: both fill the shell's width, between equal gutters.
#[test]
fn a_phones_panels_fill_the_shell_between_equal_gutters() {
    for (width, height) in [(390, 844), (320, 568)] {
        let mut session = session_at(width, height);
        let window = f64::from(width);

        open_who_is_here(&mut session);
        let (x, _, panel_width, _) = panel(&session, "People");
        near(x, GUTTER, "the roster's leading gutter");
        near(
            x + panel_width,
            window - GUTTER,
            "the roster's trailing gutter",
        );
        session
            .invoke(
                "desktop:overlays",
                "close-surface",
                &Map::from_iter([("part".to_owned(), Value::String("people".to_owned()))]),
            )
            .expect("the roster closes");
        until(&mut session, "the roster gone", |session| {
            crate::common::shell_here(session) == "none"
        });

        show(&mut session, "quick-settings");
        until(&mut session, "the panel's heading", |session| {
            laid_out_panel(session, "Quick settings").is_some()
        });
        let (x, _, panel_width, _) = panel(&session, "Quick settings");
        near(x, GUTTER, "the quick settings' leading gutter");
        near(
            x + panel_width,
            window - GUTTER,
            "the quick settings' trailing gutter",
        );
        session.step(Duration::from_millis(1)).expect("a turn");
    }
}
