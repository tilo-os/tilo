//! The on-screen keyboard shown over the field a person types in: its keys, its emoji picker, and
//! the bar that leads from one to the other.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

mod support;

use tilo_ui_base::a11y::{AccessNode, Role};
use tilolang_window::Window;

use support::{accessible, settle_motion};

/// The keyboard's package id.
const KEYBOARD: &str = "so.tilo.osk";

/// The band the session gives the keyboard on a 1280 × 800 display: no wider than 960, and the
/// two fifths of the height a keyboard takes.
const WINDOW: (u32, u32) = (960, 320);

/// The keyboard shown over the field a person types in, laid out and at rest.
fn open() -> Window {
    support::open_app(
        KEYBOARD,
        &support::packages_of("osk"),
        WINDOW,
        tilo_ui_base::Theme::light(),
    )
}

/// The node the window draws named `name`, where a press reaches it.
fn drawn<'a>(nodes: &'a [AccessNode], name: &str) -> &'a AccessNode {
    nodes
        .iter()
        .find(|node| {
            node.name.as_deref() == Some(name)
                && node
                    .bounds
                    .is_some_and(|bounds| bounds.x1 > bounds.x0 && bounds.y1 > bounds.y0)
        })
        .unwrap_or_else(|| {
            let shown: Vec<String> = nodes
                .iter()
                .filter(|node| node.bounds.is_some())
                .map(|node| node.name.clone().unwrap_or_default())
                .collect();
            panic!("the window draws {name:?} where a press reaches it: {shown:?}")
        })
}

/// Press the control `name` where it stands, as a person does: the press and the frames it asks
/// for, then the layout the shown pane's measured size asks for.
fn press(window: &mut Window, name: &str) {
    let at = drawn(&accessible(window), name)
        .bounds
        .expect("the control's bounds");
    window
        .harness
        .click_at(f64::midpoint(at.x0, at.x1), f64::midpoint(at.y0, at.y1));
    settle_motion(
        window,
        tilo_process_services::time::Duration::from_millis(400),
    );
    window.exchange();
    window.harness.relayout();
    window.exchange();
    settle_motion(
        window,
        tilo_process_services::time::Duration::from_millis(400),
    );
}

/// The keys stand, the emoji key opens a picker that takes the room its card holds in the band,
/// and the bar that leads back to the keys keeps its own: each drawn where a press reaches it.
#[test]
fn the_emoji_picker_takes_its_card_and_the_bar_keeps_its_room() {
    let mut window = open();
    assert!(
        accessible(&window)
            .iter()
            .any(|node| node.name.as_deref() == Some("Shift") && node.bounds.is_some()),
        "the keys stand"
    );
    press(&mut window, "Emoji");
    let picker = accessible(&window);
    let pane = picker
        .iter()
        .find(|node| node.role == Role::Dialog && node.name.as_deref() == Some("Emoji"))
        .and_then(|node| node.bounds)
        .expect("the picker's card stands");
    assert!(
        pane.x1 > pane.x0 && pane.y1 - pane.y0 >= 100.0,
        "the picker's card takes the height its content holds: {pane:?}"
    );
    for name in ["Search emoji", "ABC", "Delete"] {
        let bounds = drawn(&picker, name).bounds.expect("the control's bounds");
        assert!(
            bounds.x1 > bounds.x0 && bounds.y1 > bounds.y0,
            "{name} keeps its room at the bar: {bounds:?}"
        );
    }
    press(&mut window, "ABC");
    assert!(
        accessible(&window)
            .iter()
            .any(|node| node.name.as_deref() == Some("Shift") && node.bounds.is_some()),
        "ABC goes back to the keys"
    );
}
