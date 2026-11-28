//! The readout the session publishes, as the shell reads it: its place clear of the caret, the
//! words it keeps after its hold, and the chord that asked for it.

use super::*;
use tilo_session_core::desktop::osd::{Device, DeviceGlyph, Hint, Level, OsdKind};

/// Two displays side by side, by connector and in the shell's coordinates.
fn outputs() -> Vec<OutputPlace> {
    vec![
        ("eDP-1".to_owned(), Some((0, 0, 1280, 800))),
        ("HDMI-1".to_owned(), Some((1280, 0, 1920, 1080))),
    ]
}

fn volume(level: f32, on: bool) -> Osd {
    Osd::from(Level {
        kind: OsdKind::Volume,
        level,
        on,
        device: Some(Device::new("Studio headphones", DeviceGlyph::Headphones)),
    })
}

fn night_light() -> Osd {
    Osd::from(Hint {
        kind: OsdKind::NightLight,
        on: true,
        chord: Some("\u{2303}\u{2325}N".to_owned()),
        name: None,
    })
}

/// The readout stands clear of the line the person types on: at the foot of its display until a
/// caret stands where it would be, and back at the foot once the caret moves away.
#[test]
fn the_readout_stands_clear_of_the_caret_the_person_types_at() {
    let mut shown = Shown::default();
    shown.show(readout_of(&volume(0.65, true), Some("eDP-1")));
    shown.follow_caret(None, &outputs());
    assert_eq!(shown.now().placement, "bottom", "no caret, the foot");
    // Typing along the bottom edge, in the band the pill would cover.
    shown.follow_caret(Some(Rect::new(620.0, 700.0, 628.0, 720.0)), &outputs());
    assert_eq!(
        shown.now().placement,
        "top",
        "the pill moves out of its way"
    );
    // A caret high on the screen is no concern: the pill stays where a glance finds it.
    shown.follow_caret(Some(Rect::new(620.0, 100.0, 628.0, 120.0)), &outputs());
    assert_eq!(shown.now().placement, "bottom");
    // Another display's caret does not move a readout answering on this one.
    shown.follow_caret(Some(Rect::new(1900.0, 1000.0, 1908.0, 1020.0)), &outputs());
    assert_eq!(shown.now().placement, "bottom");
}

/// Its words stay after its hold, so the shell can fade the pill out on the spring that brought
/// it; what goes is that it stands, and the frame it is owed.
#[test]
fn a_readout_keeps_its_words_after_its_hold_and_stops_asking_for_frames() {
    let mut shown = Shown::default();
    shown.show(readout_of(&volume(0.65, true), None));
    let standing = shown.now();
    assert!(standing.visible, "it stands after the press");
    assert_eq!(standing.kind, "volume");
    assert_eq!(standing.level, Some(f64::from(0.65_f32)));
    assert!(shown.deadline().is_some(), "a frame is owed when it goes");
    // Its hold runs out.
    shown.hide_at = Instant::now().checked_sub(Duration::from_millis(1));
    let gone = shown.now();
    assert!(!gone.visible, "it no longer stands");
    assert_eq!(gone.kind, "volume", "and keeps the words it leaves with");
    assert_eq!(gone.name.as_deref(), Some("Studio headphones"));
    assert_eq!(shown.deadline(), None, "nothing more is owed a frame");
}

/// A mode switched by a chord says the chord, so the pill can show the keys that did it.
#[test]
fn a_mode_readout_carries_the_chord_that_asked_for_it() {
    let readout = readout_of(&night_light(), Some("eDP-1"));
    assert_eq!(readout.kind, "night-light");
    assert_eq!(readout.chord.as_deref(), Some("\u{2303}\u{2325}N"));
    assert_eq!(readout.level, None, "a mode is not a level");
    assert_eq!(readout.placement, "bottom");
}
