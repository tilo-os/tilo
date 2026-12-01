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
        chord: Some(vec!["Ctrl".to_owned(), "Alt".to_owned(), "N".to_owned()]),
        name: None,
    })
}

#[test]
fn the_readout_stands_clear_of_the_caret_the_person_types_at() {
    let mut shown = Shown::default();
    shown.show(readout_of(&volume(0.65, true), vec!["eDP-1".to_owned()]));
    shown.follow_caret(None, &outputs(), Some("eDP-1"));
    assert_eq!(
        shown.now().at_top,
        Vec::<String>::new(),
        "no caret, the foot"
    );
    // Typing along the bottom edge, in the band the pill would cover.
    shown.follow_caret(
        Some(Rect::new(620.0, 700.0, 628.0, 720.0)),
        &outputs(),
        Some("eDP-1"),
    );
    assert_eq!(
        shown.now().at_top,
        ["eDP-1".to_owned()],
        "the pill moves out of its way"
    );
    // A caret high on the screen is no concern: the pill stays where a glance finds it.
    shown.follow_caret(
        Some(Rect::new(620.0, 100.0, 628.0, 120.0)),
        &outputs(),
        Some("eDP-1"),
    );
    assert_eq!(shown.now().at_top, Vec::<String>::new());
    // Another display's caret does not move a readout answering on this one.
    shown.follow_caret(
        Some(Rect::new(1900.0, 1000.0, 1908.0, 1020.0)),
        &outputs(),
        Some("eDP-1"),
    );
    assert_eq!(shown.now().at_top, Vec::<String>::new());
    // A reading on both displays moves up on the one the person types at the foot of, and
    // stays at the foot of the other.
    let mut both = Shown::default();
    both.show(readout_of(
        &volume(0.4, true),
        vec!["eDP-1".to_owned(), "HDMI-1".to_owned()],
    ));
    both.follow_caret(
        Some(Rect::new(2236.0, 990.0, 2244.0, 1010.0)),
        &outputs(),
        Some("HDMI-1"),
    );
    assert_eq!(
        both.now().at_top,
        ["HDMI-1".to_owned()],
        "only the display typed at moves the pill"
    );
}

#[test]
fn a_readout_naming_no_display_shows_where_the_person_works() {
    let mut shown = Shown::default();
    shown.show(readout_of(&volume(0.65, true), Vec::new()));
    shown.follow_caret(None, &outputs(), Some("HDMI-1"));
    assert_eq!(
        shown.now().displays,
        ["HDMI-1".to_owned()],
        "an unnamed reading shows on the working display alone"
    );
    // A brightness reading names the displays it moved; the working display joins them only
    // where the key named it, so following never drops one.
    let mut moved = Shown::default();
    moved.show(readout_of(
        &volume(0.4, true),
        vec!["eDP-1".to_owned(), "HDMI-1".to_owned()],
    ));
    moved.follow_caret(None, &outputs(), Some("HDMI-1"));
    assert_eq!(
        moved.now().displays,
        ["eDP-1".to_owned(), "HDMI-1".to_owned()]
    );
    // Typing at the foot of a display it does not show on leaves it at the foot.
    let mut elsewhere = Shown::default();
    elsewhere.show(readout_of(&volume(0.4, true), vec!["HDMI-1".to_owned()]));
    elsewhere.follow_caret(
        Some(Rect::new(620.0, 700.0, 628.0, 720.0)),
        &outputs(),
        Some("HDMI-1"),
    );
    assert_eq!(elsewhere.now().at_top, Vec::<String>::new());
}

#[test]
fn a_readout_keeps_its_words_after_its_hold_and_stops_asking_for_frames() {
    let mut shown = Shown::default();
    shown.show(readout_of(&volume(0.65, true), Vec::new()));
    let standing = shown.now();
    assert!(standing.visible, "it stands after the press");
    assert_eq!(standing.kind, "volume");
    assert_eq!(standing.level, Some(0.65), "the level as a person reads it");
    assert!(shown.deadline().is_some(), "a frame is owed when it goes");
    // Its hold runs out.
    shown.hide_at = Instant::now().checked_sub(Duration::from_millis(1));
    let gone = shown.now();
    assert!(!gone.visible, "it no longer stands");
    assert_eq!(gone.kind, "volume", "and keeps the words it leaves with");
    assert_eq!(gone.name.as_deref(), Some("Studio headphones"));
    assert_eq!(shown.deadline(), None, "nothing more is owed a frame");
}

#[test]
fn a_mode_readout_carries_the_chord_that_asked_for_it() {
    let readout = readout_of(&night_light(), vec!["eDP-1".to_owned()]);
    assert_eq!(readout.kind, "night-light");
    assert_eq!(
        readout.chord.as_deref(),
        Some(&["Ctrl".to_owned(), "Alt".to_owned(), "N".to_owned()][..])
    );
    assert_eq!(readout.level, None, "a mode is not a level");
    assert_eq!(readout.at_top, Vec::<String>::new());
}

#[test]
fn the_pill_reads_the_glyph_the_tone_and_the_fill_the_session_draws() {
    let level = readout_of(&volume(0.4, true), vec!["eDP-1".to_owned()]);
    assert_eq!(level.icon.as_deref(), Some("headphones"));
    assert_eq!(level.tone, "lit");
    assert_eq!(level.filled, Some(0.4));
    assert!(!level.dim);
    let muted = readout_of(&volume(0.4, false), vec!["eDP-1".to_owned()]);
    assert_eq!(
        muted.icon.as_deref(),
        Some("volume-x"),
        "a muted sound's glyph"
    );
    assert_eq!(muted.tone, "lit");
    assert_eq!(muted.filled, Some(0.0), "the bar keeps its shape, empty");
    assert!(muted.dim, "the value stands for nothing");
    let microphone = readout_of(
        &Osd::from(Hint {
            kind: OsdKind::Microphone,
            on: false,
            chord: None,
            name: None,
        }),
        Vec::new(),
    );
    assert_eq!(microphone.icon.as_deref(), Some("mic-off"));
    assert_eq!(microphone.tone, "warn");
    assert_eq!(microphone.filled, None);
}
