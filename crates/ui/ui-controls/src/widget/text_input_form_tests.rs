//! A field among other controls: its selection and caret as it is typed in, its
//! submit boundary and accessory, the personal words that protect an
//! autocorrection, and a paste that arrives late.
use super::super::*;
use super::body_size;
use super::draw_to_populate;
use super::drive;
use super::layout_height;
use super::mods;
use tilo_ui_base::{
    synthetic_input::char_key, synthetic_input::cursor_moved, synthetic_input::mouse_press,
    synthetic_input::mouse_release, synthetic_input::named_key,
};

tilo_test_env::scenario! {
    fn a_field_keeps_its_selection_kind_and_row_as_it_is_typed_in;

    phase a_field_keeps_its_selection_caret_and_document_size;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        {
            let mut input = TextInput::local().with_initial_value("Ae\u{301}👋B");
            input.core.set_selection(8, 1);

            assert_eq!(input.selection_range_public(), Some((1, 8)));
            assert_eq!(input.selection_anchor_focus_public(), Some((8, 1)));
        }

        // Typing collapses an empty (drag) selection and goes on from the caret.
        for (text, caret, expected) in [("", 0, "Nx"), ("ab", 1, "aNxb")] {
            let mut ti = TextInput::new(Vec::new());
            ti.set_text(text);
            ti.core.set_selection(caret, caret);
            ti.insert_str("N");
            assert_eq!(ti.selection_range_public(), None);
            assert_eq!(ti.cursor_pos(), caret + 1);
            ti.insert_str("x");
            assert_eq!(ti.value(), expected);
            assert_eq!(ti.selection_range_public(), None);
        }

        {
            let theme = Theme::dark();
            let mut small = TextInput::local().control_size(ControlSize::Small);
            assert_eq!(layout_height(&mut small, &theme, 200.0), 28.0);
            assert!(
                (FieldFace::height(ControlSize::Regular, &theme) - 32.0).abs() < 1e-9,
                "the painted face agrees with the retained field"
            );
        }

        {
            let theme = Theme::dark();
            let mut notes = TextInput::local().with_min_lines(4);
            let height = layout_height(&mut notes, &theme, 300.0);
            let line = body_size() * LINE_HEIGHT_RATIO;
            assert!(
                height >= 4.0 * line,
                "four lines tall while empty: {height} vs line {line}"
            );
            let mut one = TextInput::local().multiline(true);
            assert!(
                layout_height(&mut one, &theme, 300.0) >= 32.0,
                "a wrapping field is never shorter than a single-line one"
            );
            let single = TextInput::local();
            assert!(
                (notes.text_inset_x(&theme) - single.text_inset_x(&theme)).abs() < 1e-9,
                "wrapping and single-line fields start their text at one inset"
            );
        }

        {
            let theme = Theme::dark();
            let plain = TextInput::local().multiline(true).with_plain_chrome();
            assert_eq!(plain.text_inset_x(&theme), 0.0);
            let mut document = TextInput::local().multiline(true).with_plain_chrome();
            document.keep_document_inset();
            assert_eq!(document.text_inset_x(&theme), ML_PAD_X);
        }

        {
            let reading = TextInput::local().with_text_role(TextRole::Reading);
            assert_eq!(reading.placeholder_style(16.0).family, FontChoice::Serif);
            let code = TextInput::local().with_text_role(TextRole::Code);
            assert_eq!(code.placeholder_style(13.0).family, FontChoice::Monospace);
            let body = TextInput::local();
            assert_eq!(body.placeholder_style(14.0).family, FontChoice::SansSerif);
        }

        {
            let mut ti = TextInput::local().with_initial_value("abc");
            ti.set_cursor_pos(1);
            ti.set_text("hello");
            assert_eq!(ti.cursor_pos(), 5);
        }

        {
            let big = Theme::dark().with_text_scale(2.0);
            let mut document = TextInput::local().with_content_size(12.0);
            let mut chrome = TextInput::local();
            assert!(
                layout_height(&mut document, &big, 200.0) < layout_height(&mut chrome, &big, 200.0),
                "a document-space field keeps its size under a large text scale"
            );
            assert!((document.scale_for(2.0) - 1.0).abs() < f32::EPSILON);
        }
    }

    phase field_kinds_set_their_text_kind_while_typing;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        for (kind, text) in [
            (TextInputKind::Prose, TextKind::Prose),
            (TextInputKind::Search, TextKind::Prose),
            (TextInputKind::Username, TextKind::Identifier),
            (TextInputKind::Email, TextKind::Identifier),
            (TextInputKind::Url, TextKind::Url),
            (TextInputKind::Number, TextKind::Numeric),
            (TextInputKind::Code, TextKind::Code),
            (TextInputKind::Password, TextKind::Secret),
            (TextInputKind::Secret, TextKind::Secret),
        ] {
            assert_eq!(kind.text_kind(), text, "{kind:?}");
            let input = TextInput::local().with_kind(kind);
            assert_eq!(input.multiline_style(1.0).kind, text, "{kind:?}");
        }
    }
}

tilo_test_env::scenario! {
    fn a_field_that_submits_or_pastes_publishes_once;

    phase submit_accessory_and_span_highlighting;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        {
            let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
            let sink = seen.clone();
            let mut ti = TextInput::local()
                .with_initial_value("https://tilo.so")
                .on_submit(move |text| sink.borrow_mut().push(text.to_string()));
            ti.set_focus(true);
            let mut doc = AutoCommit::new();
            assert!(drive(
                &mut ti,
                &mut doc,
                &named_key(NamedKey::Enter),
                mods(false, false)
            ));
            assert_eq!(seen.borrow().as_slice(), ["https://tilo.so"]);
            assert!(ti.take_submit(), "the polled signal still fires");
        }

        {
            let mut ti = TextInput::local()
                .with_initial_value("query")
                .with_clear_button();
            ti.apply_layout_external(Rect::new(0.0, 0.0, 240.0, 32.0));
            draw_to_populate(&mut ti);
            let node = Widget::accessibility(&ti).expect("field semantics");
            assert_eq!(node.children.len(), 1);
            assert_eq!(node.children[0].name.as_deref(), Some("Clear"));
            let rect = Widget::synthetic_accessibility_rect(&ti, &[0]).expect("accessory rect");
            assert!(rect.x1 <= 240.0 && rect.x0 > 120.0, "{rect:?}");
            let mut doc = AutoCommit::new();
            drive(
                &mut ti,
                &mut doc,
                &cursor_moved(rect.center().x, rect.center().y),
                mods(false, false),
            );
            assert!(drive(&mut ti, &mut doc, &mouse_press(), mods(false, false)));
            assert_eq!(ti.value(), "");
            assert_eq!(
                ti.take_dirty().as_deref(),
                Some(""),
                "clearing is a user edit"
            );
            let node = Widget::accessibility(&ti).expect("field semantics");
            assert!(
                node.children.is_empty(),
                "an empty field hides its clear button"
            );
        }

        {
            let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<bool>::new()));
            let sink = seen.clone();
            let mut ti = TextInput::local().with_trailing_accessory(
                tilo_ui_base::icons::Icon::X,
                "Clear for every photo",
                AccessoryAction::Toggle {
                    pressed: false,
                    on_toggle: Box::new(move |on| sink.borrow_mut().push(on)),
                },
            );
            ti.apply_layout_external(Rect::new(0.0, 0.0, 240.0, 32.0));
            draw_to_populate(&mut ti);
            let node = Widget::accessibility(&ti).expect("field semantics");
            assert_eq!(node.children.len(), 1, "shown while the field is empty");
            let toggle = &node.children[0];
            assert_eq!(toggle.role, tilo_ui_base::a11y::Role::ToggleButton);
            assert_eq!(toggle.state.checked, Some(false));
            let target = toggle.action_target.clone().expect("agents can reach it");

            let rect = Widget::synthetic_accessibility_rect(&ti, &[0]).expect("accessory rect");
            let mut doc = AutoCommit::new();
            drive(
                &mut ti,
                &mut doc,
                &cursor_moved(rect.center().x, rect.center().y),
                mods(false, false),
            );
            assert!(drive(&mut ti, &mut doc, &mouse_press(), mods(false, false)));
            assert_eq!(ti.accessory_pressed(), Some(true));
            let node = Widget::accessibility(&ti).expect("field semantics");
            assert_eq!(node.children[0].state.checked, Some(true));

            let root = automerge::ROOT;
            assert!(Widget::perform_semantic_action(
                &mut ti,
                &target,
                &tilo_ui_base::a11y::Action::Activate,
                &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                &root,
            ));
            assert_eq!(seen.borrow().as_slice(), [true, false]);
            assert_eq!(ti.accessory_pressed(), Some(false));

            ti.set_accessory_pressed(true);
            assert_eq!(ti.accessory_pressed(), Some(true), "the host syncs it");
            assert!(ti.take_dirty().is_none(), "toggling is not a text edit");
        }

        {
            let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
            let sink = seen.clone();
            let mut ti = TextInput::local()
                .with_initial_value("example.org")
                .with_trailing_accessory(
                    tilo_ui_base::icons::Icon::ArrowRight,
                    "Go",
                    AccessoryAction::Submit,
                )
                .on_submit(move |text| sink.borrow_mut().push(text.to_string()));
            ti.apply_layout_external(Rect::new(0.0, 0.0, 240.0, 32.0));
            draw_to_populate(&mut ti);
            let node = Widget::accessibility(&ti).expect("field semantics");
            assert!(node.children.is_empty(), "no go button at rest");

            ti.set_focus(true);
            draw_to_populate(&mut ti);
            let node = Widget::accessibility(&ti).expect("field semantics");
            assert_eq!(node.children.len(), 1, "the go button shows while editing");
            assert_eq!(node.children[0].name.as_deref(), Some("Go"));
            assert_eq!(node.children[0].role, tilo_ui_base::a11y::Role::Button);
            assert!(
                !node.children[0].state.disabled,
                "with something to go with, the go button is ready"
            );
            let rect = Widget::synthetic_accessibility_rect(&ti, &[0]).expect("accessory rect");
            let mut doc = AutoCommit::new();
            drive(
                &mut ti,
                &mut doc,
                &cursor_moved(rect.center().x, rect.center().y),
                mods(false, false),
            );
            assert!(drive(&mut ti, &mut doc, &mouse_press(), mods(false, false)));
            assert_eq!(seen.borrow().as_slice(), ["example.org"]);
            assert!(ti.take_submit(), "the polled signal fires too");
            assert_eq!(ti.value(), "example.org", "going is not an edit");

            ti.set_text("");
            draw_to_populate(&mut ti);
            let node = Widget::accessibility(&ti).expect("field semantics");
            assert_eq!(node.children.len(), 1, "an empty field still shows it");
            assert!(
                node.children[0].state.disabled,
                "nothing typed: nothing to submit"
            );
            let target = node.children[0]
                .action_target
                .clone()
                .expect("agents can reach it");
            let root = automerge::ROOT;
            assert!(
                !Widget::perform_semantic_action(
                    &mut ti,
                    &target,
                    &tilo_ui_base::a11y::Action::Activate,
                    &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                    &root,
                ),
                "activating a go button with nothing to go with does nothing"
            );
            drive(
                &mut ti,
                &mut doc,
                &cursor_moved(rect.center().x, rect.center().y),
                mods(false, false),
            );
            assert!(drive(&mut ti, &mut doc, &mouse_press(), mods(false, false)));
            assert!(
                !ti.take_submit(),
                "a press on it submits nothing: the empty field is never refused"
            );
            assert!(ti.is_focused, "the press was the field's own");
            assert!(
                seen.borrow().as_slice() == ["example.org"],
                "nothing new went"
            );
        }

        {
            let mut ti = TextInput::local()
                .with_secret(true)
                .with_initial_value("sesame")
                .with_trailing_accessory(
                    tilo_ui_base::icons::Icon::ArrowRight,
                    "Unlock",
                    AccessoryAction::Submit,
                );
            ti.apply_layout_external(Rect::new(0.0, 0.0, 240.0, 32.0));
            ti.set_focus(true);
            draw_to_populate(&mut ti);
            let go = Widget::synthetic_accessibility_rect(&ti, &[0]).expect("accessory rect");
            let reveal = ti
                .reveal_control_rect()
                .expect("a secret field shows its own");
            assert!(
                (go.x1 - 240.0).abs() < 1e-9,
                "the go button ends the field: {go:?}"
            );
            assert!(
                reveal.x1 <= go.x0,
                "the show/hide control steps inboard of it instead of under it: {reveal:?} beside {go:?}"
            );
            let mut doc = AutoCommit::new();
            drive(
                &mut ti,
                &mut doc,
                &cursor_moved(go.center().x, go.center().y),
                mods(false, false),
            );
            assert!(drive(&mut ti, &mut doc, &mouse_press(), mods(false, false)));
            assert!(ti.take_submit(), "a press on the arrow submits");
            assert_eq!(ti.value(), "sesame", "going is not an edit");
            assert!(!ti.is_revealed(), "the arrow is not the show control");

            let mut doc = AutoCommit::new();
            drive(
                &mut ti,
                &mut doc,
                &cursor_moved(reveal.center().x, reveal.center().y),
                mods(false, false),
            );
            assert!(drive(&mut ti, &mut doc, &mouse_press(), mods(false, false)));
            assert!(drive(
                &mut ti,
                &mut doc,
                &mouse_release(),
                mods(false, false)
            ));
            assert!(ti.is_revealed(), "the show control still shows");
            assert!(!ti.take_submit(), "and showing is not submitting");
        }

        {
            let mut ti = TextInput::local()
                .with_initial_value("=A1+B2")
                .with_span_highlighter(|text, theme| {
                    text.match_indices("A1")
                        .map(|(at, m)| (at..at + m.len(), theme.tokens.colors.semantic.danger))
                        .collect()
                });
            ti.apply_layout_external(Rect::new(0.0, 0.0, 240.0, 32.0));
            draw_to_populate(&mut ti);
            let spans = &ti.single_attributes.as_ref().expect("highlighted").spans;
            assert_eq!(
                spans.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
                ["=", "A1", "+B2"]
            );
            assert!(spans[1].color.is_some() && spans[0].color.is_none());
        }

        {
            let theme = Theme::dark();
            let mut face = Scene::new();
            FieldFace::new(Rect::new(0.0, 0.0, 200.0, 32.0), "")
                .focused(true)
                .paint_chrome(&mut face, Affine::IDENTITY, &theme);
            let mut tr = TextRenderer::new();
            FieldFace::new(Rect::new(0.0, 0.0, 200.0, 32.0), "")
                .placeholder("Search")
                .paint(&mut face, Affine::IDENTITY, &mut tr, &theme);
            let text_rect = FieldFace::new(Rect::new(0.0, 0.0, 200.0, 32.0), "").text_rect(&theme);
            assert!(
                (text_rect.x0 - TextInput::local().text_inset_x(&theme)).abs() < 1e-9,
                "a painted field insets its text like a retained one"
            );
        }
    }

    phase delayed_paste_publishes_once_and_cancels_when_the_target_changes;
    {
        use tilo_process_services::{clipboard::ClipboardBackend, clipboard::ClipboardTarget};
        use std::sync::{Arc, Mutex, mpsc};
        #[derive(Default)]
        struct Delayed(Mutex<Option<mpsc::Sender<Option<String>>>>);
        impl ClipboardBackend for Delayed {
            fn set_text(&self, _: ClipboardTarget, _: &str) -> bool {
                false
            }
            fn text(&self, _: ClipboardTarget) -> Option<String> {
                None
            }
            fn request_text(&self, _: ClipboardTarget) -> mpsc::Receiver<Option<String>> {
                let (send, receive) = mpsc::channel();
                *self.0.lock().unwrap() = Some(send);
                receive
            }
            fn name(&self) -> &'static str {
                "delayed-paste"
            }
        }
        let _settled = tilo_ui_base::motion::testing::settled();
        let clipboard = Arc::new(Delayed::default());
        let services = tilo_process_services::process::ProcessServices::null().with_clipboard(clipboard.clone());
        let _host = tilo_process_services::process::enter(&services);
        let changes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = changes.clone();
        let mut input = TextInput::local()
            .with_initial_value("a")
            .on_change(move |value| captured.borrow_mut().push(value.to_owned()));
        input.set_focus(true);
        let mut document = AutoCommit::new();
        drive(&mut input, &mut document, &char_key("v"), mods(true, false));
        assert_eq!(input.value(), "a");
        clipboard
            .0
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .send(Some("b\nc".into()))
            .unwrap();
        Widget::sync(&mut input, &document, &automerge::ROOT);
        assert_eq!(input.value(), "abc");
        assert_eq!(&*changes.borrow(), &["abc"]);
        Widget::sync(&mut input, &document, &automerge::ROOT);
        assert_eq!(&*changes.borrow(), &["abc"]);

        for change in 0..4 {
            drive(&mut input, &mut document, &char_key("v"), mods(true, false));
            let reply = clipboard.0.lock().unwrap().take().unwrap();
            match change {
                0 => {
                    input.set_focus(false);
                    input.set_focus(true);
                }
                1 => {
                    input.set_cursor_pos(0);
                    input.set_cursor_pos(3);
                }
                2 => {
                    input.set_text("changed");
                    input.set_text("abc");
                }
                _ => {
                    input.set_read_only(true);
                    let _ = reply.send(Some("stale".into()));
                    Widget::sync(&mut input, &document, &automerge::ROOT);
                    assert_eq!(
                        input.value(),
                        "abc",
                        "read-only fields reject pending paste"
                    );
                    input.set_read_only(false);
                    Widget::sync(&mut input, &document, &automerge::ROOT);
                    assert_eq!(
                        input.value(),
                        "abc",
                        "re-enabling must not revive stale paste"
                    );
                    continue;
                }
            }
            let _ = reply.send(Some("stale".into()));
            Widget::sync(&mut input, &document, &automerge::ROOT);
            assert_eq!(
                input.value(),
                "abc",
                "changed target must cancel delayed paste"
            );
        }

        // The same field, text and selection survive both leaving the window
        // and pressing the field's select-all shortcut again.
        input.select_all();
        for reselect in [false, true] {
            drive(&mut input, &mut document, &char_key("v"), mods(true, false));
            let reply = clipboard.0.lock().unwrap().take().unwrap();
            if reselect {
                input.select_all();
            } else {
                input.window_focus_changed(false);
                input.window_focus_changed(true);
            }
            let _ = reply.send(Some("stale".into()));
            Widget::sync(&mut input, &document, &automerge::ROOT);
            assert!(input.is_focused());
            assert_eq!(input.selection_range_public(), Some((0, 3)));
            assert_eq!(input.value(), "abc");
            assert_eq!(&*changes.borrow(), &["abc"]);
        }
        drive(&mut input, &mut document, &char_key("v"), mods(true, false));
        let fresh = clipboard.0.lock().unwrap().take().unwrap();
        fresh.send(Some("fresh".into())).unwrap();
        Widget::sync(&mut input, &document, &automerge::ROOT);
        assert_eq!(input.value(), "fresh");
        assert_eq!(&*changes.borrow(), &["abc", "fresh"]);

        // Enter can arrive before another app has served the clipboard.
        // Never open the previous address. Only a successful paste can submit.
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let edited = events.clone();
        let sent = events.clone();
        let address = tilo_ui_base::LocalState::new("old.example".to_owned());
        let mut field = TextInput::from_state(&address)
            .on_change(move |value| edited.borrow_mut().push(("edit", value.to_owned())))
            .on_submit(move |value| sent.borrow_mut().push(("submit", value.to_owned())));
        field.set_focus(true);
        let paste_and_enter = |field: &mut TextInput, doc: &mut AutoCommit| {
            field.select_all();
            assert!(drive(field, doc, &char_key("v"), mods(true, false)));
            let reply = clipboard.0.lock().unwrap().take().unwrap();
            assert!(drive(field, doc, &named_key(NamedKey::Enter), mods(false, false)));
            Widget::sync(field, doc, &automerge::ROOT);
            assert!(!field.take_submit());
            assert!(events.borrow().is_empty());
            reply
        };
        for denied in [None, Some("\r\n".to_owned())] {
            paste_and_enter(&mut field, &mut document).send(denied).unwrap();
            Widget::sync(&mut field, &document, &automerge::ROOT);
            assert_eq!(field.value(), "old.example");
            assert!(!field.take_submit());
        }
        let late = paste_and_enter(&mut field, &mut document);
        field.window_focus_changed(false);
        field.window_focus_changed(true);
        let _ = late.send(Some("stale.example".into()));
        Widget::sync(&mut field, &document, &automerge::ROOT);
        assert_eq!(field.value(), "old.example");
        let late = paste_and_enter(&mut field, &mut document);
        address.set("changed.example".into());
        late.send(Some("stale.example".into())).unwrap();
        Widget::sync(&mut field, &document, &automerge::ROOT);
        assert_eq!(field.value(), "changed.example");

        let next = paste_and_enter(&mut field, &mut document);
        next.send(Some("next.example".into())).unwrap();
        Widget::sync(&mut field, &document, &automerge::ROOT);
        assert!(field.take_submit());
        Widget::sync(&mut field, &document, &automerge::ROOT);
        assert!(!field.take_submit());
        assert_eq!(field.value(), "next.example");
        assert_eq!(
            &*events.borrow(),
            &[("edit", "next.example".to_owned()), ("submit", "next.example".to_owned())]
        );
        events.borrow_mut().clear();
        let late = paste_and_enter(&mut field, &mut document);
        drive(&mut field, &mut document, &char_key("x"), mods(false, false));
        let _ = late.send(Some("stale.example".into()));
        Widget::sync(&mut field, &document, &automerge::ROOT);
        assert_eq!(field.value(), "x");
        assert!(!field.take_submit());
        assert_eq!(&*events.borrow(), &[("edit", "x".to_owned())]);
    }

}

#[cfg(feature = "broker-transport")]
#[test]
fn shared_personal_words_protect_autocorrection_and_clear_stale_spelling() {
    let _settled = tilo_ui_base::motion::testing::settled();
    if !crate::testing::in_own_process(&crate::testing::test_path(
        module_path!(),
        "shared_personal_words_protect_autocorrection_and_clear_stale_spelling",
    )) {
        return;
    }
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            ::collaboration::local_identity::install_source(None);
        }
    }
    let _guard = tilo_test_env::lock();
    let _restore = Restore;
    ::collaboration::local_identity::install_source(Some(Arc::new(
        ::collaboration::local_identity::FixedIdentity(
            ::collaboration::local_identity::LocalIdentity {
                group_public_key: [1; 32],
                display_name: String::new(),
                avatar_color: [0; 3],
                device_public_key: None,
            },
        ),
    )));
    let source: Arc<dyn settings_store::SettingsSource> = Arc::new(
        settings_store::HostDocument::new(serde_json::Map::new(), |_| Ok(())),
    );
    let mut settings = crate::personal_dictionary::TestSettings::new(source, "so.tilo.notes");
    let field = |text: &str| {
        TextInput::local()
            .with_autocorrect(true)
            .with_spell_language("en_US")
            .with_initial_value(text)
    };
    let mut input = field("teh");
    input.core.set_caret(input.text.len());
    assert!(input.autocorrection_candidate().is_some());
    crate::personal_dictionary::edit(
        0,
        crate::personal_dictionary::Edit::Add(
            crate::personal_dictionary::Word::new("teh", None).unwrap(),
        ),
    )
    .unwrap();
    settings.flush().unwrap();
    input.insert_word_boundary(" ");
    assert_eq!(input.value(), "teh ");
    // An edit is a request the session answers: it refuses an ordinary app's reset, and the
    // words stay as they were.
    crate::personal_dictionary::edit(1, crate::personal_dictionary::Edit::Reset).unwrap();
    assert!(
        settings.flush().is_err(),
        "ordinary apps may add explicit words but cannot reset the dictionary"
    );
    assert!(
        crate::personal_dictionary::snapshot()
            .unwrap()
            .contains("teh", "en"),
        "a refused reset leaves the words alone"
    );
    let mut ordinary = field("adress");
    ordinary.core.set_caret(ordinary.text.len());
    ordinary.insert_word_boundary(" ");
    assert_eq!(
        ordinary.value(),
        "address ",
        "personal words never force ordinary replacements"
    );
    crate::personal_dictionary::edit(
        1,
        crate::personal_dictionary::Edit::Add(
            crate::personal_dictionary::Word::new("Élodie", Some("fr")).unwrap(),
        ),
    )
    .unwrap();
    settings.flush().unwrap();
    let mut french = field("E\u{301}lodie").with_spell_language("fr_FR");
    french.set_focus(true);
    french.refresh_personal_spelling();
    assert!(french.personal_word("E\u{301}lodie"));
    let mut english = field("Élodie");
    english.set_focus(true);
    english.refresh_personal_spelling();
    assert!(!english.personal_word("Élodie"));
    ::collaboration::local_identity::install_source(Some(Arc::new(
        ::collaboration::local_identity::NoLocalIdentity,
    )));
    french.refresh_personal_spelling();
    assert!(!french.personal_word("Élodie"));
    assert!(french.spell_dictionary.as_ref().unwrap().is_empty());
}

tilo_test_env::scenario! {
    /// A burst typed and Enter in the same breath: the field submits every character typed, never
    /// the text as it stood before the last key.
    fn a_field_submits_a_burst_typed_before_enter;

    phase a_burst_then_enter_keeps_every_character;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let submitted = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let sink = std::rc::Rc::clone(&submitted);
        let mut ti =
            TextInput::local().on_submit(move |text| sink.borrow_mut().push(text.to_owned()));
        ti.set_focus(true);
        let mut doc = AutoCommit::new();
        for ch in "Walks walk".chars() {
            let key = char_key(&ch.to_string());
            assert!(
                drive(&mut ti, &mut doc, &key, mods(false, false)),
                "{ch:?} is typed"
            );
        }
        assert!(drive(
            &mut ti,
            &mut doc,
            &named_key(NamedKey::Enter),
            mods(false, false)
        ));
        assert_eq!(
            ti.value(),
            "Walks walk",
            "the field holds every character of the burst"
        );
        assert_eq!(
            submitted.borrow().as_slice(),
            ["Walks walk"],
            "Enter hands on every character typed before it"
        );
    }
}

tilo_test_env::scenario! {
    /// Enter in a plain field runs the `on submit` action it names, and the field's accessibility
    /// default action runs the same submit: one action, run either way.
    fn enter_and_the_default_action_run_one_submit;

    phase enter_and_the_default_action_run_one_submit;
    {
        use tilo_ui_base::component::{Described as _, Event, Fired, Intent};
        let queue: tilo_ui_base::Intents<Fired> = tilo_ui_base::Intents::default();
        let mut field = TextInput::from_props(
            "query",
            TextInputProps {
                submit: Event::View(Intent::new(&queue, "query", "submit")),
                submit_label: Some("New item".to_owned()),
                ..TextInputProps::default()
            },
        );
        field.set_text("Branch mail");
        Widget::set_focus(&mut field, true);
        let mut doc = AutoCommit::new();
        assert!(drive(
            &mut field,
            &mut doc,
            &named_key(NamedKey::Enter),
            mods(false, false)
        ));
        let root = automerge::ROOT;
        assert!(field.perform_semantic_action(
            SUBMIT_TARGET,
            &tilo_ui_base::a11y::Action::Activate,
            &mut tilo_ui_base::widget::Edits::lend(&mut doc),
            &root,
        ));
        let run = queue.take();
        assert_eq!(run.len(), 2, "Enter and the default action each submitted: {run:?}");
        assert_eq!(run[0].value, run[1].value, "one action, run either way");
        assert_eq!(
            run[1].value,
            Some(tilo_ui_base::component::Value::Text("Branch mail".to_owned())),
            "the words it held are the submit's"
        );
    }
}

/// A field's message stands on the field's own text inset, and the line it keeps is reserved:
/// showing, changing or hiding it moves neither the field nor the words in it.
#[test]
fn a_fields_message_stands_on_its_inset_and_moves_nothing() {
    use taffy::TaffyTree;
    use vello::kurbo::Point;

    let theme = Theme::dark();
    let mut bare = TextInput::local().with_placeholder("Password");
    let mut told = TextInput::local()
        .with_placeholder("Password")
        .with_message("That password did not unlock.");
    let quiet = layout_height(&mut bare, &theme, 240.0);
    let spoken = layout_height(&mut told, &theme, 240.0);
    let room = TextInput::message_room(&theme);
    assert!(
        (f64::from(spoken) - f64::from(quiet) - room).abs() < 0.01,
        "the message keeps one caption line under the field: {quiet} against {spoken}, room {room}"
    );

    let place = |input: &mut TextInput| {
        let mut taffy = TaffyTree::<()>::new();
        let mut node_map = std::collections::HashMap::new();
        let node = Widget::build_layout(input, &mut taffy, &theme, &mut node_map);
        tilo_ui_base::widget::solve_test_layout(
            &mut taffy,
            node,
            Some((
                taffy::AvailableSpace::Definite(240.0),
                taffy::AvailableSpace::MaxContent,
            )),
        )
        .expect("the field lays out");
        Widget::apply_layout(input, &taffy, node, Point::ZERO);
    };
    place(&mut told);
    let field = told.rect;

    // What it says, or saying nothing, changes nothing about where the field stands.
    assert!(told.set_message(Some("A hint.".to_owned()), MessageTone::Neutral, None));
    place(&mut told);
    assert_eq!(told.rect, field, "a different message moves nothing");
    assert!(told.set_message(Some(String::new()), MessageTone::Error, None));
    place(&mut told);
    assert_eq!(told.rect, field, "an empty message moves nothing");
    assert!(told.set_message(None, MessageTone::Neutral, None));
    assert!(
        layout_height(&mut told, &theme, 240.0) < spoken,
        "a field that says nothing under it keeps no line"
    );
}

/// A field named by what it is, where its hint says what it searches: a window's search is
/// `Search` to a reader, an agent and a walk, and still shows the words that say its reach.
#[test]
fn a_field_carries_the_name_it_is_given_beside_its_hint() {
    use tilo_ui_base::component::Described as _;
    let field = TextInput::from_props(
        "query",
        TextInputProps {
            placeholder: Some("Search this window".to_owned()),
            name: Some("Search".to_owned()),
            ..TextInputProps::default()
        },
    );
    let node = Widget::accessibility(&field).expect("the field is read");
    assert_eq!(node.name.as_deref(), Some("Search"), "the name it is given");
    // The hint drawn in the empty field is its placeholder, not its description: a reader hears
    // it where it is drawn, and once the field has text the hint is gone for everyone alike.
    assert_eq!(
        node.placeholder.as_deref(),
        Some("Search this window"),
        "the hint keeps the words a person reads"
    );
}
