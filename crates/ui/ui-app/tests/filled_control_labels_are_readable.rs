//! Every label a filled control paints on its own fill, measured on every
//! theme the shell can be running under.
//!
//! This exists because the defect it guards shipped: `ButtonRole::Primary`
//! and `Danger` hard-coded a white label over `accent_primary` /
//! `semantic.danger`, and a toggle group's selected segment did the same. On
//! the dark palette the primary button's label measured 3.17:1, and
//! high-contrast — the palette a person picks *because* they need contrast —
//! was worst of the three at 3.00:1 for the button and 2.37:1 hovered.
//!
//! A per-widget test on one theme could not have caught that, which is why
//! this one is a sweep over the product of {style, state} × {theme},
//! asserting only that the label clears its floor against the fill the
//! widget resolved for itself.

use tilo_ui_app::color_compat::ColorCompat;
use tilo_ui_app::widget::{
    ButtonRole, Interaction, SegmentedStyle, face_colors, segment_colors, toggle_face_colors,
};
use tilo_ui_base::a11y::contrast_ratio;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::{tokens::colors::NON_TEXT_MIN_CONTRAST, tokens::colors::ON_FILL_MIN_CONTRAST};
use vello::peniko::Color;

fn hex(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

fn themes() -> Vec<Theme> {
    tilo_ui_base::theme::ALL_PRESETS_FOR_TEST
        .iter()
        .map(|theme| theme())
        .collect()
}

/// A transparent fill is not a ground — the label lands on whatever the control
/// was placed over. Measure those against the base surface, which is what the
/// widget itself assumes when it derives its ink.
fn ground(theme: &Theme, fill: Color) -> Color {
    if fill.components[3] <= 0.0 {
        theme.tokens.colors.surfaces.base
    } else {
        fill
    }
}

/// A transparent fill shows the ground the control stands on.
fn ground_of(ground: Color, fill: Color) -> Color {
    if fill.components[3] <= 0.0 {
        ground
    } else {
        fill
    }
}

fn interacts() -> [(&'static str, Interaction); 4] {
    [
        ("rest", Interaction::default()),
        (
            "hovered",
            Interaction {
                hovered: true,
                ..Default::default()
            },
        ),
        (
            "pressed",
            Interaction {
                pressed: true,
                ..Default::default()
            },
        ),
        (
            "focused",
            Interaction {
                focused: true,
                ..Default::default()
            },
        ),
    ]
}

const STYLES: [ButtonRole; 6] = [
    ButtonRole::Secondary,
    ButtonRole::Primary,
    ButtonRole::Destructive,
    ButtonRole::Plain,
    ButtonRole::Key,
    ButtonRole::Bar,
];

tilo_test_env::scenario! {
    fn filled_controls_stay_readable_in_every_theme_and_state;

    phase filled_control_labels_clear_their_floor_in_every_theme_and_state;
    {
        {
            let mut failures = Vec::new();
            for theme in themes() {
                for style in STYLES {
                    for (state, interact) in interacts() {
                        let (fill, _border, label) = face_colors(&theme, style, interact);
                        let g = ground(&theme, fill);
                        let ratio = contrast_ratio(label, g);
                        if ratio < ON_FILL_MIN_CONTRAST {
                            failures.push(format!(
                            "{} {:?}/{state}: label {} on fill {} = {ratio:.2}:1 (floor {ON_FILL_MIN_CONTRAST})",
                            theme.name,
                            style,
                            hex(label),
                            hex(g),
                        ));
                        }
                    }
                }
            }
            assert!(
                failures.is_empty(),
                "unreadable button labels:\n  {}",
                failures.join("\n  ")
            );
        }

        // Deriving the label per state would let it cross the floor mid-gesture and
        // flip from white to near-black under the pointer. Whatever a style resolves,
        // it resolves once, for every state it can be in.
        {
            for theme in themes() {
                for style in STYLES {
                    let rest = face_colors(&theme, style, Interaction::default()).2;
                    for (state, interact) in interacts() {
                        let got = face_colors(&theme, style, interact).2;
                        assert_eq!(
                            hex(got),
                            hex(rest),
                            "{} {:?} label changed on {state}",
                            theme.name,
                            style,
                        );
                    }
                }
            }
        }

        {
            let mut failures = Vec::new();
            for theme in themes() {
                for style in [
                    SegmentedStyle::Segmented,
                    SegmentedStyle::Tabs,
                    SegmentedStyle::Quiet,
                ] {
                    for selected in [true, false] {
                        for hovered in [true, false] {
                            let (fill, label) = segment_colors(&theme, style, selected, hovered);
                            let g = ground(&theme, fill.unwrap_or(Color::TRANSPARENT));
                            let ratio = contrast_ratio(label, g);
                            if ratio < ON_FILL_MIN_CONTRAST {
                                failures.push(format!(
                                "{} {:?}/selected={selected}/hovered={hovered}: label {} on {} = {ratio:.2}:1",
                                theme.name,
                                style,
                                hex(label),
                                hex(g),
                            ));
                            }
                        }
                    }
                }
            }
            assert!(
                failures.is_empty(),
                "unreadable segment labels:\n  {}",
                failures.join("\n  ")
            );
        }
    }

    phase faces_are_seen_and_glyphs_read_on_every_ground_a_card_or_panel_points;
    {
        // A text button's face is not the boundary WCAG holds to 3:1: its label identifies it.
        // The face is a visible step off the ground it actually stands on, which a card, a
        // sidebar or a floating panel re-points, or carries an edge at the non-text floor. An
        // icon-only button's glyph is drawn in the label's ink, so the label's floor on the ground
        // and on every face it takes holds for the glyph too.
        // A destructive face's wash can be faint, so its label and icon carry the danger hue.
        use tilo_ui_base::color::Oklch;
        use tilo_ui_base::tokens::colors::VISIBLE_STEP_MIN_CONTRAST;
        let mut failures = Vec::new();
        for theme in themes() {
            let s = &theme.tokens.colors.surfaces;
            let grounds = [
                s.content,
                s.raised,
                s.sidebar,
                s.overlay,
                tilo_ui_base::chrome::panel_ground(&theme),
            ];
            for under in grounds {
                let on = theme.on_ground(under);
                let ground = on.tokens.colors.surfaces.content;
                for style in STYLES {
                    let rest = face_colors(&on, style, Interaction::default());
                    for (state, interact) in interacts() {
                        let (fill, _, ink) = face_colors(&on, style, interact);
                        let face = ground_of(ground, fill);
                        let label = contrast_ratio(ink, face);
                        if label < ON_FILL_MIN_CONTRAST {
                            failures.push(format!(
                                "{} {style:?}/{state} on {}: label {label:.2}:1 on {}",
                                theme.name,
                                hex(ground),
                                hex(face)
                            ));
                        }
                    }
                    if matches!(style, ButtonRole::Secondary | ButtonRole::Destructive) {
                        let step = contrast_ratio(rest.0, ground);
                        let edge = rest.1.map_or(1.0, |edge| contrast_ratio(edge, ground));
                        if step < VISIBLE_STEP_MIN_CONTRAST && edge < NON_TEXT_MIN_CONTRAST {
                            failures.push(format!(
                                "{} {style:?} on {}: face {} a {step:.2}:1 step",
                                theme.name,
                                hex(ground),
                                hex(rest.0)
                            ));
                        }
                    }
                }
                let danger = Oklch::from_color(on.tokens.colors.semantic.danger).h;
                let ink = Oklch::from_color(face_colors(&on, ButtonRole::Destructive, Interaction::default()).2);
                let off = (ink.h - danger).rem_euclid(360.0).min((danger - ink.h).rem_euclid(360.0));
                if ink.c < 0.05 || off > 20.0 {
                    failures.push(format!(
                        "{} on {}: a destructive label is not the danger hue (chroma {:.3}, {off:.0} degrees off)",
                        theme.name,
                        hex(ground),
                        ink.c
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "faces and glyphs:\n  {}", failures.join("\n  "));
    }

    phase toggle_knobs_stay_visible_and_in_place;
    {
        // The knob is a shape, not text, so it answers to the non-text floor — but it
        // answers to it on the accent track as well as the neutral one, and the accent
        // is the track a theme is free to make bright.
        {
            let mut failures = Vec::new();
            for theme in themes() {
                for on in [true, false] {
                    for (state, interact) in [
                        ("rest", Interaction::default()),
                        (
                            "hovered",
                            Interaction {
                                hovered: true,
                                ..Default::default()
                            },
                        ),
                        (
                            "focused",
                            Interaction {
                                focused: true,
                                ..Default::default()
                            },
                        ),
                    ] {
                        let face = toggle_face_colors(&theme, on, interact);
                        let (track, knob) = (face.track, face.knob_outline());
                        let ratio = contrast_ratio(knob, track);
                        if ratio < NON_TEXT_MIN_CONTRAST {
                            failures.push(format!(
                            "{} on={on}/{state}: knob {} on track {} = {ratio:.2}:1 (floor {NON_TEXT_MIN_CONTRAST})",
                            theme.name,
                            hex(knob),
                            hex(track),
                        ));
                        }
                    }
                }
            }
            assert!(
                failures.is_empty(),
                "invisible toggle knobs:\n  {}",
                failures.join("\n  ")
            );
        }

        // Hover must read as the same knob pressed harder, not as a different one.
        // Resolving the resting and hovered tones independently is what produced a
        // near-white knob that turned near-black on hover, each measuring fine alone.
        {
            for theme in themes() {
                for on in [true, false] {
                    let rest = toggle_face_colors(&theme, on, Interaction::default());
                    let hovered = toggle_face_colors(
                        &theme,
                        on,
                        Interaction {
                            hovered: true,
                            ..Default::default()
                        },
                    );
                    let (track, rest, hovered) =
                        (rest.track, rest.knob_outline(), hovered.knob_outline());
                    let lighter_than_track = |k: Color| {
                        contrast_ratio(k, Color::from_rgb8(255, 255, 255))
                            < contrast_ratio(track, Color::from_rgb8(255, 255, 255))
                    };
                    assert_eq!(
                        lighter_than_track(rest),
                        lighter_than_track(hovered),
                        "{} on={on}: knob crossed its track — rest {}, hovered {}",
                        theme.name,
                        hex(rest),
                        hex(hovered),
                    );
                    let at_maximum = contrast_ratio(rest, track) >= 20.9;
                    assert!(
                        at_maximum || contrast_ratio(hovered, track) > contrast_ratio(rest, track),
                        "{} on={on}: hover must make the knob more present, not less",
                        theme.name,
                    );
                }
            }
        }
    }
}
