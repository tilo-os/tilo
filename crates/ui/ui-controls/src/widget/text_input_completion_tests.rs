//! What a field completes as a person types: the emoji a `:name:` names and
//! the person an `@name` names, and the fields that offer neither.

use super::*;

fn focused_with_people(people: Vec<MentionCandidate>) -> TextInput {
    let mut input = TextInput::local().with_mention_candidates(people);
    input.set_focus(true);
    input
}

fn type_text(input: &mut TextInput, text: &str) {
    let mut document = AutoCommit::new();
    for character in text.chars() {
        let event = tilo_ui_base::synthetic_input::char_key(&character.to_string());
        drive(input, &mut document, &event, Modifiers::default());
    }
}

fn press_named(input: &mut TextInput, key: NamedKey) -> bool {
    let mut document = AutoCommit::new();
    drive(
        input,
        &mut document,
        &tilo_ui_base::synthetic_input::named_key(key),
        Modifiers::default(),
    )
}

/// A choice in a location field is an action. It never writes its opaque value into the
/// document. A later keystroke retires it even before the view has computed new answers.
#[test]
fn choices_follow_the_edit_and_only_an_armed_result_answers_enter() {
    use crate::widget::autocomplete::SuggestionProps;
    use crate::widget::text_input::TextInputProps;
    use tilo_ui_base::component::{Bound, Described, Event, Fired, Intent, Value};
    let queue: tilo_ui_base::Intents<Fired> = tilo_ui_base::Intents::default();
    let address = Bound::<String>::default();
    let props = || TextInputProps {
        value: address.clone(),
        web_address: Some(String::new()),
        submit: Event::View(Intent::new(&queue, "field", "submit")),
        cancel: Event::View(Intent::new(&queue, "field", "cancel")),
        suggestions: vec![
            SuggestionProps {
                label: Some("Places".into()),
                header: true,
                ..Default::default()
            },
            SuggestionProps {
                value: "https://islands.example/".into(),
                label: Some("Ferry".into()),
                choose: Event::View(Intent::new(&queue, "ferry", "choose")),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut field = TextInput::from_props("field", props());
    assert!(!field.is_completion_open());
    // On a rebuild the host restores focus after the rows have arrived.
    field.set_focus(true);
    assert!(field.is_completion_open());
    field.set_focus(false);
    assert!(!field.is_completion_open());
    field.set_props(props());
    field.set_text("a different page");
    field.set_focus(true);
    assert!(!field.is_completion_open());
    field.set_text("");
    type_text(&mut field, "fer");
    field.set_props(props());
    assert_eq!(field.value(), "fer");
    assert!(field.is_completion_open());
    assert!(press_named(&mut field, NamedKey::ArrowDown));
    type_text(&mut field, "r");
    assert!(!field.is_completion_open());
    assert!(press_named(&mut field, NamedKey::Enter));
    let sent = queue.take();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, "submit");
    assert_eq!(sent[0].value, Some(Value::Text("ferr".into())));

    field.set_props(props());
    assert!(press_named(&mut field, NamedKey::ArrowDown));
    assert!(press_named(&mut field, NamedKey::Enter));
    let sent = queue.take();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, "choose");
    assert_eq!(sent[0].value, None);
    assert_eq!(field.value(), "ferr");
    assert!(!field.is_completion_open());

    field.set_props(props());
    assert!(press_named(&mut field, NamedKey::Escape));
    assert_eq!(queue.take()[0].event, "cancel");
    assert!(!field.is_completion_open());
}

fn ada() -> Vec<MentionCandidate> {
    vec![MentionCandidate::new(
        tilo_member_types::MemberId::person("u_ada"),
        "Ada Lovelace",
        tilo_ui_base::tokens::PresenceHue::of_identity("u_ada"),
    )]
}

tilo_test_env::scenario! {
    /// Which fields offer emoji and mentions.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_field_offers_completions_by_its_kind;

    phase a_prose_field_offers_emoji_and_mentions_and_nothing_closes_a_dismissed_one;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut input = focused_with_people(ada());
        type_text(&mut input, "hi @ad");
        assert!(input.is_completion_open(), "a mention offers the roster");
        assert_eq!(input.completion.rows()[0].value, "@Ada Lovelace");
        assert!(press_named(&mut input, NamedKey::Enter));
        assert_eq!(
            input.value(),
            "hi @Ada Lovelace ",
            "the mention, then a space to type on after"
        );
        assert!(
            !input.is_completion_open(),
            "the accepted mention is not a token"
        );
        type_text(&mut input, "and more");
        assert!(
            !input.is_completion_open(),
            "typing after an accepted mention does not offer it again"
        );

        // Escape dismisses a mention, and a new token opens it again.
        let mut input = focused_with_people(ada());
        type_text(&mut input, "hi @ad");
        assert!(press_named(&mut input, NamedKey::Escape));
        assert!(!input.is_completion_open());
        type_text(&mut input, "a");
        assert!(!input.is_completion_open(), "the dismissed @ stays closed");
        type_text(&mut input, " @a");
        assert!(input.is_completion_open(), "a new @ opens it again");

        // An input method owns the keys the list would take.
        let mut input = focused_with_people(ada());
        type_text(&mut input, "hi @ad");
        assert!(input.is_completion_open());
        let mut document = AutoCommit::new();
        drive(
            &mut input,
            &mut document,
            &WindowEvent::Ime(winit::event::Ime::Preedit("a".to_owned(), None)),
            Modifiers::default(),
        );
        assert!(
            !input.is_completion_open(),
            "the input method owns the keys the list would take"
        );

        let mut input = focused_with_people(Vec::new());
        type_text(&mut input, "pizza :piz");
        assert!(
            input.is_completion_open(),
            "a shortcode offers the catalogue"
        );
        assert_eq!(input.completion.rows()[0].value, "🍕");
        assert!(press_named(&mut input, NamedKey::Tab));
        assert_eq!(input.value(), "pizza 🍕");
    }

    phase plain_opt_outs_and_structured_kinds_offer_nothing_they_should_not;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        for (setting, mentions, emoji) in [
            (TextCompletion::PLAIN, false, false),
            (TextCompletion::EMOJI, false, true),
            (TextCompletion::MENTIONS, true, false),
        ] {
            let mut input = focused_with_people(ada());
            input.set_completion(setting);
            type_text(&mut input, "hi @ad");
            assert_eq!(
                input.is_completion_open(),
                mentions,
                "{setting:?} and mentions"
            );

            let mut input = focused_with_people(ada());
            input.set_completion(setting);
            type_text(&mut input, "pizza :piz");
            assert_eq!(input.is_completion_open(), emoji, "{setting:?} and emoji");
        }

        for mut input in [
            focused_with_people(ada()).with_kind(TextInputKind::Search),
            focused_with_people(ada())
                .with_kind(TextInputKind::Password)
                .with_completion(TextCompletion::ALL),
            focused_with_people(ada())
                .with_kind(TextInputKind::Secret)
                .with_completion(TextCompletion::ALL),
            focused_with_people(ada())
                .with_secret(true)
                .with_completion(TextCompletion::ALL),
            focused_with_people(ada())
                .with_kind(TextInputKind::Number)
                .with_completion(TextCompletion::ALL),
            focused_with_people(ada())
                .with_kind(TextInputKind::Pin)
                .with_completion(TextCompletion::ALL),
        ] {
            let kind = input.kind();
            type_text(&mut input, "hi @ad");
            assert!(!input.is_completion_open(), "{kind:?} offers no mention");
            type_text(&mut input, " :piz");
            assert!(!input.is_completion_open(), "{kind:?} offers no emoji");
        }
    }
}

use crate::widget::completion::{Candidate, CompletionSource, Entry, SlowTier, Tier};

fn channels() -> CompletionSource {
    CompletionSource::new(
        '#',
        vec![Tier::new(vec![
            Candidate::reference("general", "#general", "channel:general").with_aside("Anything"),
            Candidate::reference("design", "#design", "channel:design"),
            Candidate::reference("dev-ops", "#dev-ops", "channel:devops"),
        ])],
    )
    .with_create("Create channel")
}

fn people_source() -> CompletionSource {
    CompletionSource::new(
        '@',
        vec![
            Tier::new(vec![Candidate::reference("Mia Chen", "@Mia Chen", "u_mia")])
                .with_header("In this conversation"),
            Tier::new(vec![
                Candidate::reference("Milan Novak", "@Milan Novak", "u_milan"),
                Candidate::reference("Leo Park", "@Leo Park", "u_leo"),
            ])
            .with_header("Members"),
        ],
    )
}

fn labels(input: &TextInput) -> Vec<String> {
    input
        .completion
        .rows()
        .iter()
        .map(|row| row.label.clone())
        .collect()
}

tilo_test_env::scenario! {
    /// The completion drawer of a field.
    /// Each phase was a test of its own and builds its own fixture.
    fn the_drawer_opens_narrows_moves_and_closes;

    phase the_views_source_opens_on_the_trigger_and_narrows_per_keystroke_in_the_field;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut input = focused_with_people(ada());
        input.set_completion_sources(vec![people_source(), channels()]);
        type_text(&mut input, "@");
        assert!(input.is_completion_open(), "it opens on the trigger itself");
        assert_eq!(
            labels(&input),
            [
                "In this conversation",
                "Mia Chen",
                "Members",
                "Milan Novak",
                "Leo Park"
            ],
            "the view's source replaces the roster for @"
        );
        assert_eq!(
            input.completion.selected().and_then(Entry::key),
            Some("u_mia"),
            "the first row starts selected"
        );
        type_text(&mut input, "mi");
        assert_eq!(
            labels(&input),
            ["Mia Chen", "Milan Novak"],
            "one list, no headers"
        );
        assert_eq!(
            input.pending_token(),
            Some(0..3),
            "the query stays in the field as the token"
        );
        type_text(&mut input, "l");
        assert_eq!(labels(&input), ["Milan Novak"]);
    }

    phase arrows_wrap_page_keys_move_tab_inserts_and_escape_and_leaving_close;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut input = focused_with_people(Vec::new());
        input.set_completion_sources(vec![channels()]);
        let inserted = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = std::rc::Rc::clone(&inserted);
        input.set_on_reference_inserted(move |_, range, reference| {
            seen.borrow_mut().push((range, reference.to_owned()));
        });
        type_text(&mut input, "see #");
        assert!(
            press_named(&mut input, NamedKey::ArrowUp),
            "up from the first wraps"
        );
        assert_eq!(
            input.completion.selected().and_then(Entry::key),
            Some("channel:devops")
        );
        assert!(press_named(&mut input, NamedKey::ArrowDown));
        assert_eq!(
            input.completion.selected().and_then(Entry::key),
            Some("channel:general")
        );
        assert!(press_named(&mut input, NamedKey::PageDown));
        assert_eq!(
            input.completion.selected().and_then(Entry::key),
            Some("channel:devops")
        );
        assert!(press_named(&mut input, NamedKey::PageUp));
        assert_eq!(
            input.completion.selected().and_then(Entry::key),
            Some("channel:general")
        );
        assert!(press_named(&mut input, NamedKey::Tab));
        assert_eq!(input.value(), "see #general ");
        assert!(!input.is_completion_open());
        assert_eq!(
            *inserted.borrow(),
            [(4..12, "channel:general".to_owned())],
            "a rich field marks the inserted run as the reference"
        );

        // Escape closes the drawer and leaves the text; the caret leaving the token closes it.
        let mut input = focused_with_people(Vec::new());
        input.set_completion_sources(vec![channels()]);
        type_text(&mut input, "#des");
        assert!(input.is_completion_open());
        assert!(press_named(&mut input, NamedKey::Escape));
        assert!(!input.is_completion_open());
        assert_eq!(input.value(), "#des", "Escape keeps what was typed");
        type_text(&mut input, "ign");
        assert!(
            !input.is_completion_open(),
            "the dismissed token stays closed"
        );

        let mut input = focused_with_people(Vec::new());
        input.set_completion_sources(vec![channels()]);
        type_text(&mut input, "#de");
        assert!(input.is_completion_open());
        press_named(&mut input, NamedKey::Home);
        assert!(!input.is_completion_open(), "the caret left the token");
    }

    phase no_match_says_so_offers_create_and_a_space_then_closes;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut input = focused_with_people(Vec::new());
        input.set_completion_sources(vec![channels()]);
        let created = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = std::rc::Rc::clone(&created);
        input.set_on_completion_create(move |trigger, name| {
            seen.borrow_mut().push((trigger, name.to_owned()));
        });
        type_text(&mut input, "#launch");
        let rows = labels(&input);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(
            rows[0].contains("launch"),
            "a notice names the query: {rows:?}"
        );
        assert_eq!(rows[1], "Create channel \u{201c}launch\u{201d}");
        assert_eq!(
            input.completion.selected().and_then(Entry::key),
            Some("\u{0}create"),
            "the notice is passed over; Create is selected"
        );
        assert!(press_named(&mut input, NamedKey::Enter));
        assert_eq!(*created.borrow(), [('#', "launch".to_owned())]);

        let mut input = focused_with_people(Vec::new());
        input.set_completion_sources(vec![people_source()]);
        type_text(&mut input, "@zz");
        assert!(input.is_completion_open(), "one row says nothing matches");
        type_text(&mut input, " ");
        assert!(
            !input.is_completion_open(),
            "a space with nothing matching was prose all along"
        );
        type_text(&mut input, "and on");
        assert!(!input.is_completion_open());
    }

    phase a_name_with_a_space_keeps_the_drawer_while_it_matches;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut input = focused_with_people(Vec::new());
        input.set_completion_sources(vec![people_source()]);
        type_text(&mut input, "@milan n");
        assert_eq!(labels(&input), ["Milan Novak"]);
        assert!(press_named(&mut input, NamedKey::Enter));
        assert_eq!(input.value(), "@Milan Novak ");
    }

    phase a_slow_source_shows_progress_and_its_rows_arrive_below_without_moving_the_selection;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut input = focused_with_people(Vec::new());
        let waiting = people_source().with_slow(SlowTier {
            header: "Outside the workspace".into(),
            candidates: None,
        });
        input.set_completion_sources(vec![waiting]);
        type_text(&mut input, "@mi");
        assert_eq!(
            labels(&input),
            ["Mia Chen", "Milan Novak", "Outside the workspace"]
        );
        press_named(&mut input, NamedKey::ArrowDown);
        assert_eq!(
            input.completion.selected().and_then(Entry::key),
            Some("u_milan")
        );
        let arrived = people_source().with_slow(SlowTier {
            header: "Outside the workspace".into(),
            candidates: Some(vec![Candidate::reference(
                "Mika Ross",
                "@Mika Ross",
                "u_mika",
            )]),
        });
        input.set_completion_sources(vec![arrived]);
        assert_eq!(
            labels(&input),
            [
                "Mia Chen",
                "Milan Novak",
                "Outside the workspace",
                "Mika Ross"
            ]
        );
        assert_eq!(
            input.completion.selected().and_then(Entry::key),
            Some("u_milan"),
            "what arrives late never moves the selection"
        );
    }

    phase the_drawer_is_a_list_that_names_its_count_and_selected_row;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut input = focused_with_people(Vec::new());
        input.set_completion_sources(vec![channels()]);
        type_text(&mut input, "#d");
        draw_with_theme(&mut input, &Theme::light());
        let node = Widget::accessibility(&input).expect("the field is accessible");
        let drawer = node
            .children
            .iter()
            .find(|child| child.role == tilo_ui_base::a11y::Role::ListBox)
            .expect("the open drawer is a list box");
        assert!(
            drawer
                .name
                .as_deref()
                .is_some_and(|name| name.contains('2')),
            "it names how many results: {:?}",
            drawer.name
        );
        assert_eq!(drawer.description.as_deref(), Some("design"));
        let options: Vec<_> = drawer
            .children
            .iter()
            .filter(|row| row.role == tilo_ui_base::a11y::Role::ListBoxOption)
            .collect();
        assert_eq!(options.len(), 2);
        assert!(options[0].state.selected);
    }
}

fn paint_with_drawer(input: &mut TextInput, theme: &Theme) {
    draw_with_theme(input, theme);
    let presence = tilo_ui_base::presence::PresenceCtx::empty();
    let mut text = TextRenderer::new();
    let mut scene = Scene::new();
    Widget::draw_overlay(
        input,
        &mut tilo_ui_base::draw::DrawCtx::new(
            &mut scene,
            Affine::IDENTITY,
            &mut text,
            theme,
            presence.draw_env(),
        ),
    );
}

#[test]
fn the_drawer_height_follows_its_rows_on_the_spring_and_lands_under_reduced_motion() {
    for reduced in [false, true] {
        let mut theme = Theme::light();
        theme.reduce_motion = reduced;
        let mut input = focused_with_people(Vec::new());
        input.set_completion_sources(vec![channels()]);
        type_text(&mut input, "#");
        paint_with_drawer(&mut input, &theme);
        assert!(!input.completion.is_animating(), "opening does not grow");
        type_text(&mut input, "d");
        tilo_ui_base::motion::note_source(tilo_ui_base::tokens::MotionSource::Pointer);
        paint_with_drawer(&mut input, &theme);
        assert_eq!(
            input.completion.is_animating(),
            !reduced,
            "three rows narrowed to two: the height moves, unless motion is reduced (reduced: {reduced})"
        );
    }
}
