//! A window's own controls are system functionality: a phone's packed window reaches them all.
//! Its bar keeps the History control at every width, and the window's own menu carries the controls
//! the bar has no room for — Search and Share — so none of them leaves the window.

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

use tilo_compositor::{KeyRepeat, OutputConfig};
use tilo_session::{Options, Session};

use crate::common::{PERSON, headless_on, notebook, on_screen_at, press_where, wait_for};

/// The window's History control in its bar, as its app names it.
const HISTORY_CONTROL: &str = "History of this window";
/// The rows a tight window's menu keeps for it: the controls its bar has no room for.
const MENU_ROWS: [&str; 2] = ["Search this window", "Share this window"];
/// The window's own menu, in the pill at the trailing end of its bar.
const WINDOW_MENU: &str = "This window";

/// The widths a phone's output has, which a window fills: at these a window's bar is compact.
const PHONE_WIDTHS: [(i32, i32); 2] = [(320, 568), (390, 844)];

/// A session with the tilolang shell as its whole screen on `width` by `height`, holding a note
/// for each of `titles` (the first is the one in front).
fn session_at(width: i32, height: i32, titles: &[&str]) -> (Session, Vec<String>) {
    let (notebook, notes) = notebook(titles);
    let mut session = headless_on(
        &[OutputConfig::new("HEADLESS-1", width, height)],
        Options {
            person: PERSON.to_owned(),
            collab: false,
            services: vec![Box::new(notebook)],
            ..Options::default()
        },
    );
    session.compositor().set_key_repeat(KeyRepeat {
        delay: Duration::from_secs(1),
        rate: 0,
    });
    (session, notes)
}

/// Let the session take `frames` turns of a display's refresh.
fn frames(session: &mut Session, frames: u32) {
    for _ in 0..frames {
        session
            .step(Duration::from_millis(16))
            .expect("a turn of the session");
    }
}

/// Place `resource` on the workspace in front, in a strip of its own: the place's id.
fn place(session: &mut Session, resource: &str) -> u64 {
    let before: Vec<String> = crate::common::places(session)
        .into_iter()
        .map(|place| place.key)
        .collect();
    let arguments = serde_json::json!({
        "resource": resource,
        "x": 20,
        "y": 20,
        "width": 480,
        "height": 360,
    })
    .as_object()
    .expect("an object")
    .clone();
    session
        .invoke("shell:layout", "place", &arguments)
        .unwrap_or_else(|error| panic!("place {resource}: {error:?}"));
    let made = crate::common::wait_for(session, "the place is in the record", |session| {
        crate::common::places(session)
            .into_iter()
            .find(|place| !before.contains(&place.key))
    });
    crate::common::number(&made.key)
}

/// The name the shell shows the place `key` by, as its window's bar reads it.
fn shown_as(session: &Session, key: u64) -> String {
    crate::common::layout(session)
        .places
        .into_iter()
        .find(|place| place.key == key.to_string())
        .map_or_else(
            || panic!("the shell holds a place {key}"),
            |place| place.name,
        )
}

/// Where the window's menu stands: the "This window" control inside its frame.
fn window_menu(session: &Session, window: &str) -> Option<(f64, f64, f64, f64)> {
    let frame = session
        .shell_controls(window)
        .into_iter()
        .max_by(|a, b| (a.2 * a.3).total_cmp(&(b.2 * b.3)))?;
    session
        .shell_controls(WINDOW_MENU)
        .into_iter()
        .filter(|&(x, y, w, h)| {
            let (across, down) = (x + w / 2.0, y + h / 2.0);
            w * h < frame.2 * frame.3
                && across >= frame.0
                && across <= frame.0 + frame.2
                && down >= frame.1
                && down <= frame.1 + frame.3
        })
        .min_by(|a, b| (a.2 * a.3).total_cmp(&(b.2 * b.3)))
}

/// Press the window menu of the window named `window`.
fn press_window_menu(session: &mut Session, window: &str) {
    press_where(session, &format!("the menu of {window}"), |session| {
        window_menu(session, window)
    });
}

/// At every width a phone's display has, a window keeps its History, its Search and its Share: the
/// bar carries History at every width, and the window's own menu the two controls the bar has no
/// room for. No row repeats a control the bar draws.
#[test]
fn a_narrow_windows_controls_are_reachable_from_the_window() {
    let _settled = tilo_ui_base::motion::testing::settled();
    for (width, height) in PHONE_WIDTHS {
        let (mut session, notes) = session_at(width, height, &["Groceries"]);
        let note = notes.first().expect("a note").clone();
        let key = place(&mut session, &note);
        let shown = shown_as(&session, key);

        // The bar keeps the window's way into History at a phone's width.
        wait_for(
            &mut session,
            format!("the {width}x{height} window's History control"),
            |session| on_screen_at(session, HISTORY_CONTROL, width, height),
        );

        // The window's own menu carries the controls a narrow bar has no room for.
        press_window_menu(&mut session, &shown);
        frames(&mut session, 20);
        for row in MENU_ROWS {
            assert!(
                on_screen_at(&session, row, width, height).is_some(),
                "{width}x{height}: the window's menu offers {row:?}; the menu says {:?}",
                session.accessible_labels()
            );
        }
    }
}
