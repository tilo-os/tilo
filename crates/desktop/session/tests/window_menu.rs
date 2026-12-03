//! The window menu's `desktop:window-menu` reading over the real session: it offers the rows a
//! window has now, groups them, and choosing one sends the command that row means — the reading a
//! view draws, a script reads and an agent drives.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::time::Duration;

use crate::common::tree::layout_tree;
use serde_json::{Value, json};
use tilo_compositor::OutputConfig;
use tilo_desktop_model::{Layout, WindowWidth};
use tilo_session::shell::state::WINDOW_MENU;
use tilo_session::{Options, Session};

/// One display's refresh: how often the session asks its clients for their next frame.
const REFRESH: Duration = Duration::from_millis(16);

/// A headless session showing `tree` , with a turn taken so its shell has laid the windows out.
fn session_with(tree: Layout) -> Session {
    session_on(&[OutputConfig::new("HEADLESS-1", 1280, 800)], tree)
}

/// A headless session on `outputs` showing `tree` , laid out.
fn session_on(outputs: &[OutputConfig], tree: Layout) -> Session {
    let mut session = crate::common::headless_on(
        outputs,
        Options {
            collab: false,
            ..Options::default()
        },
    );
    session.handle().replace_tree(tree);
    session.step(REFRESH).expect("a turn of the session");
    session
}

/// The arguments of an invocation, as JSON spells them.
fn args(arguments: &Value) -> serde_json::Map<String, Value> {
    arguments.as_object().expect("an object").clone()
}

/// The window menu as the session reads it now.
fn menu(session: &Session) -> Value {
    session
        .read(WINDOW_MENU)
        .expect("the session publishes the window menu")
}

/// The labels of the menu's rows, in order; nothing while it is closed. A rule between groups is
/// not a row a person reads.
fn labels(reading: &Value) -> Vec<String> {
    reading["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|row| row["separator"] != json!(true))
        .map(|row| row["label"].as_str().expect("a label").to_owned())
        .collect()
}

/// The window's tab as the session publishes it, or `None` while the menu is closed.
fn menu_tab(reading: &Value) -> Option<String> {
    reading["tab"].as_str().map(str::to_owned)
}

tilo_test_env::scenario! {
    fn the_window_menu_opens_for_the_window_in_front_and_closes;

    phase a_menu_of_a_window_that_left_closes_and_offers_nothing;
    {
        let mut session = session_with(layout_tree());
        let mut tree = session.handle().read(Clone::clone);
        session
            .invoke(WINDOW_MENU, "open", &args(&json!({ "tab": "20" })))
            .expect("the menu opens for the window named");
        assert_eq!(menu_tab(&menu(&session)).as_deref(), Some("20"));

        // The window goes, by the shell's own command, while its menu is up.
        tree.workspaces[0].strips[0].window_groups.clear();
        session.handle().replace_tree(tree);
        session.step(REFRESH).expect("a turn of the session");

        assert!(
            labels(&menu(&session)).is_empty(),
            "a window that is gone offers nothing"
        );
        let row = session.invoke(
            WINDOW_MENU,
            "choose",
            &args(&json!({ "row": "window-close-window" })),
        );
        assert!(row.is_err(), "and nothing is left to choose");
    }

    phase the_menu_groups_what_it_offers_and_hides_places_there_are_none_of;
    {
        let mut tree = layout_tree();
        // The widest window cannot be widened: the row stays, and says why.
        tree.workspaces[0].strips[0].window_groups[0].width = WindowWidth::Wide;
        let mut session = session_with(tree);
        session
            .invoke(WINDOW_MENU, "open", &args(&json!({ "tab": "20" })))
            .expect("the menu opens");
        let reading = menu(&session);
        let rows = reading["rows"].as_array().expect("rows");

        // A rule between groups, never at either end and never two together.
        let groups: Vec<&[Value]> = rows.split(|row| row["separator"] == json!(true)).collect();
        assert_eq!(groups.len(), 5, "the rows read in groups: {reading}");
        assert!(
            groups.iter().all(|group| !group.is_empty()),
            "a rule stands between groups, not beside one: {reading}"
        );

        // Every row that is not a rule shows the picture of what it does.
        assert!(
            rows.iter()
                .filter(|row| row["separator"] != json!(true))
                .all(|row| row["icon"].is_string()),
            "each row carries its icon: {reading}"
        );

        // The lone window has nowhere to move to, so the moves are not there at all rather than there
        // and greyed out.
        assert!(
            rows.iter().all(|row| {
                let id = row["id"].as_str().unwrap_or_default();
                !id.starts_with("window-move-")
            }),
            "no move to offer, no move row: {reading}"
        );

        // A share the window cannot take is still offered, with its reason.
        let cannot: Vec<&Value> = refused(rows);
        assert!(
            cannot.iter().any(|row| row["id"] == json!("window-wider")),
            "the widest window cannot be widened: {reading}"
        );
        assert!(
            cannot.iter().all(|row| row["reason"].is_string()),
            "and says why for each share it cannot take: {reading}"
        );
    }

}

/// Every row of `rows` and of the submenus they open that the person cannot choose.
fn refused(rows: &[Value]) -> Vec<&Value> {
    rows.iter()
        .flat_map(|row| {
            let here =
                (row["separator"] != json!(true) && row["enabled"] == json!(false)).then_some(row);
            let below = row["children"]
                .as_array()
                .map(|children| refused(children))
                .unwrap_or_default();
            here.into_iter().chain(below).collect::<Vec<_>>()
        })
        .collect()
}

/// A menu opened on the right of two displays stands where the person pressed on that display: the
/// surface drawing it covers that display alone and draws from its corner, so the reading's anchor
/// is the press less that corner.
#[test]
fn a_menu_opened_on_the_second_display_stands_at_the_press() {
    let mut session = session_on(
        &[
            OutputConfig::new("HEADLESS-1", 1280, 800),
            OutputConfig::new("HEADLESS-2", 1280, 800).at(1280, 0),
        ],
        layout_tree(),
    );
    session
        .invoke(
            WINDOW_MENU,
            "open",
            &args(&json!({ "tab": "20", "anchor": "1800,50" })),
        )
        .expect("the menu opens where the person pressed");
    session.step(REFRESH).expect("a turn of the session");
    let reading = menu(&session);
    assert_eq!(
        (
            reading["anchor"]["x"].as_f64().expect("x"),
            reading["anchor"]["y"].as_f64().expect("y")
        ),
        (520.0, 50.0),
        "at the press, on the display it landed on: {reading}"
    );
}

/// A secondary press on a window's bar asks the chrome for the window's menu, as the shell's bar
/// does (`session.window_menu`): the ask is taken and answered as done, never refused as an
/// action nobody publishes while the menu it asked for opens.
#[test]
fn the_chromes_window_menu_is_answered_as_done() {
    let mut session = session_with(layout_tree());
    session
        .invoke(
            "desktop:chrome",
            "window-menu",
            &args(&json!({ "tab": "20", "anchor": "66,74" })),
        )
        .expect("the chrome takes the ask for a window's menu");
}
