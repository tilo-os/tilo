//! Cut, copy and paste carry formatting: the editor's copy offers HTML with the words, its paste reads
//! what Writer, Notes, Mail, a browser or an office suite copied, and Ctrl+Shift+V pastes the words
//! alone.

use super::*;
use automerge::ROOT;
use tilo_ui_controls::testing::Dispatch;
use ui::widget::marks::{Mark, MarkSpan};
use winit::keyboard::ModifiersState;

fn chord(editor: &mut BlockEditor, doc: &mut AutoCommit, modifiers: ModifiersState, key: &str) {
    let event = tilo_ui_base::synthetic_input::key_event(
        Key::Character(key.into()),
        None,
        ElementState::Pressed,
    );
    let handled = Dispatch::new()
        .modifiers(modifiers)
        .doc(doc)
        .send(
            editor,
            &tilo_ui_base::synthetic_input::keyboard_input(event),
        )
        .handled;
    assert!(handled, "the editor takes {modifiers:?}+{key}");
    editor.sync(doc, &ROOT);
}

fn para(text: &str, marks: Vec<MarkSpan>) -> BlockContent {
    let mut block = BlockContent::paragraph("", text);
    block.marks = marks;
    block
}

fn editing(blocks: &[BlockContent]) -> BlockEditor {
    let mut editor = BlockEditor::new();
    editor.present_blocks(blocks);
    editor.set_focus(true);
    editor
}

fn contents(editor: &BlockEditor) -> Vec<(BlockKind, String, Vec<MarkSpan>)> {
    editor
        .blocks()
        .iter()
        .map(|block| {
            let content = block.content();
            (content.kind, content.text, content.marks)
        })
        .collect()
}

fn at(block: usize, byte: usize) -> DocumentPosition {
    DocumentPosition { block, byte }
}

tilo_test_env::scenario! {
    /// Copy, paste and the text menu.
    /// Each phase was a test of its own and builds its own fixture.
    fn the_text_menu_copies_and_pastes_formatting;

    phase copy_and_paste_carry_formatting;
    {
        fn ctrl_c_offers_the_selection_as_html_and_as_words() {
            let (services, recorder) = tilo_process_services::process::ProcessServices::recording();
            let _host = tilo_process_services::process::enter(&services);
            let mut editor = editing(&[
                BlockContent::paragraph("", "Plan").with_kind(BlockKind::Heading(1)),
                para("make it bold", vec![MarkSpan::new(8..12, Mark::Bold)]),
                BlockContent::paragraph("", "item").with_kind(BlockKind::Bullet { indent: 0 }),
            ]);
            editor.select_document_range(at(0, 0), at(2, 4));
            let mut doc = AutoCommit::new();
            chord(&mut editor, &mut doc, ModifiersState::CONTROL, "c");
            let html = recorder.rich_copies();
            assert_eq!(html.len(), 1, "one copy: {html:?}");
            assert!(html[0].contains("<h1>Plan</h1>"), "{}", html[0]);
            assert!(html[0].contains("<strong>bold</strong>"), "{}", html[0]);
            assert!(html[0].contains("<li>item</li>"), "{}", html[0]);
            let words = recorder.copies();
            assert_eq!(
                words.last().map(|(_, text)| text.as_str()),
                Some("Plan\nmake it bold\nitem")
            );
            assert_eq!(editor.blocks().len(), 3, "a copy changes nothing");
        }

        fn ctrl_v_brings_in_headings_lists_and_marks() {
            let (services, _recorder) = tilo_process_services::process::ProcessServices::recording();
            let _host = tilo_process_services::process::enter(&services);
            assert!(tilo_ui_base::clipboard_copy_rich_accepted(
                "<h2>Agenda</h2><p>Be <b>brief</b></p><ol><li>one</li></ol>",
                "Agenda\nBe brief\none",
            ));
            let mut editor = editing(&[BlockContent::paragraph("", "")]);
            editor.focus_block(0, CursorPlacement::End);
            let mut doc = AutoCommit::new();
            chord(&mut editor, &mut doc, ModifiersState::CONTROL, "v");
            assert_eq!(
                contents(&editor),
                [
                    (BlockKind::Heading(2), "Agenda".into(), vec![]),
                    (
                        BlockKind::Paragraph,
                        "Be brief".into(),
                        vec![MarkSpan::new(3..8, Mark::Bold)]
                    ),
                    (BlockKind::Numbered { indent: 0 }, "one".into(), vec![]),
                ]
            );
        }

        fn a_paste_inside_words_joins_them_at_both_ends() {
            let (services, _recorder) = tilo_process_services::process::ProcessServices::recording();
            let _host = tilo_process_services::process::enter(&services);
            assert!(tilo_ui_base::clipboard_copy_rich_accepted("<i>very</i> ", "very "));
            let mut editor = editing(&[BlockContent::paragraph("", "a good day")]);
            editor.focus_block(0, CursorPlacement::Byte(2));
            let mut doc = AutoCommit::new();
            chord(&mut editor, &mut doc, ModifiersState::CONTROL, "v");
            assert_eq!(
                contents(&editor),
                [(
                    BlockKind::Paragraph,
                    "a very good day".into(),
                    vec![MarkSpan::new(2..6, Mark::Italic)]
                )]
            );
        }

        fn ctrl_shift_v_pastes_the_words_alone() {
            let (services, _recorder) = tilo_process_services::process::ProcessServices::recording();
            let _host = tilo_process_services::process::enter(&services);
            assert!(tilo_ui_base::clipboard_copy_rich_accepted(
                "<h1><b>Loud</b></h1>",
                "Loud"
            ));
            let mut editor = editing(&[BlockContent::paragraph("", "")]);
            editor.focus_block(0, CursorPlacement::End);
            let mut doc = AutoCommit::new();
            chord(
                &mut editor,
                &mut doc,
                ModifiersState::CONTROL | ModifiersState::SHIFT,
                "v",
            );
            assert_eq!(
                contents(&editor),
                [(BlockKind::Paragraph, "Loud".into(), vec![])]
            );
        }

        fn code_takes_the_words_not_the_formatting() {
            let (services, _recorder) = tilo_process_services::process::ProcessServices::recording();
            let _host = tilo_process_services::process::enter(&services);
            assert!(tilo_ui_base::clipboard_copy_rich_accepted(
                "<h1>x = <b>1</b></h1>",
                "x = 1"
            ));
            let mut editor = editing(&[
                BlockContent::paragraph("", "").with_kind(BlockKind::CodeBlock { lang: None })
            ]);
            editor.focus_block(0, CursorPlacement::End);
            let mut doc = AutoCommit::new();
            chord(&mut editor, &mut doc, ModifiersState::CONTROL, "v");
            assert_eq!(
                contents(&editor),
                [(BlockKind::CodeBlock { lang: None }, "x = 1".into(), vec![])]
            );
        }

        fn plain_words_still_paste_as_words() {
            let (services, _recorder) = tilo_process_services::process::ProcessServices::recording();
            let _host = tilo_process_services::process::enter(&services);
            tilo_ui_base::clipboard_copy("<b>not html</b>");
            let mut editor = editing(&[BlockContent::paragraph("", "")]);
            editor.focus_block(0, CursorPlacement::End);
            let mut doc = AutoCommit::new();
            chord(&mut editor, &mut doc, ModifiersState::CONTROL, "v");
            assert_eq!(
                contents(&editor),
                [(BlockKind::Paragraph, "<b>not html</b>".into(), vec![])]
            );
        }

        fn a_cut_copies_formatting_then_removes_the_words() {
            let (services, recorder) = tilo_process_services::process::ProcessServices::recording();
            let _host = tilo_process_services::process::enter(&services);
            let mut editor = editing(&[para("keep cut", vec![MarkSpan::new(5..8, Mark::Italic)])]);
            editor.select_document_range(at(0, 4), at(0, 8));
            let mut doc = AutoCommit::new();
            chord(&mut editor, &mut doc, ModifiersState::CONTROL, "x");
            assert!(
                recorder
                    .rich_copies()
                    .last()
                    .is_some_and(|html| html.contains("<em>cut</em>"))
            );
            assert_eq!(
                contents(&editor),
                [(BlockKind::Paragraph, "keep".into(), vec![])]
            );
        }

        fn the_copy_round_trips_into_another_editor() {
            let (services, _recorder) = tilo_process_services::process::ProcessServices::recording();
            let _host = tilo_process_services::process::enter(&services);
            let source = [
                BlockContent::paragraph("", "done").with_kind(BlockKind::Checklist {
                    indent: 0,
                    done: true,
                }),
                para(
                    "see site",
                    vec![MarkSpan::new(
                        4..8,
                        Mark::ExternalLink("https://tilo.so".into()),
                    )],
                ),
                BlockContent::paragraph("", "said").with_kind(BlockKind::Quote),
            ];
            let mut writer = editing(&source);
            writer.select_document_range(at(0, 0), at(2, 4));
            let mut doc = AutoCommit::new();
            chord(&mut writer, &mut doc, ModifiersState::CONTROL, "c");
            let mut notes = editing(&[BlockContent::paragraph("", "")]);
            notes.focus_block(0, CursorPlacement::End);
            let mut doc = AutoCommit::new();
            chord(&mut notes, &mut doc, ModifiersState::CONTROL, "v");
            assert_eq!(contents(&notes), contents(&writer));
        }

        ctrl_c_offers_the_selection_as_html_and_as_words();
        ctrl_v_brings_in_headings_lists_and_marks();
        a_paste_inside_words_joins_them_at_both_ends();
        ctrl_shift_v_pastes_the_words_alone();
        code_takes_the_words_not_the_formatting();
        plain_words_still_paste_as_words();
        a_cut_copies_formatting_then_removes_the_words();
        the_copy_round_trips_into_another_editor();
    }

    phase the_text_menu_is_accessible;
    {
        fn find<'a>(
            node: &'a tilo_ui_base::a11y::AccessNode,
            key: &str,
        ) -> Option<&'a tilo_ui_base::a11y::AccessNode> {
            if node.semantic_key.as_deref() == Some(key) {
                return Some(node);
            }
            node.children.iter().find_map(|child| find(child, key))
        }
        let (services, recorder) = tilo_process_services::process::ProcessServices::recording();
        let _host = tilo_process_services::process::enter(&services);
        let mut editor = editing(&[para("copy me", vec![MarkSpan::new(0..4, Mark::Bold)])]);
        editor.blocks[0]
            .line
            .apply_layout_external(Rect::new(0.0, 0.0, 300.0, 24.0));
        editor.select_document_range(at(0, 0), at(0, 7));
        assert!(editor.open_text_menu(Point::new(10.0, 12.0)));
        let tree = Widget::accessibility(&editor).expect("the editor is in the tree");
        let menu = find(&tree, "editor.text-menu").expect("the open menu is in the tree");
        assert_eq!(menu.role, tilo_ui_base::a11y::Role::Menu);
        let row = |name: &str| {
            menu.children
                .iter()
                .find(|node| node.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("the menu offers {name}: {:?}", menu.children))
        };
        let _ = row("Paste without formatting");
        // Every row the menu draws is one a reader, a walk and an agent find, the last two
        // among them: a row below the menu's first viewport is still a row of the menu.
        for name in [
            "Cut",
            "Copy",
            "Paste",
            "Paste without formatting",
            "Select all",
            "Bold",
            "Italic",
            "Underline",
            "Strikethrough",
            "Heading 1",
            "Heading 2",
            "Heading 3",
            "Body text",
            "Bulleted list",
            "Numbered list",
        ] {
            let node = row(name);
            let bounds = node.bounds.unwrap_or_else(|| panic!("{name} stands nowhere"));
            assert!(
                bounds.x1 > bounds.x0 && bounds.y1 > bounds.y0,
                "{name} is drawn: {bounds:?}"
            );
        }
        let copy = row("Copy")
            .action_target
            .clone()
            .expect("a row is actionable");
        let mut doc = AutoCommit::new();
        assert!(editor.perform_semantic_action(
            &copy,
            &tilo_ui_base::a11y::Action::Activate,
            &mut tilo_ui_base::widget::Edits::lend(&mut doc),
            &ROOT,
        ));
        assert!(
            recorder
                .rich_copies()
                .last()
                .is_some_and(|html| html.contains("<strong>copy</strong>")),
            "activating Copy copies, formatted: {:?}",
            recorder.rich_copies()
        );
        assert!(editor.text_menu().is_none(), "a chosen row closes the menu");
    }
}

trait WithKind {
    fn with_kind(self, kind: BlockKind) -> Self;
}

impl WithKind for BlockContent {
    fn with_kind(mut self, kind: BlockKind) -> Self {
        self.kind = kind;
        self
    }
}

/// The editor's text menu ends in "Send to…", and a click on it opens the
/// send-to box in the menu's place: the editor routes every event to its open
/// menu, so the box is the menu's to show and to hear.
#[test]
fn a_click_on_send_to_opens_the_box_in_the_text_menus_place() {
    let _settled = tilo_ui_base::motion::testing::settled();
    tilo_ui_controls::shared_selection::set_send_host_available(true);
    let mut editor = editing(&[para("plan for friday", Vec::new())]);
    editor.blocks[0]
        .line
        .apply_layout_external(Rect::new(0.0, 0.0, 300.0, 24.0));
    tilo_ui_controls::widget::context_menu::note_input(
        &tilo_ui_base::synthetic_input::mouse_input(ElementState::Pressed, MouseButton::Right),
    );
    assert!(editor.open_text_menu(Point::new(10.0, 12.0)));
    let menu = editor.text_menu().expect("the menu is open");
    let send = menu.items().len() - 1;
    assert_eq!(
        menu.items()[send].label(),
        Some(tilo_ui_base::i18n::widget_text("menu-send").as_str())
    );
    let row = menu
        .item_rect(send)
        .expect("the send row is drawn")
        .center();
    let mut doc = AutoCommit::new();
    for event in [
        tilo_ui_base::synthetic_input::cursor_moved(row.x, row.y),
        tilo_ui_base::synthetic_input::mouse_input(ElementState::Pressed, MouseButton::Left),
        tilo_ui_base::synthetic_input::mouse_input(ElementState::Released, MouseButton::Left),
    ] {
        Dispatch::new().doc(&mut doc).send(&mut editor, &event);
    }
    tilo_ui_controls::shared_selection::set_send_host_available(false);
    let menu = editor.text_menu().expect("the box stands");
    let box_ = menu.send_to();
    assert!(box_.is_open(), "the box opened, typing");
    assert_eq!(
        Widget::modal_capture(menu),
        Some(box_.rect()),
        "the menu went as for any row, and the box took its place"
    );
}
