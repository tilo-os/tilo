use super::*;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::{component::Fired, component::Intent};
use tilo_ui_controls::testing::dispatch;
use tilo_ui_controls::widget::MentionCandidate;
use tilo_ui_controls::{
    widget::completion::Candidate, widget::completion::CompletionSource, widget::completion::Tier,
};
use vello::Scene;
use vello::kurbo::Affine;

fn topic(name: &str) -> InlineView {
    InlineView::Resource {
        title: name.to_owned(),
        icon: None,
        detail: None,
    }
}

/// A composer whose system sources offer two topics for `#`, and the workspace's Ada for `@`.
fn field(edits: &tilo_ui_base::Intents<Fired>) -> RichInput {
    let props = RichInputProps {
        value: Bound {
            edits: Some(Intent::new(edits, "draft", "value")),
            ..Bound::default()
        },
        placeholder: Some("Message".into()),
        enabled: true,
        ..RichInputProps::default()
    };
    let mut input = RichInput::from_props("draft", props);
    input.set_sources(vec![CompletionSource::new(
        '#',
        vec![Tier::new(vec![
            Candidate::reference("release notes", "#release notes", "topic:release notes"),
            Candidate::reference("design", "#design", "topic:design"),
        ])],
    )]);
    input
        .line
        .inner_mut()
        .set_mention_candidates(vec![MentionCandidate::new(
            MemberId::person("u_ada"),
            "Ada Lovelace",
            tilo_ui_base::tokens::PresenceHue::of_identity("u_ada"),
        )]);
    Widget::set_focus(&mut input, true);
    input
}

fn type_text(input: &mut RichInput, text: &str) {
    for character in text.chars() {
        dispatch(
            input,
            &tilo_ui_base::synthetic_input::char_key(&character.to_string()),
        );
    }
}

fn last_value(edits: &tilo_ui_base::Intents<Fired>) -> Option<RichText> {
    edits
        .take()
        .into_iter()
        .filter_map(|fired| match fired.value {
            Some(Value::Rich(rich)) => Some(rich),
            _ => None,
        })
        .next_back()
}

tilo_test_env::scenario! {
    /// What a rich input takes in, shows and reads back.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_rich_input_takes_references_mentions_values_and_submit;

    phase an_inline_editor_requests_focus_once_and_escape_leaves_the_completion_first;
    {
        let edits = tilo_ui_base::Intents::default();
        let cancels = tilo_ui_base::Intents::default();
        let props = || RichInputProps {
            autofocus: true,
            cancel: Event::View(Intent::new(&cancels, "revision", "cancel")),
            ..RichInputProps::default()
        };
        let mut editor = RichInput::from_props("revision", props());
        assert_eq!(Widget::wants_focus(&editor).as_deref(), Some("revision"));
        assert_eq!(Widget::take_focus_request(&mut editor).as_deref(), Some("revision"));
        assert!(editor.set_props(props()));
        assert!(Widget::take_focus_request(&mut editor).is_none());
        let mut input = field(&edits);
        input.line.inner_mut().set_cancel_event(props().cancel);
        type_text(&mut input, "see #rel");
        let escape = tilo_ui_base::synthetic_input::named_key(winit::keyboard::NamedKey::Escape);
        dispatch(&mut input, &escape);
        assert!(cancels.take().is_empty());
        assert_eq!(input.line.value(), "see #rel");
        dispatch(&mut input, &escape);
        assert_eq!(cancels.take().len(), 1);
    }

    phase a_picked_reference_goes_in_as_a_reference_with_how_it_reads;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let edits = tilo_ui_base::Intents::default();
        let mut input = field(&edits);
        type_text(&mut input, "see #rel");
        dispatch(
            &mut input,
            &tilo_ui_base::synthetic_input::named_key(winit::keyboard::NamedKey::Tab),
        );
        type_text(&mut input, "now");
        let rich = last_value(&edits).expect("each edit reports the rich text");
        assert_eq!(rich.blocks[0].text, "see #release notes now");
        let block = &rich.blocks[0];
        assert_eq!(block.marks.len(), 1, "{:?}", block.marks);
        let mark = &block.marks[0];
        assert_eq!(mark.name, "mention");
        assert_eq!(mark.value, Attr::Text("topic:release notes".into()));
        assert_eq!(
            (mark.start, mark.end),
            (4, 18),
            "the run of `#release notes`, in characters"
        );
        assert_eq!(rich.embeds.len(), 1);
        assert_eq!(rich.embeds[0].view, topic("release notes"));
    }

    phase a_person_from_the_workspace_goes_in_as_a_mention_of_their_member_id;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let edits = tilo_ui_base::Intents::default();
        let mut input = field(&edits);
        type_text(&mut input, "@ad");
        dispatch(
            &mut input,
            &tilo_ui_base::synthetic_input::named_key(winit::keyboard::NamedKey::Enter),
        );
        let rich = last_value(&edits).expect("the pick reported the rich text");
        assert_eq!(crate::rich_doc::plain_text(&rich), "@Ada Lovelace ");
        assert_eq!(
            rich.blocks[0].marks[0].value,
            Attr::Text(reference(&MemberId::person("u_ada")))
        );
        assert_eq!(
            rich.embeds[0].view,
            InlineView::Person {
                identity: MemberId::person("u_ada"),
                name: "Ada Lovelace".into()
            }
        );
    }

    phase the_people_the_system_gives_are_the_at_drawer_who_spoke_last_first_beside_the_other_sources;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let edits = tilo_ui_base::Intents::default();
        let mut input = field(&edits);
        let given = RichInputProps {
            value: input.value.clone(),
            placeholder: Some("Message".into()),
            enabled: true,
            speakers: vec![person(&MemberId::person("u_bo"), "Bo")],
            people: vec![
                person(&MemberId::person("u_ada"), "Ada Lovelace"),
                person(&MemberId::person("u_bo"), "Bo"),
                person(&MemberId::agent("planner", "u_bo"), "Planner"),
            ],
            format: None,
            ..RichInputProps::default()
        };
        assert!(input.set_props(given), "the people change in place");
        let presence = PresenceCtx::default();
        Decorator::draw(&mut input, &mut tilo_ui_base::DrawCtx::new(&mut Scene::new(), Affine::IDENTITY, &mut TextRenderer::new(), &Theme::dark(), presence.draw_env()));
        let offered = input
            .offered()
            .into_iter()
            .map(|source| {
                let tiers: Vec<(Option<String>, Vec<String>)> = source
                    .tiers
                    .iter()
                    .map(|tier| {
                        (
                            tier.header.clone(),
                            tier.candidates.iter().map(|c| c.key.clone()).collect(),
                        )
                    })
                    .collect();
                (source.trigger, tiers)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            offered,
            [
                (
                    '#',
                    vec![(
                        None,
                        vec!["topic:release notes".to_owned(), "topic:design".to_owned()]
                    )]
                ),
                (
                    '@',
                    vec![
                        (
                            Some("In this conversation".to_owned()),
                            vec![reference(&MemberId::person("u_bo"))]
                        ),
                        (
                            Some("Members".to_owned()),
                            vec![
                                reference(&MemberId::person("u_ada")),
                                reference(&MemberId::agent("planner", "u_bo"))
                            ]
                        ),
                    ]
                ),
            ],
            "the system's `#` stays, and `@` offers who spoke, then the other members"
        );
        type_text(&mut input, "@pla");
        dispatch(
            &mut input,
            &tilo_ui_base::synthetic_input::named_key(winit::keyboard::NamedKey::Enter),
        );
        let rich = last_value(&edits).expect("the pick reported the rich text");
        assert_eq!(
            rich.blocks[0].marks[0].value,
            Attr::Text(reference(&MemberId::agent("planner", "u_bo")))
        );
    }

    phase a_selection_tracks_a_collaborators_edit_before_the_next_keystroke;
    {
        let edits = tilo_ui_base::Intents::default();
        let mut input = field(&edits);
        type_text(&mut input, "the old sea");
        let mut incoming = last_value(&edits).unwrap();
        input.line.inner_mut().set_selection(7, 4);
        incoming.blocks[0].text.insert_str(0, "Café · ");
        input.value.state.set(incoming);
        type_text(&mut input, "blue");
        let note = last_value(&edits).unwrap();
        assert_eq!(note.blocks[0].text, "Café · the blue sea");
    }

    phase a_starter_hands_back_the_caret_once_without_writing_the_draft_again;
    {
        let edits = tilo_ui_base::Intents::default();
        let mut input = field(&edits);
        Widget::set_focus(&mut input, false);
        let value = input.value.clone();
        let props = || RichInputProps {
            value: value.clone(),
            placeholder: Some("Message".into()),
            format: Some("focus-end:1".into()),
            ..RichInputProps::default()
        };
        let mut prompt = RichText::default();
        prompt.blocks.push(Block { kind: "paragraph".into(), text: "Café".into(), ..Block::default() });
        value.state.set(prompt);
        assert!(input.set_props(props()));
        assert_eq!(Widget::take_focus_request(&mut input).as_deref(), Some("draft"));
        assert!(edits.take().is_empty());
        Widget::set_focus(&mut input, true);
        type_text(&mut input, " noir");
        let mut incoming = last_value(&edits).unwrap();
        assert_eq!(incoming.blocks[0].text, "Café noir");
        input.line.inner_mut().set_selection(0, "Café".len());
        incoming.blocks[0].text.push('!');
        value.state.set(incoming);
        assert!(input.set_props(props()));
        assert!(Widget::take_focus_request(&mut input).is_none());
        type_text(&mut input, "Thé");
        assert_eq!(last_value(&edits).unwrap().blocks[0].text, "Thé noir!");
        let mut reopened = RichInput::from_props("draft", props());
        assert!(Widget::take_focus_request(&mut reopened).is_none());
    }

    phase formatting_a_selection_survives_a_new_field_and_a_repeated_render;
    {
        let edits = tilo_ui_base::Intents::default();
        let mut input = field(&edits);
        Widget::set_focus(&mut input, true);
        type_text(&mut input, "Café noir");
        input.line.inner_mut().set_selection("Café".len(), 0);
        let value = input.value.clone();
        let props = || RichInputProps {
            value: value.clone(),
            placeholder: Some("Message".into()),
            format: Some("bold:1".into()),
            ..RichInputProps::default()
        };
        assert!(input.set_props(props()));
        let draft = last_value(&edits).unwrap();
        let mark = &draft.blocks[0].marks[0];
        assert_eq!((mark.start, mark.end, mark.name.as_str()), (0, 4, "strong"));
        assert!(input.set_props(props()));
        assert!(edits.take().is_empty());
        let restored = RichInput::from_props("draft", props());
        assert_eq!(restored.rich(), draft);
        assert_eq!(restored.line.value(), "Café noir");
    }

    phase assistive_edits_reach_the_binding_before_the_next_event;
    {
        let edits = tilo_ui_base::Intents::default();
        let mut input = field(&edits);
        let mut doc = automerge::AutoCommit::new();
        assert!(Widget::perform_action(
            &mut input,
            &tilo_ui_base::a11y::Action::SetValue("First line\nSecond line".into()),
            &[],
            &mut tilo_ui_base::widget::Edits::lend(&mut doc),
            &automerge::ROOT,
        ));
        let note = last_value(&edits).expect("a Save action can read the edit immediately");
        assert_eq!(note.blocks[1].text, "Second line");
        dispatch(&mut input, &tilo_ui_base::synthetic_input::cursor_moved(4.0, 5.0));
        assert!(edits.take().is_empty());
    }

    phase moving_over_an_empty_paragraph_does_not_replace_it_with_an_empty_document;
    {
        let edits = tilo_ui_base::Intents::default();
        let mut input = field(&edits);
        let mut note = RichText::default();
        note.blocks.push(Block { kind: "paragraph".into(), ..Block::default() });
        input.value.state.set(note);
        dispatch(&mut input, &tilo_ui_base::synthetic_input::cursor_moved(4.0, 5.0));
        assert!(edits.take().is_empty());
    }

    phase a_value_cleared_elsewhere_empties_the_field;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let edits = tilo_ui_base::Intents::default();
        let mut input = field(&edits);
        type_text(&mut input, "hello");
        assert_eq!(crate::rich_doc::plain_text(&input.rich()), "hello");
        input.value.state.set(RichText::default());
        assert!(input.follow(), "the host's empty draft is shown");
        assert_eq!(input.rich(), RichText::default());
    }

    phase the_field_answers_to_the_key_its_node_has_in_the_composed_tree;
    {
        // The host finds the field by this id to give it the keyboard and to type what a press
        // left waiting into it: a field with no id is one nothing can reach.
        let edits = tilo_ui_base::Intents::<Fired>::default();
        let input = field(&edits);
        assert_eq!(Widget::test_id(&input), Some("draft"));
    }

    phase rich_text_reads_back_as_the_text_and_marks_it_was_shown_with;
    {
        let rich = rich_of(
            "ping @Ada\nsecond",
            &[MarkSpan::new(5..9, Mark::Mention(MemberId::person("u_ada")))],
            &HashMap::from([(
                reference(&MemberId::person("u_ada")),
                InlineView::Person {
                    identity: MemberId::person("u_ada"),
                    name: "Ada".into(),
                },
            )]),
        );
        assert_eq!(rich.blocks.len(), 2);
        assert_eq!(rich.blocks[0].marks[0].start, 5);
        let (text, marks) = line_of(&rich);
        assert_eq!(text, "ping @Ada\nsecond");
        assert_eq!(marks, [MarkSpan::new(5..9, Mark::Mention(MemberId::person("u_ada")))]);
    }

    phase with_submit_enter_sends_what_was_written_and_breaks_no_line;
    {
        let edits = tilo_ui_base::Intents::<Fired>::default();
        let submits = tilo_ui_base::Intents::<Fired>::default();
        let props = RichInputProps {
            value: Bound {
                edits: Some(Intent::new(&edits, "draft", "value")),
                ..Bound::default()
            },
            placeholder: Some("Message".into()),
            submit: Event::View(Intent::new(&submits, "draft", "submit")),
            ..RichInputProps::default()
        };
        let mut input = RichInput::from_props("draft", props);
        Widget::set_focus(&mut input, true);
        type_text(&mut input, "On all three");
        dispatch(
            &mut input,
            &tilo_ui_base::synthetic_input::named_key(winit::keyboard::NamedKey::Enter),
        );
        assert_eq!(submits.take().len(), 1, "Enter sends");
        let written = last_value(&edits).expect("what was typed");
        assert_eq!(line_of(&written).0, "On all three", "no line was broken");

        // Unsent edits stay intact when a send fails (the host does not clear the bound value).
        type_text(&mut input, " retry");
        assert_eq!(
            crate::rich_doc::plain_text(&input.rich()),
            "On all three retry",
            "failed send keeps unsent draft intact"
        );
        let ctrl_enter = tilo_ui_base::synthetic_input::named_key(winit::keyboard::NamedKey::Enter);
        tilo_ui_controls::testing::Dispatch::new()
            .modifiers(winit::keyboard::ModifiersState::CONTROL)
            .send(&mut input, &ctrl_enter);
        assert_eq!(submits.take().len(), 1, "Ctrl+Enter also submits");

        // When the host clears the draft after a successful send, the next keystroke lands in an
        // empty composer even before a relayout runs.
        input.value.state.set(RichText::default());
        type_text(&mut input, "Next turn");
        assert_eq!(
            crate::rich_doc::plain_text(&input.rich()),
            "Next turn",
            "host clear applies before subsequent typing without concatenating"
        );
    }
}

fn person(identity: &MemberId, name: &str) -> Person {
    Person::new(identity.clone(), name)
}

/// The value a mention of `member` is stored as.
fn reference(member: &MemberId) -> String {
    tilo_reference::Embed::Member(member.clone()).mark_value()
}
