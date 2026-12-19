//! What a frame shows: the paragraphs a keystroke prepares at every width,
//! the typography a theme sets, read-only text and its links, contrast, a
//! replacement, the purpose handed to the input method, and the menus over it.
use super::super::*;
use super::draw_to_populate;
use super::drive;
use super::mods;
use super::suggesting_field;
use super::x_for_byte;
use crate::testing::dispatch;
use tilo_ui_base::text_edit::SUGGESTION_SETTLE;
use tilo_ui_base::{
    synthetic_input::char_key, synthetic_input::cursor_moved, synthetic_input::mouse_press,
    synthetic_input::named_key,
};

tilo_test_env::scenario! {
    fn a_field_shapes_measures_and_lays_out_its_text;


    phase a_prompt_wider_than_its_field_shows_what_fits_and_says_where_it_stopped;
    {
        let prompt = "Reply to Launch plan for the autumn release";
        let drawn = |width: f64| {
            let mut field = TextInput::local().with_placeholder(prompt);
            field.apply_layout_external(Rect::new(0.0, 0.0, width, 40.0));
            draw_to_populate(&mut field);
            field
                .placeholder_fit()
                .expect("a field showing a prompt reports how it fit")
        };
        let wide = drawn(600.0);
        assert_eq!(
            wide.shown, prompt,
            "a field with area shows the whole prompt"
        );
        assert!(wide.width <= wide.limit + 0.5, "{wide:?}");

        let narrow = drawn(160.0);
        assert!(narrow.shown.len() < prompt.len(), "{narrow:?}");
        assert!(
            prompt.starts_with(narrow.shown.trim_end_matches('…')),
            "{narrow:?}"
        );
        assert!(narrow.shown.ends_with('…'), "{narrow:?}");
        assert!(
            narrow.width <= narrow.limit + 0.5,
            "what it shows fits the area it has: {narrow:?}"
        );
    }
}

tilo_test_env::scenario! {
    fn spelling_and_corrections_follow_the_typing;

    phase spelling_marks_follow_edits_like_a_full_check;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let text = "teh first paragraph\n\nsecond wrold here\nthird is fine\n\nlast lnie";
        let mut input = TextInput::local()
            .with_spell_language("en_US")
            .with_initial_value(text);
        input.set_focus(true);
        input.refresh_spelling();
        let edits: [(&str, usize); 6] = [
            ("x", 4),
            (" mispeled", 19),
            ("\nnew paragrph\n", 21),
            ("", 0),
            ("Teh", 0),
            ("ok", 10),
        ];
        for (insert, at) in edits {
            let mut edited = input.value().to_owned();
            let at = at.min(edited.len());
            if insert.is_empty() {
                if let Some(newline) = edited.find('\n') {
                    edited.remove(newline);
                }
            } else {
                edited.insert_str(at, insert);
            }
            input.text.clone_from(&edited);
            input.refresh_spelling();
            let mut fresh = TextInput::local()
                .with_spell_language("en_US")
                .with_initial_value(&edited);
            fresh.set_focus(true);
            fresh.refresh_spelling();
            assert_eq!(input.spell_spans, fresh.spell_spans, "{edited:?}");
            assert!(!input.spell_spans.is_empty(), "{edited:?}");
        }
    }

    phase a_replacement_lands_only_on_the_text_it_was_made_for_and_is_left_selected;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut ti = TextInput::local().with_initial_value("hello world");
        assert!(
            !ti.replace_range(0..5, "hullo", "HELLO"),
            "a range that no longer holds the expected text is refused"
        );
        assert!(!ti.replace_range(6..40, "world", "there"));
        assert_eq!(ti.value(), "hello world");
        assert!(ti.replace_range(6..11, "world", "there"));
        assert_eq!(ti.value(), "hello there");
        assert_eq!(ti.selection_range(), Some((6, 11)));

        let mut read_only = TextInput::local()
            .with_initial_value("hello")
            .with_read_only(true);
        assert!(!read_only.replace_range(0..5, "hello", "HELLO"));
        assert_eq!(read_only.value(), "hello");

        let mut ti = TextInput::local()
            .with_spell_language("en_US")
            .with_initial_value("teh");
        ti.core.set_selection(0, 3);
        ti.open_context_menu([10.0, 10.0]);
        let fix = ti
            .context_actions
            .iter()
            .position(|action| matches!(action, Some(CtxAction::ApplySpelling { .. })))
            .expect("a correction is offered");
        ti.set_text("ten");
        assert!(!ti.dispatch_context_action(fix));
        assert_eq!(ti.value(), "ten");
    }


    phase sure_corrections_apply_at_the_boundary_and_backspace_takes_one_back;
    // "i" and "im" are corrected although word lists hold "i"; "cant" and "wont"
    // become "can't" and "won't" at the next space, as a phone keyboard does.
    // Backspace right after takes the correction back, and the word taken back
    // stays as typed when the space comes again.
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        for (typed, corrected) in [("so i", "so I "), ("im", "I'm ")] {
            let mut ti = suggesting_field(typed);
            let start = tilo_process_services::time::now();
            ti.refresh_suggestion_at(start);
            ti.refresh_suggestion_at(start + SUGGESTION_SETTLE);
            let preview = ti
                .autocorrection_preview
                .clone()
                .expect("the pronoun is corrected although word lists hold \"i\"");
            assert!(preview.automatic, "{typed}: a sure correction");
            ti.insert_word_boundary(" ");
            assert_eq!(ti.value(), corrected);
        }
        for (typed, corrected) in [("I cant", "I can't "), ("it wont", "it won't ")] {
            let mut ti = TextInput::local()
                .with_spellcheck(true)
                .with_autocorrect(true)
                .with_spell_language("en_US")
                .with_initial_value(typed);
            ti.core.set_caret(ti.text.len());
            ti.insert_word_boundary(" ");
            assert_eq!(ti.value(), corrected);

            let mut handled = false;
            ti.handle_backspace_key(false, &mut handled);
            assert!(handled);
            assert_eq!(ti.value(), typed, "Backspace restores the word as typed");
            ti.insert_word_boundary(" ");
            assert_eq!(
                ti.value(),
                format!("{typed} "),
                "a correction taken back is not made again"
            );
        }
    }
}

tilo_test_env::scenario! {
    fn read_only_text_selects_links_and_never_changes;

    phase read_only_text_selects_and_copies_but_never_changes;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut ti = TextInput::local()
            .with_initial_value("read me")
            .with_read_only(true);
        ti.set_focus(true);
        ti.set_cursor_pos(7);
        let mut doc = AutoCommit::new();
        for key in [
            char_key("x"),
            named_key(NamedKey::Backspace),
            named_key(NamedKey::Enter),
        ] {
            assert!(
                !drive(&mut ti, &mut doc, &key, Modifiers::default()),
                "an edit key is left to the app"
            );
        }
        assert!(!drive(
            &mut ti,
            &mut doc,
            &tilo_ui_base::synthetic_input::key_press(Key::Character("v".into()), None),
            mods(true, false)
        ));
        assert_eq!(ti.value(), "read me");
        assert!(drive(
            &mut ti,
            &mut doc,
            &named_key(NamedKey::ArrowLeft),
            mods(false, true)
        ));
        assert_eq!(
            ti.selection_range(),
            Some((6, 7)),
            "shift+Left still selects"
        );
    }

    phase read_only_text_links_what_it_may_and_opens_only_the_web_and_mail;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let ti = TextInput::local()
            .with_initial_value("see https://example.com/a, or www.example.org and click here")
            .with_read_only(true);
        let at = |needle: &str| ti.text.find(needle).unwrap();
        assert_eq!(
            ti.link_at(at("example.com")).as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(
            ti.link_at(at("example.org")).as_deref(),
            Some("https://www.example.org"),
            "a bare host opens over https"
        );
        assert_eq!(ti.link_at(at("see")), None);

        let here = at("click here");
        let ti = ti.with_links(vec![(here..here + 10, "https://example.net/x".into())]);
        assert_eq!(
            ti.link_at(here + 2).as_deref(),
            Some("https://example.net/x")
        );

        let editable = TextInput::local().with_initial_value("https://example.com");
        assert_eq!(editable.link_at(3), None, "an editable field links nothing");

        use tilo_ui_base::text_detect::Detected;
        assert_eq!(
            link_target(Detected::Url, "javascript://x/%0aalert(1)"),
            None
        );
        assert_eq!(link_target(Detected::Url, "ftp://example.com"), None);
        assert_eq!(
            link_target(Detected::Email, "me@example.com").as_deref(),
            Some("mailto:me@example.com")
        );
        assert_eq!(link_target(Detected::Mention, "@ilya"), None);
    }
}

#[test]
fn forced_color_idle_field_boundary_has_rendered_non_text_contrast() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut renderer = tilo_ui_base::offscreen::OffscreenRenderer::new(160, 64);
    for theme in [
        Theme::high_contrast(),
        Theme::preset(tilo_ui_base::theme::Preset::HighContrastLight),
    ] {
        assert!(theme.colors_are_forced());
        let mut scene = Scene::new();
        paint_field_chrome(
            &mut scene,
            Affine::IDENTITY,
            &theme,
            &RoundedRect::from_rect(Rect::new(12.0, 12.0, 148.0, 52.0), 8.0),
            FieldState::default(),
        );
        let pixels = renderer.render(&scene, theme.tokens.colors.surfaces.content);
        let pixel = |x: usize, y: usize| {
            let offset = (y * 160 + x) * 4;
            vello::peniko::Color::from_rgba8(
                pixels[offset],
                pixels[offset + 1],
                pixels[offset + 2],
                pixels[offset + 3],
            )
        };
        let ground = pixel(80, 24);
        for edge in [pixel(80, 12), pixel(12, 32)] {
            assert!(
                tilo_ui_base::a11y::contrast_ratio(edge, ground)
                    >= tilo_ui_base::tokens::colors::NON_TEXT_MIN_CONTRAST,
                "actual idle field edge must remain visible when forced surfaces coincide"
            );
        }
        let enabled_contrast = tilo_ui_base::a11y::contrast_ratio(pixel(80, 12), ground);
        let mut disabled_scene = Scene::new();
        paint_field_chrome(
            &mut disabled_scene,
            Affine::IDENTITY,
            &theme,
            &RoundedRect::from_rect(Rect::new(12.0, 12.0, 148.0, 52.0), 8.0),
            FieldState {
                disabled: true,
                ..FieldState::default()
            },
        );
        let disabled_pixels =
            renderer.render(&disabled_scene, theme.tokens.colors.surfaces.content);
        for (x, y) in [(80, 12), (12, 32)] {
            let offset = (y * 160 + x) * 4;
            let edge = vello::peniko::Color::from_rgba8(
                disabled_pixels[offset],
                disabled_pixels[offset + 1],
                disabled_pixels[offset + 2],
                disabled_pixels[offset + 3],
            );
            let contrast = tilo_ui_base::a11y::contrast_ratio(edge, ground);
            assert!(
                contrast > 1.5 && contrast < enabled_contrast,
                "the actual disabled group must dim the forced outline while keeping it visible"
            );
        }
    }
}

tilo_test_env::scenario! {
    fn a_field_tells_its_host_what_it_holds_and_needs;

    phase a_secret_field_never_hands_its_text_to_a_text_action;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        for field in [
            TextInput::local().with_secret(true),
            TextInput::local().with_kind(TextInputKind::Password),
            TextInput::local().with_kind(TextInputKind::Secret),
        ] {
            let mut ti = field
                .with_text_action("translate", "Translate")
                .with_initial_value("hunter2");
            ti.core.set_selection(0, 7);
            ti.open_context_menu([10.0, 10.0]);
            assert!(
                !ti.context_actions
                    .iter()
                    .any(|action| matches!(action, Some(CtxAction::TextAction(_)))),
                "{:?}",
                ti.context_menu_labels()
            );
            assert_eq!(ti.take_text_action_request(), None);
        }
    }

    phase every_kind_and_override_reaches_the_input_method_as_its_purpose_and_hints;
    {
        use tilo_ui_base::ime::InputPurpose;
        let _settled = tilo_ui_base::motion::testing::settled();
        const NORMAL: u32 = 0;
        const DIGITS: u32 = 2;
        const NUMBER: u32 = 3;
        const PHONE: u32 = 4;
        const URL: u32 = 5;
        const EMAIL: u32 = 6;
        const NAME: u32 = 7;
        const PASSWORD: u32 = 8;
        const PIN: u32 = 9;
        const DATE: u32 = 10;
        const TIME: u32 = 11;
        const TERMINAL: u32 = 13;
        const COMPLETION: u32 = 0x1;
        const SPELLCHECK: u32 = 0x2;
        const AUTO_CAPITALIZATION: u32 = 0x4;
        const LOWERCASE: u32 = 0x8;
        const TITLECASE: u32 = 0x20;
        const SECRET: u32 = 0x40 | 0x80;
        const MULTILINE: u32 = 0x200;

        // What each kind of field tells the on-screen keyboard: the purpose it asks for, and the
        // hints that follow from what it is set to do.
        type Case = (&'static str, TextInputKind, bool, bool, bool, bool, (u32, u32));
        let cases: &[Case] = &[
            ("prose", TextInputKind::Prose, false, false, false, false, (0, NORMAL)),
            ("prose, multiline", TextInputKind::Prose, true, false, false, false, (MULTILINE, NORMAL)),
            ("prose, checking off", TextInputKind::Prose, false, false, false, false, (0, NORMAL)),
            ("prose, spellcheck on", TextInputKind::Prose, false, true, false, false, (SPELLCHECK, NORMAL)),
            ("prose, autocorrect on", TextInputKind::Prose, false, false, true, false, (COMPLETION, NORMAL)),
            ("name", TextInputKind::Name, false, false, false, false, (TITLECASE, NAME)),
            ("search", TextInputKind::Search, false, false, false, false, (0, NORMAL)),
            ("username", TextInputKind::Username, false, false, false, false, (LOWERCASE, NORMAL)),
            ("email", TextInputKind::Email, false, false, false, false, (LOWERCASE, EMAIL)),
            ("url", TextInputKind::Url, false, false, false, false, (LOWERCASE, URL)),
            ("path", TextInputKind::Path, false, false, false, false, (0, NORMAL)),
            ("code", TextInputKind::Code, false, false, false, false, (0, NORMAL)),
            ("code, multiline", TextInputKind::Code, true, false, false, false, (MULTILINE, NORMAL)),
            ("number", TextInputKind::Number, false, false, false, false, (0, NUMBER)),
            ("phone", TextInputKind::Phone, false, false, false, false, (0, PHONE)),
            ("pin", TextInputKind::Pin, false, false, false, false, (0, PIN)),
            ("masked pin keeps its digit pad", TextInputKind::Pin, false, false, false, true, (SECRET, PIN)),
            ("password", TextInputKind::Password, false, false, false, false, (SECRET, PASSWORD)),
            ("secret", TextInputKind::Secret, false, false, false, false, (SECRET, PASSWORD)),
            ("masked email", TextInputKind::Email, false, false, false, true, (SECRET, PASSWORD)),
            ("password, multiline and spellcheck on", TextInputKind::Password, true, true, true, false, (SECRET, PASSWORD)),
        ];
        for &(case, kind, multiline, spellcheck, autocorrect, secret, want) in cases {
            // The kind goes on after the mask, as a person's field does: a masked PIN keeps its
            // digit pad, and a mask over any other kind is the password keyboard.
            let mut field = TextInput::local()
                .with_secret(secret)
                .with_kind(kind)
                .multiline(multiline)
                .with_spellcheck(spellcheck)
                .with_autocorrect(autocorrect)
                .with_initial_value("x");
            field.set_focus(true);
            field.apply_layout_external(Rect::new(0.0, 0.0, 300.0, 120.0));
            draw_to_populate(&mut field);
            let intent = tilo_ui_base::ime::ImeWindowState::from_widget(&field).expect(case);
            assert_eq!(intent.content.wayland(), want, "{case}");
            assert_eq!(
                intent.content.winit_purpose() == winit::window::ImePurpose::Password,
                want.0 & SECRET == SECRET,
                "{case}: platforms with three purposes still hide a secret"
            );
        }

        for (purpose, want) in [
            (InputPurpose::Decimal, NUMBER),
            (InputPurpose::OneTimeCode, DIGITS),
            (InputPurpose::Date, DATE),
            (InputPurpose::Time, TIME),
            (InputPurpose::Terminal, TERMINAL),
        ] {
            assert_eq!(tilo_ui_base::ime::InputContent::of(purpose).wayland(), (0, want));
        }
        let mut sentences = tilo_ui_base::ime::InputContent::TEXT;
        sentences.hints.capitalization = tilo_ui_base::ime::Capitalization::Sentences;
        assert_eq!(sentences.wayland(), (AUTO_CAPITALIZATION, NORMAL));
    }

    phase an_open_text_menu_owns_the_keyboard;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut ti = TextInput::local()
            .with_spellcheck(false)
            .with_text_action("translate", "Translate")
            .with_initial_value("hello world");
        ti.set_focus(true);
        ti.core.set_selection(0, 5);
        ti.open_context_menu([10.0, 10.0]);
        let named = |key| tilo_ui_base::synthetic_input::named_key(key);
        assert!(dispatch(&mut ti, &named(NamedKey::ArrowDown)));
        assert!(dispatch(&mut ti, &tilo_ui_base::synthetic_input::char_key("x")));
        assert_eq!(ti.value(), "hello world", "typing does not reach the text");
        assert_eq!(ti.selection_range(), Some((0, 5)));
        assert!(dispatch(&mut ti, &named(NamedKey::Enter)));
        assert!(!ti.context_menu.is_open());
        assert_eq!(ti.value(), "hello world", "Enter inserts no line");
        assert_eq!(
            ti.take_text_action_request().map(|request| request.id),
            Some("translate".to_owned())
        );

        ti.open_context_menu([10.0, 10.0]);
        assert!(dispatch(&mut ti, &named(NamedKey::Escape)));
        assert!(!ti.context_menu.is_open());
        assert_eq!(ti.selection_range(), Some((0, 5)));
    }

    phase a_chrome_owned_field_places_the_caret_and_reports_every_selection;
    // Six chrome surfaces paint a field themselves and forward its pointer
    // events ([`TextInput::handle_chrome_pointer`]); each copies the selection
    // back into the text it owns. Hover is not ours to take, a press places the
    // caret where the person pointed, a drag sweeps a selection, and a press
    // that takes the selection back reports it collapsed rather than nothing to
    // say — otherwise the surface keeps painting a selection nobody holds.
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        {
            let mut ti = TextInput::local().with_initial_value("hello world");
            ti.apply_layout_external(Rect::new(0.0, 0.0, 300.0, 40.0));
            draw_to_populate(&mut ti);

            let inside = x_for_byte(&ti, 8);
            let before = ti.selection_anchor_focus_or_caret();
            assert!(
                !ti.handle_chrome_pointer(&cursor_moved(inside, 20.0), 1.0, mods(false, false)),
                "a hover belongs to the surface, not to the field"
            );
            assert_eq!(
                ti.selection_anchor_focus_or_caret(),
                before,
                "and it places no caret"
            );
            assert!(
                ti.handle_chrome_pointer(&mouse_press(), 1.0, mods(false, false)),
                "a press on the field is the field's"
            );
            assert_eq!(
                ti.selection_anchor_focus_or_caret(),
                (8, 8),
                "the caret went where the person pressed"
            );
        }
        {
            let mut ti = TextInput::local().with_initial_value("hello world");
            ti.apply_layout_external(Rect::new(0.0, 0.0, 300.0, 40.0));
            draw_to_populate(&mut ti);

            let start = x_for_byte(&ti, 2);
            let end = x_for_byte(&ti, 9);
            ti.handle_chrome_pointer(&cursor_moved(start, 20.0), 1.0, mods(false, false));
            assert!(ti.handle_chrome_pointer(&mouse_press(), 1.0, mods(false, false)));
            ti.handle_chrome_pointer(&cursor_moved(end, 20.0), 1.0, mods(false, false));
            assert_eq!(
                ti.selection_anchor_focus_or_caret(),
                (2, 9),
                "the drag swept a selection the surface can paint"
            );
            assert!(ti.handle_chrome_pointer(&mouse_press(), 1.0, mods(false, false)));
            let (anchor, caret) = ti.selection_anchor_focus_or_caret();
            assert_eq!(anchor, caret, "a click takes the selection back");
        }
        {
            let mut ti = TextInput::local().with_initial_value("hello world");
            ti.apply_layout_external(Rect::new(0.0, 0.0, 300.0, 40.0));
            draw_to_populate(&mut ti);
            let inside = x_for_byte(&ti, 8);
            ti.handle_chrome_pointer(&cursor_moved(inside * 2.0, 40.0), 2.0, mods(false, false));
            assert!(ti.handle_chrome_pointer(&mouse_press(), 2.0, mods(false, false)));
            assert_eq!(ti.selection_anchor_focus_or_caret(), (8, 8));
        }
    }

}

/// A field's edge is what a person finds before they type in it, so it clears the non-text floor
/// against the field's own fill and the ground it stands on, in every non-forced theme and on
/// every ground a host re-points (content, sidebar, inspector, overlay). The ratios are read from
/// the painted frame in RGB, not recomputed from the tokens.
///
/// Each state takes exactly one edge: a rejected value takes danger ink, a focused field the focus
/// ring, a theme that declares its own border that border; otherwise an enabled, editable field
/// takes the rest hairline. A disabled or read-only field takes none of its own, so where the
/// hairline would sit the pixel is the fill: no edge at the non-text floor, and no hairline drawn
/// over a ring, a danger border or a declared border. The hairline is measured against the ground
/// and both faces the well can show, resolved opaque on the ground from the resting fill, so it
/// reads at the floor in rest and hover alike and hover draws exactly the same edge pixels while
/// only the well beneath lifts.
#[test]
fn a_fields_edge_reads_on_its_fill_and_ground_in_every_theme() {
    use tilo_ui_base::a11y::contrast_ratio;
    use tilo_ui_base::offscreen::OffscreenRenderer;
    use tilo_ui_base::surface::border;
    use tilo_ui_base::theme::ALL_PRESETS_FOR_TEST;
    use tilo_ui_base::tokens::colors::{NON_TEXT_MIN_CONTRAST as FLOOR, composite};
    const WIDTH: u32 = 160;
    const HEIGHT: u32 = 48;
    // A field with ground on every side, so an edge pixel and the ground beside it sit clear of
    // the rounded corners.
    const FIELD: Rect = Rect::new(8.0, 8.0, 152.0, 40.0);
    // The rim a stroke paints, one pixel inside each side an edge stands on.
    const EDGES: [(u32, u32); 4] = [(8, 24), (151, 24), (80, 8), (80, 39)];
    const FILL: (u32, u32) = (80, 24);
    const GROUND: (u32, u32) = (2, 24);
    // A rasterizer may round a fully covered pixel by a step; anything larger is a different ink.
    const TOLERANCE: u8 = 2;
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut renderer = OffscreenRenderer::new(WIDTH, HEIGHT);
    let mut failures = Vec::new();
    println!(
        "{:<22} {:<8} rest fill/ground  hover fill/ground  focus  invalid disabled read-only",
        "theme", "ground"
    );
    for theme in ALL_PRESETS_FOR_TEST.iter().map(|f| f()) {
        if theme.colors_are_forced() {
            continue;
        }
        let s = &theme.tokens.colors.surfaces;
        for (ground_name, ground) in [
            ("content", s.content),
            ("sidebar", s.sidebar),
            ("inspector", s.inspector),
            ("overlay", s.overlay),
        ] {
            let on = theme.on_ground(ground);
            let colors = &on.tokens.colors;
            let rest = colors.surfaces.raised;
            let bordered = border(&on).is_some();
            let shape = RoundedRect::from_rect(FIELD, f64::from(on.tokens.radii.control));
            let mut paint = |state: FieldState| {
                let mut scene = Scene::new();
                paint_field_chrome(&mut scene, Affine::IDENTITY, &on, &shape, state);
                renderer.render(&scene, ground)
            };
            let pixel = |rgba: &[u8], (x, y): (u32, u32)| {
                let (red, green, blue, _) = OffscreenRenderer::sample(rgba, WIDTH, x, y);
                vello::peniko::Color::from_rgb8(red, green, blue)
            };
            let channel_gap = |a: vello::peniko::Color, b: vello::peniko::Color| {
                a.r()
                    .abs_diff(b.r())
                    .max(a.g().abs_diff(b.g()))
                    .max(a.b().abs_diff(b.b()))
            };
            // The hairline is resolved on the ground and left opaque; every other edge a field
            // can take is opaque too, so a state's ink can be compared to the painted rim.
            let hairline = composite(
                tilo_ui_base::surface::edge_between(rest, colors.lift_on(rest, 0.5), ground),
                ground,
            );
            let danger = colors.ink_on_any(&[rest, ground], colors.semantic.danger, FLOOR);
            let declared = border(&on).map(|(_, ink)| ink);
            let states = [
                ("rest", FieldState::default()),
                (
                    "hover",
                    FieldState {
                        hovered: true,
                        ..FieldState::default()
                    },
                ),
                (
                    "focus",
                    FieldState {
                        focused: true,
                        ..FieldState::default()
                    },
                ),
                (
                    "invalid",
                    FieldState {
                        invalid: true,
                        ..FieldState::default()
                    },
                ),
                (
                    "disabled",
                    FieldState {
                        disabled: true,
                        ..FieldState::default()
                    },
                ),
                (
                    "read-only",
                    FieldState {
                        read_only: true,
                        ..FieldState::default()
                    },
                ),
            ];
            let mut rest_seen: Option<Vec<vello::peniko::Color>> = None;
            let mut printed_rest = Vec::new();
            let mut printed_hover = Vec::new();
            let mut printed_focus = 0.0_f64;
            let mut printed_invalid = 0.0_f64;
            let mut printed_disabled = 0.0_f64;
            let mut printed_read_only = 0.0_f64;
            for (state_name, state) in states {
                let frame = paint(state);
                let fill = pixel(&frame, FILL);
                let ground_px = pixel(&frame, GROUND);
                let seen: Vec<_> = EDGES.iter().map(|&at| pixel(&frame, at)).collect();
                let edge_on_fill = seen
                    .iter()
                    .map(|edge| contrast_ratio(*edge, fill))
                    .fold(f64::INFINITY, f64::min);
                let edge_on_ground = seen
                    .iter()
                    .map(|edge| contrast_ratio(*edge, ground_px))
                    .fold(f64::INFINITY, f64::min);
                // The single arm `paint_field_chrome` takes for this state; a theme that
                // declares its own border has that border standing under every state.
                enum Arm {
                    Hairline,
                    Focus,
                    Danger,
                    Declared,
                    DeclaredDimmed,
                    None,
                }
                let arm = if state.invalid && !state.disabled {
                    Arm::Danger
                } else if state.focused && !state.disabled {
                    Arm::Focus
                } else if bordered && !state.disabled {
                    Arm::Declared
                } else if bordered {
                    Arm::DeclaredDimmed
                } else if !state.disabled && !state.read_only {
                    Arm::Hairline
                } else {
                    Arm::None
                };
                match arm {
                    Arm::Hairline => {
                        // The line reads at the floor against the well it outlines and the
                        // ground it stands on, and hover is the well lifting beneath the same
                        // line, which the state below pins to the same pixels as rest.
                        for (what, ratio) in
                            [("its fill", edge_on_fill), ("its ground", edge_on_ground)]
                        {
                            if ratio < FLOOR {
                                failures.push(format!(
                                    "{} on {ground_name}, {state_name}: edge on {what} reads only {ratio:.2}:1",
                                    theme.name
                                ));
                            }
                        }
                        for edge in &seen {
                            if channel_gap(*edge, hairline) > TOLERANCE {
                                failures.push(format!(
                                    "{} on {ground_name}, {state_name}: edge is not the rest hairline {edge:?}",
                                    theme.name
                                ));
                                break;
                            }
                        }
                        if state_name == "rest" {
                            rest_seen = Some(seen.clone());
                            printed_rest = vec![edge_on_fill, edge_on_ground];
                        } else {
                            // Hover derives no edge of its own: the line holds still while the
                            // well beneath it lifts, so both states paint the same rim pixels.
                            if let Some(rest_edges) = &rest_seen {
                                let moved = seen
                                    .iter()
                                    .zip(rest_edges)
                                    .map(|(hover, rest)| channel_gap(*hover, *rest))
                                    .max()
                                    .unwrap_or(0);
                                if moved > TOLERANCE {
                                    failures.push(format!(
                                        "{} on {ground_name}: the edge moves under the pointer ({moved})",
                                        theme.name
                                    ));
                                }
                            }
                            printed_hover = vec![edge_on_fill, edge_on_ground];
                        }
                    }
                    Arm::Focus | Arm::Danger | Arm::Declared => {
                        let expected = match arm {
                            Arm::Focus => colors.border_focus,
                            Arm::Danger => danger,
                            _ => declared.expect("a bordered theme declares an edge"),
                        };
                        if let Some(edge) = seen
                            .iter()
                            .find(|edge| channel_gap(**edge, expected) > TOLERANCE)
                        {
                            failures.push(format!(
                                "{} on {ground_name}, {state_name}: {edge:?} is not the state's edge {expected:?}",
                                theme.name
                            ));
                        }
                        match state_name {
                            "rest" => printed_rest = vec![edge_on_fill, edge_on_ground],
                            "hover" => printed_hover = vec![edge_on_fill, edge_on_ground],
                            "focus" => printed_focus = edge_on_ground,
                            "invalid" => printed_invalid = edge_on_ground,
                            "read-only" => printed_read_only = edge_on_ground,
                            _ => {}
                        }
                    }
                    Arm::DeclaredDimmed | Arm::None => {
                        if edge_on_ground >= FLOOR {
                            failures.push(format!(
                                "{} on {ground_name}, {state_name}: shows an edge at the floor ({edge_on_ground:.2}:1)",
                                theme.name
                            ));
                        }
                        match state_name {
                            "disabled" => printed_disabled = edge_on_ground,
                            "read-only" => printed_read_only = edge_on_ground,
                            "rest" => {
                                printed_rest = vec![edge_on_fill, edge_on_ground];
                            }
                            _ => {}
                        }
                    }
                }
            }
            println!(
                "{:<22} {ground_name:<8} {:>5.2}/{:<5.2}      {:>5.2}/{:<5.2}      {:>5.2}  {:>5.2}  {:>5.2}   {:>5.2}",
                theme.name,
                printed_rest[0],
                printed_rest[1],
                printed_hover[0],
                printed_hover[1],
                printed_focus,
                printed_invalid,
                printed_disabled,
                printed_read_only,
            );
        }
    }
    assert!(
        failures.is_empty(),
        "fields whose edge does not read:\n  {}",
        failures.join("\n  ")
    );
}

/// A read-only field's value invites no typing, so the widget drops the rest hairline it gives an
/// editable one: where the edge would be, the read-only field shows its fill on the ground.
#[test]
fn a_read_only_field_draws_no_type_here_edge() {
    use tilo_ui_base::a11y::contrast_ratio;
    use tilo_ui_base::offscreen::OffscreenRenderer;
    use tilo_ui_base::tokens::colors::NON_TEXT_MIN_CONTRAST as FLOOR;
    const WIDTH: u32 = 160;
    const HEIGHT: u32 = 48;
    const FIELD: Rect = Rect::new(8.0, 8.0, 152.0, 40.0);
    const EDGE: (u32, u32) = (8, 24);
    const FILL: (u32, u32) = (80, 24);
    const GROUND: (u32, u32) = (2, 24);
    let _settled = tilo_ui_base::motion::testing::settled();
    let presence = tilo_ui_base::presence::PresenceCtx::empty();
    let mut renderer = OffscreenRenderer::new(WIDTH, HEIGHT);
    for theme in [
        Theme::dark(),
        Theme::light(),
        tilo_ui_base::theme_document::finish_theme("glass"),
    ] {
        let ground = theme.tokens.colors.surfaces.content;
        let mut paint = |read_only: bool| {
            let mut field = TextInput::local().with_initial_value("read me");
            field.set_read_only(read_only);
            field.apply_layout_external(FIELD);
            let mut text = TextRenderer::new();
            text.set_text_scale(theme.text_scale);
            let mut scene = Scene::new();
            Widget::draw(
                &mut field,
                &mut tilo_ui_base::draw::DrawCtx::new(
                    &mut scene,
                    Affine::IDENTITY,
                    &mut text,
                    &theme,
                    presence.draw_env(),
                ),
            );
            renderer.render(&scene, ground)
        };
        let pixel = |rgba: &[u8], (x, y): (u32, u32)| {
            let (red, green, blue, _) = OffscreenRenderer::sample(rgba, WIDTH, x, y);
            vello::peniko::Color::from_rgb8(red, green, blue)
        };
        let editable = paint(false);
        let read_only = paint(true);
        let editable_edge = contrast_ratio(pixel(&editable, EDGE), pixel(&editable, FILL));
        let read_only_edge = contrast_ratio(pixel(&read_only, EDGE), pixel(&read_only, GROUND));
        assert!(
            editable_edge >= FLOOR,
            "{}: an editable field keeps its edge ({editable_edge:.2}:1)",
            theme.name
        );
        assert!(
            read_only_edge < FLOOR,
            "{}: a read-only field shows no type-here edge ({read_only_edge:.2}:1)",
            theme.name
        );
    }
}

#[test]
fn quick_entry_hover_reverses_from_the_visible_edge_and_clears_the_last_frame() {
    use tilo_process_services::time::{now, testing::with_monotonic_time};
    use tilo_ui_base::offscreen::OffscreenRenderer;
    let theme = Theme::light().with_reduce_motion(false);
    let mut field = TextInput::local()
        .with_placeholder("Add a subtask")
        .with_entry(true);
    field.placeholder_icon = Some(Icon::Plus);
    field.apply_layout_external(Rect::new(12., 12., 188., 52.));
    let mut renderer = OffscreenRenderer::new(200, 64);
    let mut text = TextRenderer::new();
    let mut paint = |field: &mut TextInput, theme: &Theme| {
        let mut scene = Scene::new();
        field.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            &mut scene,
            Affine::IDENTITY,
            &mut text,
            theme,
            tilo_ui_base::presence::PresenceCtx::empty().draw_env(),
        ));
        field.mark_drawn();
        let pixels = renderer.render(&scene, theme.tokens.colors.surfaces.content);
        OffscreenRenderer::sample(&pixels, 200, 100, 12)
    };
    let start = now();
    let duration = theme.motion().fast();
    let rest = paint(&mut field, &theme);
    with_monotonic_time(start, || {
        dispatch(&mut field, &cursor_moved(24., 23.));
        assert_eq!(paint(&mut field, &theme), rest);
        assert!(field.needs_animation_frame());
    });
    with_monotonic_time(start + duration / 3, || {
        let halfway = paint(&mut field, &theme);
        assert_ne!(rest, halfway);
        dispatch(&mut field, &cursor_moved(240., 23.));
        assert_eq!(paint(&mut field, &theme), halfway);
    });
    with_monotonic_time(start + duration * 8, || {
        assert!(field.needs_redraw());
        assert_eq!(paint(&mut field, &theme), rest);
        assert!(!field.needs_animation_frame());
        dispatch(&mut field, &cursor_moved(24., 23.));
        assert_ne!(paint(&mut field, &theme.with_reduce_motion(true)), rest);
        assert!(!field.needs_animation_frame());
    });
}
