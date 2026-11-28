//! A shell's motion leaves the pixels a whole repaint leaves: quick settings opens and closes over
//! the shell, and every state it rests in equals the same state drawn whole.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::panic, reason = "test fixture")]

use std::time::Duration;

use serde_json::{Map, Value, json};
use tilo_compositor::{OutputConfig, Screenshot};
use tilo_session::{Options, Session};
use tilo_session_core::shell::OVERLAYS;

const PERSON: &str = "Pat";
const APPEARANCE: &str = "settings/appearance";
const QUICK: &str = "quick-settings";
const FRAME: Duration = Duration::from_millis(1);
const WIDTH: i32 = 1280;
const HEIGHT: i32 = 800;

fn session() -> Session {
    let options = Options {
        person: PERSON.to_owned(),
        collab: false,
        services: vec![Box::new(settings_sections::service::SettingsService::new())],
        ..Options::default()
    };
    let mut session =
        crate::common::headless_on(&[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)], options);
    // Nothing of the shell's own teaching stands in these captures: the person turned control
    // hints off, as their switch in Settings does.
    session
        .invoke(
            "settings/control-hints",
            "show-control-hints",
            &Map::from_iter([("enabled".to_owned(), json!(false))]),
        )
        .expect("the control hints are turned off");
    session
}

/// Run the frames a motion of the shell takes to come to rest: one draws the change, and the rest
/// until the compositor owes no frame.
fn settle(session: &mut Session) {
    session.step(FRAME).expect("step");
    crate::common::until(session, "the shell rests", |session| {
        !session.compositor().owes_frame()
    });
}

/// The time the session publishes, as the bar shows it.
fn clock(session: &Session) -> String {
    let said = session.read("session:time").expect("the time");
    said["clock"].as_str().expect("a clock").to_owned()
}

/// Set an appearance field through its own published setter.
fn set_field(session: &mut Session, field: &str, value: &Value) {
    let arguments: Map<String, Value> = Map::from_iter([("value".to_owned(), value.clone())]);
    let verb = settings_store::workspace::verb(field);
    session
        .invoke(APPEARANCE, &verb, &arguments)
        .expect("the section takes it");
}

/// Draw the shell whole: another look is a new theme, and back is the same state from nothing.
fn whole_repaint(session: &mut Session, mode: &str) {
    let other = if mode == "dark" { "light" } else { "dark" };
    set_field(session, "mode", &json!(other));
    settle(session);
    set_field(session, "mode", &json!(mode));
    settle(session);
}

fn overlay(session: &mut Session, verb: &str) {
    let arguments: Map<String, Value> = Map::from_iter([("part".to_owned(), json!(QUICK))]);
    session
        .invoke(OVERLAYS, verb, &arguments)
        .expect("the panel answers");
}

/// The pixels of the two frames that differ by more than one step of a channel, and the first of
/// them: a damage edge's own antialiasing may round by one, and a stale pixel is not that.
fn differing(left: &Screenshot, right: &Screenshot) -> Option<(usize, usize)> {
    let mut at: Vec<usize> = Vec::new();
    let pairs = left.rgba.chunks_exact(4).zip(right.rgba.chunks_exact(4));
    for (index, (mine, theirs)) in pairs.enumerate() {
        if mine.iter().zip(theirs).any(|(a, b)| a.abs_diff(*b) > 1) {
            at.push(index);
        }
    }
    (!at.is_empty()).then(|| (at.len(), at[0]))
}

/// The state now and the same state drawn whole, taken again where the clock crossed a minute.
fn pair(session: &mut Session, mode: &str, name: &str) -> (Screenshot, Screenshot) {
    for _ in 0..3 {
        let minute = clock(session);
        let drawn = crate::common::shot(session, name);
        whole_repaint(session, mode);
        let repainted = crate::common::shot(session, &format!("{name}-repainted"));
        if clock(session) == minute {
            return (drawn, repainted);
        }
    }
    panic!("{name}: the clock crossed a minute through three tries");
}

/// Quick settings opens and closes: each state equals the whole repaint; rest draws nothing.
#[test]
fn a_shells_motion_leaves_the_pixels_a_whole_repaint_leaves() {
    let _home = tilo_test_env::TestHome::new().expect("a home for the session");
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    settle(&mut session);
    for mode in ["dark", "light"] {
        set_field(&mut session, "mode", &json!(mode));
        settle(&mut session);
        let mut seen = Vec::new();
        for (state, step) in [("at-rest", 0), ("quick-settings", 1), ("closed", 2)] {
            if step == 1 {
                overlay(&mut session, "open-surface");
            } else if step == 2 {
                overlay(&mut session, "close-surface");
            }
            settle(&mut session);
            let name = format!("shell-motion-{mode}-{state}");
            let (frame, repainted) = pair(&mut session, mode, &name);
            let differs = differing(&frame, &repainted);
            assert_eq!(differs, None, "{mode} {state}: not a whole repaint's frame");
            seen.push(frame);
        }
        assert!(differing(&seen[0], &seen[1]).is_some(), "{mode}: it drew");
        let drawn = session.shell_work().expect("the shell's work").drawn;
        for _ in 0..30 {
            session.step(FRAME).expect("step");
        }
        let after = session.shell_work().expect("the shell's work").drawn;
        assert_eq!(after, drawn, "{mode}: a shell at rest draws no frame");
    }
}
