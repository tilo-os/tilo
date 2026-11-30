//! The deck window's header: every control the deck is worked with stands on screen at a
//! laptop's size, which is where a person finds Help.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

mod support;

use support::{open_app, packages_of};
use tilo_ui_base::Theme;

/// A window people use: a laptop's own size at scale one.
const LAPTOP: (u32, u32) = (1280, 800);

/// The header a named control of the deck window stands in, drawn: its rect, at a size a person
/// can see and press, inside the window's top row.
fn header_control(window: &tilolang_window::Window, name: &str) -> Option<[f64; 4]> {
    window
        .harness
        .inspection()
        .root
        .nodes()
        .into_iter()
        .filter(|node| {
            node.semantics
                .as_ref()
                .and_then(|access| access.name.as_deref())
                == Some(name)
                && node.rect[2] > 0.0
                && node.rect[3] > 0.0
        })
        .map(|node| node.rect)
        .next_back()
}

/// Help, the slide list and the inspector's toggle stand in the deck window's header at open:
/// the header holds the controls a person works the deck with, and Help is never behind More.
#[test]
fn the_deck_windows_header_holds_help() {
    let packages = packages_of("slides");
    let window = open_app("so.tilo.slides", &packages, LAPTOP, Theme::light());
    let (wide, tall) = (f64::from(LAPTOP.0), f64::from(LAPTOP.1));
    for name in ["Help", "Present", "Add slide", "All slides"] {
        let rect = header_control(&window, name).unwrap_or_else(|| {
            panic!("the deck window draws {name}: {:?}", support::said(&window))
        });
        let (left, top, right, bottom) = (rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]);
        assert!(
            left >= 0.0 && top >= 0.0 && right <= wide && bottom <= tall,
            "{name} stands inside the window: {rect:?}"
        );
        assert!(
            top < 120.0,
            "{name} stands in the header row, not behind More: {rect:?}"
        );
    }
}
