//! The readout's own tests: what it lays out, and what each frame of its motion draws.

use super::*;
use crate::test_support::{draw_widget_with_text, ms};
use tilo_ui_base::icons::Icon;
use tilo_ui_base::motion::pin_frame_at;
use tilo_ui_base::time::Instant;

const VIEWPORT: Rect = Rect::new(0.0, 0.0, 800.0, 200.0);

fn theme() -> Theme {
    Theme::dark()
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
    let mut text = renderer();
    let _ = draw_widget_with_text(readout, theme, &mut text);
}

fn part(readout: &Readout, name: &str) -> Rect {
    readout
        .part_rect(name)
        .unwrap_or_else(|| panic!("the pill draws its {name}"))
}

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

fn named(name: &str) -> ReadoutProps {
    ReadoutProps {
        name: name.to_owned(),
        ..volume(0.65, true, true)
    }
}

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
        chord: Some(vec!["Ctrl".to_owned(), "Alt".to_owned(), "N".to_owned()]),
        visible: true,
        ..ReadoutProps::default()
    }
}

fn standing(props: ReadoutProps, t0: Instant, theme: &Theme) -> Readout {
    let mut readout = Readout::take(props);
    lay_out(&mut readout);
    let _at = pin_frame_at(t0);
    draw(&mut readout, theme);
    readout
}

#[test]
fn a_readout_arrives_turns_and_leaves_on_one_spring() {
    let t0 = Instant::now();
    let theme = theme();
    let mut readout = Readout::take(volume(0.65, true, false));
    lay_out(&mut readout);
    {
        let _at = pin_frame_at(t0);
        draw(&mut readout, &theme);
        assert_eq!(readout.openness_at(t0), 0.0);
        assert!(!readout.needs_animation_frame());
    }
    let asked = ms(t0, 1);
    {
        let _at = pin_frame_at(asked);
        assert!(readout.set_props(volume(0.65, true, true)));
        draw(&mut readout, &theme);
        assert!(readout.is_up(asked));
        assert!(readout.needs_animation_frame());
    }
    let early = ms(t0, 40);
    {
        let _at = pin_frame_at(early);
        draw(&mut readout, &theme);
        let openness = readout.openness_at(early);
        assert!(openness > 0.02 && openness < 0.98);
        let slide = readout.slide_at(early);
        assert!(slide > 0.0 && slide < f64::from(tilo_ui_base::tokens::Spacing::BASE.s2));
        assert!(readout.needs_redraw());
    }
    let settled = ms(t0, 600);
    {
        let _at = pin_frame_at(settled);
        draw(&mut readout, &theme);
        assert_eq!(readout.openness_at(settled), 1.0);
        assert_eq!(readout.slide_at(settled), 0.0);
        assert!(!readout.needs_animation_frame());
    }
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
        assert!(openness > 0.0 && openness < 1.0);
        assert!(readout.slide_at(falling) > 0.0);
        openness
    };
    {
        let _at = pin_frame_at(falling);
        assert!(readout.set_props(volume(0.65, true, true)));
        draw(&mut readout, &theme);
        assert!((readout.openness_at(falling) - drawn).abs() < 1e-9);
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
        assert!(!readout.is_up(gone));
        assert!(!readout.needs_animation_frame());
        assert!(readout.accessibility_hidden());
    }
}

/// A readout keeps its text widget after fading. Its old words must disappear from the
/// exported tree while another display's readout and the next announcement still speak.
#[test]
fn a_faded_readout_leaves_no_text_in_the_accessibility_tree() {
    fn assert_spoken(readout: &Readout, expected: Option<&str>) {
        use tilo_ui_base::accesskit_bridge::{ROOT_ID, build_tree_update};

        let tree = build_tree_update(readout, &HashMap::new(), None, 1.0);
        let mut lines = tree.nodes.iter().filter(|(id, node)| {
            *id != ROOT_ID
                && (node.label().is_some() || node.value().is_some() || node.live().is_some())
        });
        if let Some(words) = expected {
            let (_, node) = lines.next().expect("one announcement");
            assert!(!node.is_hidden());
            assert_eq!(node.label(), Some(words));
            assert_eq!(node.value(), Some(words));
            assert_eq!(node.live(), Some(accesskit::Live::Polite));
        }
        assert!(
            lines.next().is_none(),
            "no separate text from the retained row"
        );
    }

    let t0 = Instant::now();
    let theme = theme();
    let hint = ReadoutProps {
        name: "Reconnecting…".to_owned(),
        spoken: Some("Reconnecting to this device".to_owned()),
        visible: true,
        ..ReadoutProps::default()
    };
    let mut first = standing(hint.clone(), t0, &theme);
    let second = standing(night_light(true), t0, &theme);
    {
        let _at = pin_frame_at(ms(t0, 600));
        assert_spoken(&first, hint.spoken.as_deref());
        first.set_props(ReadoutProps {
            visible: false,
            ..hint
        });
        draw(&mut first, &theme);
    }
    {
        let _at = pin_frame_at(ms(t0, 1_200));
        draw(&mut first, &theme);
        assert_spoken(&first, None);
        assert_spoken(&second, Some("Night light on"));
        first.set_props(night_light(false));
        lay_out(&mut first);
        draw(&mut first, &theme);
        assert_spoken(&first, Some("Night light off"));
    }
}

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
        assert_eq!(readout.openness_at(asked), 1.0);
        assert_eq!(readout.slide_at(asked), 0.0);
        assert!(!readout.needs_animation_frame());
    }
}

#[test]
fn a_pill_keeps_its_shape_from_reading_to_reading() {
    let t0 = Instant::now();
    let theme = theme();
    let width = |props: ReadoutProps| {
        let mut readout = Readout::take(props);
        lay_out(&mut readout);
        readout.pill_width()
    };
    let (nine, ten, full, muted) = (
        width(volume(0.09, true, true)),
        width(volume(0.10, true, true)),
        width(volume(1.0, true, true)),
        width(volume(0.65, false, true)),
    );
    assert_eq!(nine, ten);
    assert_eq!(ten, full);
    assert_eq!(full, muted);

    let loud = standing(volume(0.65, true, true), t0, &theme);
    let quiet = standing(volume(0.65, false, true), t0, &theme);
    assert_eq!(
        part(&loud, "BarGauge").width(),
        part(&quiet, "BarGauge").width()
    );
    assert!((loud.filled_at(t0) - 0.65).abs() < 1e-6);
    assert!(quiet.filled_at(t0).abs() < 1e-6);

    let metrics = Metrics::of(&theme);
    let cap = 2.0 * metrics.pad + metrics.icon + metrics.gap + metrics.cap();
    let everyday = standing(named("Studio headphones"), t0, &theme);
    let endless = standing(
        named("Studio monitoring headphones over there on the shelf beside the desk"),
        t0,
        &theme,
    );
    assert!(endless.pill_width() > everyday.pill_width());
    assert!(
        endless.pill_width() <= cap + 0.5,
        "a long name stops at the cap: {} against {cap}",
        endless.pill_width()
    );
    let laid = endless
        .bar()
        .expect("a level has a bar")
        .parts(&theme, &mut renderer());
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
            > 0.0
    );

    let hint = standing(night_light(true), t0, &theme);
    let chord = part(&hint, "InputHint");
    let said = part(&hint, "Text");
    assert!(chord.width() > 0.0 && chord.x0 > said.x0 && hint.part_rect("BarGauge").is_none());
    let plain = standing(
        ReadoutProps {
            chord: None,
            ..night_light(true)
        },
        t0,
        &theme,
    );
    assert!(plain.part_rect("InputHint").is_none());
}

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
    let early = ms(t0, 40);
    let drawn = {
        let _at = pin_frame_at(early);
        draw(&mut readout, &theme);
        let filled = readout.filled_at(early);
        assert!(filled > 0.2 && filled < 0.8);
        assert!(readout.needs_redraw());
        filled
    };
    {
        let at = ms(t0, 70);
        let _at = pin_frame_at(at);
        draw(&mut readout, &theme);
        assert!(readout.filled_at(at) > drawn);
    }
    {
        let at = ms(t0, 800);
        let _at = pin_frame_at(at);
        draw(&mut readout, &theme);
        assert!((readout.filled_at(at) - 0.8).abs() < 1e-3);
    }
    let before = ms(t0, 900);
    let drawn_before = {
        let _at = pin_frame_at(before);
        draw(&mut readout, &theme);
        readout.filled_at(before)
    };
    assert!(drawn_before > 0.7);
    {
        let _at = pin_frame_at(before);
        assert!(readout.set_props(volume(0.1, true, true)));
        draw(&mut readout, &theme);
        assert!(readout.filled_at(before) > drawn_before - 0.05);
    }
}

#[test]
fn another_reading_fills_where_it_stands_rather_than_from_the_last() {
    let t0 = Instant::now();
    let theme = theme();
    let mut readout = standing(volume(0.8, true, true), t0, &theme);
    let next = ms(t0, 100);
    let mut brightness = volume(0.3, true, true);
    brightness.name = "Brightness".to_owned();
    brightness.glyph = Some(Icon::Sun);
    let _at = pin_frame_at(next);
    readout.set_props(brightness);
    lay_out(&mut readout);
    draw(&mut readout, &theme);
    assert!(
        (readout.filled_at(next) - 0.3).abs() < 1e-6,
        "another kind's bar stands at its own level, not the last reading's spring"
    );
}

#[test]
fn the_glyph_says_how_it_stands_and_a_reader_hears_the_line_once() {
    let t0 = Instant::now();
    let theme = theme();
    let lit = standing(volume(0.65, true, true), t0, &theme);
    assert_eq!(lit.glyph_ink(&theme), theme.tokens.colors.text_primary);
    let said = lit.accessibility().expect("it speaks while it stands");
    assert_eq!(said.name.as_deref(), Some("Studio headphones, 65%"));
    assert_eq!(said.live, Some(Politeness::Polite));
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
        theme.tokens.colors.semantic.warning
    );
    let hint = standing(night_light(true), t0, &theme);
    assert_eq!(
        hint.accessibility().and_then(|node| node.name),
        Some("Night light on".to_owned())
    );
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

/// While a host composites the pill over the windows, its rise and fade are the pose the host
/// draws one picture in: the pill is drawn at rest, faded and slid only by its pose, and the
/// frame it left holds nothing of it, so its moving damages nothing there. Where no host takes
/// it, it damages where it moves, as any widget does.
#[test]
fn a_composited_pill_rises_and_fades_by_its_pose_and_damages_nothing_left_behind() {
    let t0 = Instant::now();
    let theme = theme();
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
        // The frame that draws the reading starts its rise.
        draw(&mut readout, &theme);
    }
    let rising = ms(t0, 40);
    let _at = pin_frame_at(rising);
    let mut frame = Scene::new();
    let recording = crate::lift::Recording::begin(&frame);
    let mut text = renderer();
    readout.draw(&mut tilo_ui_base::draw::DrawCtx::new(
        &mut frame,
        Affine::IDENTITY,
        &mut text,
        &theme,
        tilo_ui_base::presence::PresenceCtx::default().draw_env(),
    ));
    let lifted = recording.finish();
    let [pill] = lifted.as_slice() else {
        panic!("the pill leaves the frame as one part: {}", lifted.len());
    };
    let openness = readout.openness_at(rising);
    assert!(openness > 0.02 && openness < 0.98, "mid-rise: {openness}");
    assert!(
        (pill.pose.opacity - tilo_ui_base::motion::unit_opacity(openness)).abs() < 1e-6,
        "faded by its pose: {} at openness {openness}",
        pill.pose.opacity
    );
    assert!(
        (pill.pose.offset.y - readout.slide_at(rising)).abs() < 1e-6 && pill.pose.offset.y > 0.0,
        "slid by its pose: {:?}",
        pill.pose.offset
    );
    assert!(
        frame.encoding().draw_tags.is_empty(),
        "the frame holds nothing of it"
    );
    assert!(readout.needs_animation_frame(), "it is still rising");
    let mut damage = Vec::new();
    readout.collect_damage(&mut damage);
    assert!(
        damage.is_empty(),
        "its rise damages nothing in the frame: {damage:?}"
    );

    // Drawn by a host that composites nothing, the same frame damages where it moves.
    draw(&mut readout, &theme);
    let mut damage = Vec::new();
    readout.collect_damage(&mut damage);
    assert!(
        !damage.is_empty(),
        "drawn into the frame, its rise is damage there"
    );
}
