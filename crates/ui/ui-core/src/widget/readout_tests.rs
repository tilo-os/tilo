//! The readout's own tests: what it lays out, and what each frame of its motion draws.

use super::*;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::motion::pin_frame_at;
use tilo_ui_base::time::{Duration, Instant};

const VIEWPORT: Rect = Rect::new(0.0, 0.0, 800.0, 200.0);

fn theme() -> Theme {
    Theme::dark()
}

fn ms(instant: Instant, n: u64) -> Instant {
    instant
        .checked_add(Duration::from_millis(n))
        .expect("test instants stay in range")
}

fn renderer() -> TextRenderer {
    tilo_ui_base::font_catalog::fixture_renderer()
}

fn lay_out(readout: &mut Readout) {
    let mut text = renderer();
    tilo_ui_base::widget::layout::lay_out_detached(readout, VIEWPORT, &theme(), &mut text)
        .expect("the readout lays out");
}

fn draw(readout: &mut Readout, theme: &Theme) {
    let mut scene = Scene::new();
    let mut text = renderer();
    readout.draw(&mut tilo_ui_base::draw::DrawCtx::new(
        &mut scene,
        Affine::IDENTITY,
        &mut text,
        theme,
        tilo_ui_base::presence::PresenceCtx::default().draw_env(),
    ));
}

/// The part of the pill named `name`, as the last frame placed it.
fn part(readout: &Readout, name: &str) -> Rect {
    readout
        .part_rect(name)
        .unwrap_or_else(|| panic!("the pill draws its {name}"))
}

/// A volume readout of `level`, or the muted one where `on` is false: its words, the value in its
/// column, and the glyph the sound comes out of.
fn volume(level: f64, on: bool, visible: bool) -> ReadoutProps {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a level from 0 to 1, in a test"
    )]
    let percent = (level * 100.0).round() as u32;
    ReadoutProps {
        name: "Studio headphones".to_owned(),
        value: Some(if on {
            format!("{percent}%")
        } else {
            "Muted".to_owned()
        }),
        // The column fits the widest reading a volume ever shows, so every volume pill is one
        // shape.
        value_widest: Some("Muted".to_owned()),
        level: Some(if on { level } else { 0.0 }),
        glyph: Some(Icon::Headphones),
        glyph_ink: if on { GlyphInk::Lit } else { GlyphInk::Dim },
        value_dim: !on,
        chord: None,
        visible,
        spoken: None,
        motion: tilo_ui_base::motion::Feel::default(),
    }
}

/// A level readout of `name`, standing.
fn named(name: &str) -> ReadoutProps {
    ReadoutProps {
        name: name.to_owned(),
        ..volume(0.65, true, true)
    }
}

/// A mode said in words, with the chord that switched it.
fn night_light(on: bool) -> ReadoutProps {
    ReadoutProps {
        name: if on {
            "Night light on"
        } else {
            "Night light off"
        }
        .to_owned(),
        glyph: Some(Icon::Moon),
        glyph_ink: if on { GlyphInk::Lit } else { GlyphInk::Dim },
        chord: Some("⌃⌥N".to_owned()),
        visible: true,
        ..ReadoutProps::default()
    }
}

/// A readout standing, drawn at `t0`.
fn standing(props: ReadoutProps, t0: Instant, theme: &Theme) -> Readout {
    let mut readout = Readout::take(props);
    lay_out(&mut readout);
    let _at = pin_frame_at(t0);
    draw(&mut readout, theme);
    readout
}

/// A readout walked through its arrival, its rest and its going on one spring: the frames a person
/// sees are drawn part of the way, and a reversal goes on from where it was drawn.
#[test]
fn a_readout_arrives_turns_and_leaves_on_one_spring() {
    let t0 = Instant::now();
    let theme = theme();
    let mut readout = Readout::take(volume(0.65, true, false));
    lay_out(&mut readout);
    {
        let _at = pin_frame_at(t0);
        draw(&mut readout, &theme);
        assert_eq!(readout.openness_at(t0), 0.0, "nothing is drawn before it");
        assert!(!readout.needs_animation_frame(), "and nothing is owed");
    }
    // The press: the pill starts to come in at the instant it was asked for.
    let asked = ms(t0, 1);
    {
        let _at = pin_frame_at(asked);
        assert!(readout.set_props(volume(0.65, true, true)));
        draw(&mut readout, &theme);
        assert!(readout.is_up(asked), "it stands from the press");
        assert!(readout.needs_animation_frame(), "on a spring, not a cut");
    }
    let early = ms(t0, 40);
    {
        let _at = pin_frame_at(early);
        draw(&mut readout, &theme);
        let openness = readout.openness_at(early);
        assert!(
            openness > 0.02 && openness < 0.98,
            "a frame in it is drawn part way: {openness}"
        );
        let slide = readout.slide_at(early);
        assert!(
            slide > 0.0 && slide < f64::from(tilo_ui_base::tokens::Spacing::BASE.s2),
            "and it is still on its way up: {slide}"
        );
        assert!(readout.needs_redraw(), "each frame of it repaints");
    }
    let settled = ms(t0, 600);
    {
        let _at = pin_frame_at(settled);
        draw(&mut readout, &theme);
        assert_eq!(readout.openness_at(settled), 1.0, "it rests open");
        assert_eq!(readout.slide_at(settled), 0.0, "in its place");
        assert!(!readout.needs_animation_frame(), "and asks for no frames");
    }
    // Its hold ends and it goes: the same spring carries it out, never a cut.
    let leaving = ms(t0, 700);
    {
        let _at = pin_frame_at(leaving);
        assert!(readout.set_props(volume(0.65, true, false)));
        draw(&mut readout, &theme);
    }
    let falling = ms(t0, 740);
    let drawn = {
        let _at = pin_frame_at(falling);
        draw(&mut readout, &theme);
        let openness = readout.openness_at(falling);
        assert!(
            openness > 0.0 && openness < 1.0,
            "it is on its way out: {openness}"
        );
        assert!(readout.slide_at(falling) > 0.0, "it sinks as it goes");
        openness
    };
    // A press while it is leaving turns it back from where it is drawn.
    {
        let _at = pin_frame_at(falling);
        assert!(readout.set_props(volume(0.65, true, true)));
        draw(&mut readout, &theme);
        assert!(
            (readout.openness_at(falling) - drawn).abs() < 1e-9,
            "it goes on from where it was drawn: {} against {drawn}",
            readout.openness_at(falling)
        );
    }
    let gone = ms(t0, 2_000);
    {
        let _at = pin_frame_at(ms(t0, 1_500));
        assert!(readout.set_props(volume(0.65, true, false)));
        draw(&mut readout, &theme);
    }
    {
        let _at = pin_frame_at(gone);
        draw(&mut readout, &theme);
        assert!(!readout.is_up(gone), "it has gone");
        assert!(!readout.needs_animation_frame(), "and asks for no frame");
        assert!(readout.accessibility().is_none(), "and says nothing");
    }
}

/// A person who asked for no motion is obeyed: the pill lands at once and never slides, so it
/// owes no frames.
#[test]
fn reduced_motion_lands_the_pill_without_the_slide() {
    let t0 = Instant::now();
    let theme = Theme::dark().with_reduce_motion(true);
    let mut readout = Readout::take(volume(0.65, true, false));
    lay_out(&mut readout);
    {
        let _at = pin_frame_at(t0);
        draw(&mut readout, &theme);
    }
    let asked = ms(t0, 1);
    {
        let _at = pin_frame_at(asked);
        assert!(readout.set_props(volume(0.65, true, true)));
        draw(&mut readout, &theme);
        assert_eq!(readout.openness_at(asked), 1.0, "it lands at once");
        assert_eq!(readout.slide_at(asked), 0.0, "and never slides");
        assert!(!readout.needs_animation_frame(), "so it owes no frames");
    }
}

/// The pill is one shape whatever it says: the value keeps a column as wide as the widest reading,
/// a muted sound keeps the bar and empties its fill, a long name is cut at the cap and never runs
/// into the value, and a mode keeps its chord.
#[test]
fn a_pill_keeps_its_shape_from_reading_to_reading() {
    let t0 = Instant::now();
    let theme = theme();
    let width = |props: ReadoutProps| {
        let mut readout = Readout::take(props);
        lay_out(&mut readout);
        readout.pill_width()
    };
    let nine = width(volume(0.09, true, true));
    let ten = width(volume(0.10, true, true));
    let full = width(volume(1.0, true, true));
    let muted = width(volume(0.65, false, true));
    assert_eq!(nine, ten, "9% and 10% are one pill");
    assert_eq!(ten, full, "a reading that gains a digit changes nothing");
    assert_eq!(full, muted, "nor does the sound going mute");

    // The muted pill keeps the bar's length and empties its fill, both drawn at rest.
    let loud = standing(volume(0.65, true, true), t0, &theme);
    let quiet = standing(volume(0.65, false, true), t0, &theme);
    let loud_bar = part(&loud, "BarGauge");
    let quiet_bar = part(&quiet, "BarGauge");
    assert_eq!(
        loud_bar.width(),
        quiet_bar.width(),
        "the pill does not change shape while it says Muted"
    );
    assert!(
        (loud.filled_at(t0) - 0.65).abs() < 1e-6,
        "the loud one is filled"
    );
    assert!(
        quiet.filled_at(t0).abs() < 1e-6,
        "the muted one empties its fill"
    );

    // A long name widens the pill only to the cap, and stops clear of the value.
    let metrics = Metrics::of(&theme);
    let cap = 2.0 * metrics.pad + metrics.icon + metrics.gap + metrics.icon * WIDEST_GLYPHS;
    let everyday = standing(named("Studio headphones"), t0, &theme);
    let endless = standing(
        named("Studio monitoring headphones over there on the shelf beside the desk"),
        t0,
        &theme,
    );
    assert!(
        endless.pill_width() > everyday.pill_width(),
        "a longer name makes a wider pill"
    );
    assert!(
        endless.pill_width() <= cap + 0.5,
        "a long name stops at the cap: {} against {cap}",
        endless.pill_width()
    );
    let bar = endless.bar().expect("a level has a bar");
    let laid = bar.parts(&theme, &mut renderer());
    assert!(
        laid.label.x1 <= laid.value.x0,
        "the name stops clear of the value: {:?} {:?}",
        laid.label,
        laid.value
    );
    assert!(
        everyday
            .bar()
            .expect("a level has a bar")
            .parts(&theme, &mut renderer())
            .label
            .width()
            > 0.0,
        "an everyday name has room"
    );

    // A mode is one row: its words, and the chord that asked for it.
    let hint = standing(night_light(true), t0, &theme);
    let chord = part(&hint, "InputHint");
    let said = part(&hint, "Text");
    assert!(
        chord.width() > 0.0 && chord.x0 > said.x0 && hint.part_rect("BarGauge").is_none(),
        "the chord follows the words, in a pill one row high: {chord:?} {said:?}"
    );
    let plain = standing(
        ReadoutProps {
            chord: None,
            ..night_light(true)
        },
        t0,
        &theme,
    );
    assert!(
        plain.part_rect("InputHint").is_none(),
        "no chord, nothing drawn"
    );
}

/// The bar follows each new reading on a spring rather than jumping to it, and a reversed press
/// turns it back from where it is drawn.
#[test]
fn the_level_follows_on_a_spring_and_a_reverse_turns_from_where_it_is() {
    let t0 = Instant::now();
    let theme = theme();
    let mut readout = standing(volume(0.2, true, true), t0, &theme);
    assert!((readout.filled_at(t0) - 0.2).abs() < 1e-6);
    let pressed = ms(t0, 10);
    {
        let _at = pin_frame_at(pressed);
        assert!(readout.set_props(volume(0.8, true, true)));
        draw(&mut readout, &theme);
    }
    // Thirty milliseconds after the press the bar is on its way, not already there.
    let early = ms(t0, 40);
    let drawn = {
        let _at = pin_frame_at(early);
        draw(&mut readout, &theme);
        let filled = readout.filled_at(early);
        assert!(filled > 0.2 && filled < 0.8, "the bar moved to {filled}");
        assert!(readout.needs_redraw(), "a moving bar repaints");
        filled
    };
    {
        let at = ms(t0, 70);
        let _at = pin_frame_at(at);
        draw(&mut readout, &theme);
        assert!(
            readout.filled_at(at) > drawn,
            "the bar keeps moving: {}",
            readout.filled_at(at)
        );
    }
    {
        let at = ms(t0, 800);
        let _at = pin_frame_at(at);
        draw(&mut readout, &theme);
        assert!((readout.filled_at(at) - 0.8).abs() < 1e-3, "it arrives");
    }
    // Pressing it down again turns the bar back from where it is drawn, never cutting to the new
    // reading.
    let before = ms(t0, 900);
    let drawn_before = {
        let _at = pin_frame_at(before);
        draw(&mut readout, &theme);
        readout.filled_at(before)
    };
    assert!(drawn_before > 0.7, "the bar had risen: {drawn_before}");
    {
        let _at = pin_frame_at(before);
        assert!(readout.set_props(volume(0.1, true, true)));
        draw(&mut readout, &theme);
        let after = readout.filled_at(before);
        assert!(
            after > drawn_before - 0.05,
            "it turned from where it was drawn: {after} against {drawn_before}"
        );
    }
}

/// The glyph is inked for what it reads — lit, dimmed where the thing is off, warning where it
/// asks for the person's attention — and a person who cannot see the pill hears its line once,
/// politely, and nothing once it is gone.
#[test]
fn the_glyph_says_how_it_stands_and_a_reader_hears_the_line_once() {
    let t0 = Instant::now();
    let theme = theme();
    let lit = standing(volume(0.65, true, true), t0, &theme);
    assert_eq!(lit.glyph_ink(&theme), theme.tokens.colors.text_primary);
    let said = lit.accessibility().expect("it speaks while it stands");
    assert_eq!(said.name.as_deref(), Some("Studio headphones, 65%"));
    assert_eq!(said.live, Some(Politeness::Polite), "politely");
    assert_eq!(said.role, Role::Label);
    let off = standing(volume(0.65, false, true), t0, &theme);
    assert_eq!(off.glyph_ink(&theme), theme.tokens.colors.text_dim);
    let warning = standing(
        ReadoutProps {
            name: "Microphone muted".to_owned(),
            glyph: Some(Icon::MicOff),
            glyph_ink: GlyphInk::Warn,
            value_dim: true,
            ..ReadoutProps::default()
        },
        t0,
        &theme,
    );
    assert_eq!(
        warning.glyph_ink(&theme),
        theme.tokens.colors.semantic.warning,
        "a muted microphone warns"
    );
    // A mode says its words, the chord being a picture of the keys rather than words to read.
    let hint = standing(night_light(true), t0, &theme);
    assert_eq!(
        hint.accessibility().and_then(|node| node.name),
        Some("Night light on".to_owned())
    );
    // A caller that says its own line is not second-guessed.
    let custom = standing(
        ReadoutProps {
            spoken: Some("Keyboard backlight, Off".to_owned()),
            visible: true,
            ..ReadoutProps::default()
        },
        t0,
        &theme,
    );
    assert_eq!(
        custom.accessibility().and_then(|node| node.name),
        Some("Keyboard backlight, Off".to_owned())
    );
}
