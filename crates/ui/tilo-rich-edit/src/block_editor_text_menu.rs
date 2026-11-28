//! The menu a secondary click, a long press or the menu key opens on the words: cut, copy and paste,
//! select all, and the formatting a toolbar applies, each through the command its shortcut or button
//! runs.

use vello::kurbo::Point;
use winit::event::{ElementState, MouseButton, WindowEvent};

use super::{BlockEditor, BlockKind, CursorPlacement, DocumentPosition};
use tilo_ui_base::platform::Shortcut;
use tilo_ui_base::text_selection::word_boundaries;
use tilo_ui_base::{widget::EventCtx, widget::Widget};
use tilo_ui_controls::{
    widget::context_menu::ContextMenu, widget::context_menu::EditingCommand,
    widget::context_menu::MenuItem,
};
use ui::widget::marks::Mark;

const TEXT_MENU_TARGET: &str = "editor.text-menu:";

#[derive(Clone, Debug, PartialEq)]
enum TextMenuAction {
    Clipboard(EditingCommand),
    Mark(Mark),
    List {
        ordered: bool,
    },
    Heading(Option<u8>),
    /// Correct the misspelled word the menu was opened on.
    Spelling {
        start: usize,
        end: usize,
        original: String,
        replacement: String,
    },
    /// Keep the misspelled word as spelled right for this person.
    AddToDictionary(String),
    /// Stop marking the word in this document only.
    IgnoreSpelling(String),
}

/// The text menu and what each of its rows does.
#[derive(Default)]
pub(super) struct TextMenu {
    menu: ContextMenu,
    actions: Vec<Option<TextMenuAction>>,
}

impl TextMenu {
    pub(super) fn is_open(&self) -> bool {
        self.menu.is_open()
    }

    pub(super) fn needs_animation_frame(&self) -> bool {
        self.menu.needs_animation_frame()
    }

    pub(super) fn modal_rect(&self) -> Option<vello::kurbo::Rect> {
        self.menu.modal_capture()
    }
}

impl BlockEditor {
    #[must_use]
    pub fn text_menu(&self) -> Option<&ContextMenu> {
        self.text_menu
            .menu
            .is_open()
            .then_some(&self.text_menu.menu)
    }

    pub fn open_text_menu(&mut self, at: Point) -> bool {
        if self.read_only {
            return false;
        }
        let Some(index) = self
            .blocks
            .iter()
            .position(|block| block.kind.is_editable() && block.line.get_rect().contains(at))
        else {
            return false;
        };
        let byte = self
            .blocks
            .get(index)
            .map_or(0, |block| block.line.inner().byte_at_point(at));
        if !self.selection_holds(DocumentPosition { block: index, byte }) {
            self.clear_document_selection();
            self.focus_block(index, CursorPlacement::Byte(byte));
            if let Some(line) = self.blocks.get_mut(index).map(|block| &mut block.line) {
                let (start, end) = word_boundaries(line.value(), byte);
                if start < end {
                    line.inner_mut().set_selection(start, end);
                }
            }
        }
        self.show_text_menu(at);
        true
    }

    pub(super) fn handle_text_menu_event(
        &mut self,
        event: &WindowEvent,
        ctx: &mut EventCtx<'_>,
    ) -> bool {
        let secondary_press = matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            }
        );
        if self.text_menu.is_open() {
            if !matches!(
                event,
                WindowEvent::CursorMoved { .. }
                    | WindowEvent::MouseInput { .. }
                    | WindowEvent::MouseWheel { .. }
                    | WindowEvent::KeyboardInput { .. }
                    | WindowEvent::Ime(_)
                    | WindowEvent::Touch(_)
            ) {
                return false;
            }
            self.handle_cursor_moved(event, ctx.scale_factor);
            if secondary_press {
                // A secondary press elsewhere opens the menu there instead.
                self.text_menu.menu.close_at_once();
                self.open_text_menu(self.last_mouse_pos);
            } else {
                Widget::handle_event(&mut self.text_menu.menu, event, ctx);
                if let Some(row) = self.text_menu.menu.take_selection() {
                    self.run_text_menu_row(row);
                }
            }
            *ctx.handled = true;
            self.dirty = true;
            return true;
        }
        let menu_key = tilo_ui_controls::widget::context_menu::opens_from_keyboard(
            event,
            ctx.modifiers.state(),
        );
        let opened = if secondary_press {
            self.open_text_menu(self.last_mouse_pos)
        } else if menu_key && self.is_focused {
            self.open_text_menu_at_caret()
        } else {
            false
        };
        if opened {
            *ctx.focus_target = Some(ctx.node_id);
            *ctx.handled = true;
            self.dirty = true;
        }
        opened
    }

    pub(super) fn paint_text_menu(
        &mut self,
        scene: &mut vello::Scene,
        transform: vello::kurbo::Affine,
        text: &mut tilo_ui_base::text_render::TextRenderer,
        theme: &tilo_ui_base::theme::Theme,
    ) {
        if let Some(bounds) = self.popover_bounds.or(self.overlay_viewport) {
            self.text_menu.menu.set_viewport(Some(bounds));
        }
        Widget::draw_overlay(
            &mut self.text_menu.menu,
            &mut tilo_ui_base::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                tilo_ui_base::presence::PresenceCtx::empty().draw_env(),
            ),
        );
    }

    /// The open text menu's node of the accessibility tree: its rows, each
    /// an action an assistive technology runs as a click does. A host that
    /// publishes nodes of its own — an app painting its own chrome, with the
    /// editor embedded under it — adds this where the menu is drawn.
    pub fn text_menu_access_node(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        fn namespace_targets(node: &mut tilo_ui_base::a11y::AccessNode) {
            if let Some(target) = node.action_target.take() {
                node.action_target = Some(format!("{TEXT_MENU_TARGET}{target}"));
            }
            for child in &mut node.children {
                namespace_targets(child);
            }
        }
        if !self.text_menu.is_open() {
            return None;
        }
        let mut menu = Widget::accessibility(&self.text_menu.menu)?;
        namespace_targets(&mut menu);
        menu.semantic_key = Some("editor.text-menu".into());
        menu.bounds = self.text_menu.modal_rect().map(Into::into);
        Some(menu)
    }

    pub(super) fn perform_text_menu_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> Option<bool> {
        let target = target.strip_prefix(TEXT_MENU_TARGET)?;
        let handled = self
            .text_menu
            .menu
            .perform_semantic_action(target, action, state, path);
        if let Some(row) = self.text_menu.menu.take_selection() {
            self.run_text_menu_row(row);
        }
        if handled {
            self.dirty = true;
        }
        Some(handled)
    }

    fn open_text_menu_at_caret(&mut self) -> bool {
        let Some(line) = self
            .focused
            .and_then(|index| self.blocks.get(index))
            .map(|block| &block.line)
        else {
            return false;
        };
        let caret = line.caret_rect(&self.layout_theme, line.cursor_pos());
        self.show_text_menu(Point::new(caret.x0, caret.y1));
        true
    }

    fn selection_holds(&self, at: DocumentPosition) -> bool {
        if let Some(selection) = self.document_selection {
            let (start, end) = selection.ordered();
            return start != end && start <= at && at <= end;
        }
        self.focused == Some(at.block)
            && self
                .blocks
                .get(at.block)
                .and_then(|block| block.line.selection_range())
                .is_some_and(|(start, end)| start < end && start <= at.byte && at.byte <= end)
    }

    fn has_text_selection(&self) -> bool {
        self.document_selection
            .is_some_and(|selection| selection.anchor != selection.cursor)
            || self
                .focused
                .and_then(|index| self.blocks.get(index))
                .and_then(|block| block.line.selection_range())
                .is_some_and(|(start, end)| start < end)
    }

    fn show_text_menu(&mut self, at: Point) {
        let label = |key: &str| tilo_ui_base::i18n::widget_text(key);
        let selected = self.has_text_selection();
        let active = self.active_marks();
        let focused_kind = self
            .focused
            .and_then(|index| self.blocks.get(index))
            .map(|block| block.kind.clone());
        // The rows every text's menu begins with, then what this editor formats. A misspelled
        // word under the menu leads with its corrections and the ways to keep it.
        let spelling = self
            .focused
            .and_then(|index| self.blocks.get_mut(index))
            .and_then(|block| block.line.inner_mut().spelling_menu());
        let mut rows: Vec<(MenuItem, Option<TextMenuAction>)> = Vec::new();
        if let Some(spelling) = spelling {
            let word = spelling.word.clone();
            for replacement in spelling.suggestions {
                rows.push((
                    MenuItem::action(replacement.clone(), || {}),
                    Some(TextMenuAction::Spelling {
                        start: spelling.start,
                        end: spelling.end,
                        original: word.clone(),
                        replacement,
                    }),
                ));
            }
            if spelling.can_add {
                rows.push((
                    MenuItem::action(
                        tilo_ui_base::i18n::widget_format(
                            "text-menu-add-to-dictionary",
                            &[("word", word.clone().into())],
                        ),
                        || {},
                    ),
                    Some(TextMenuAction::AddToDictionary(word.clone())),
                ));
            }
            rows.push((
                MenuItem::action(
                    tilo_ui_base::i18n::widget_text("text-menu-ignore-spelling"),
                    || {},
                ),
                Some(TextMenuAction::IgnoreSpelling(word)),
            ));
            rows.push((MenuItem::separator(), None));
        }
        rows.extend(
            EditingCommand::rows(selected)
                .into_iter()
                .map(|(item, command)| (item, Some(TextMenuAction::Clipboard(command)))),
        );
        rows.push((MenuItem::separator(), None));
        for (key, mark, shortcut) in [
            ("text-menu-bold", Mark::Bold, Some("B")),
            ("text-menu-italic", Mark::Italic, Some("I")),
            ("text-menu-underline", Mark::Underline, Some("U")),
            ("text-menu-strikethrough", Mark::Strikethrough, None),
        ] {
            let on = active.iter().any(|held| held.same_kind(&mark));
            let mut item = MenuItem::action(label(key), || {}).with_checked(on);
            if let Some(letter) = shortcut {
                item = item.with_shortcut(Shortcut::command(letter));
            }
            rows.push((item, Some(TextMenuAction::Mark(mark))));
        }
        rows.push((MenuItem::separator(), None));
        let mut headings: Vec<(Option<u8>, &str)> = BlockEditor::HEADING_LEVELS
            .map(|level| {
                (
                    Some(level),
                    match level {
                        1 => "text-menu-heading-1",
                        2 => "text-menu-heading-2",
                        _ => "text-menu-heading-3",
                    },
                )
            })
            .collect();
        headings.push((None, "text-menu-body-text"));
        for (level, key) in headings {
            let on = match (level, focused_kind.as_ref()) {
                (Some(level), Some(kind)) => *kind == BlockKind::Heading(level),
                (None, Some(kind)) => *kind == BlockKind::Paragraph,
                (_, None) => false,
            };
            let mut item = MenuItem::action(label(key), || {}).with_checked(on);
            if let Some(level) = level {
                item = item.with_shortcut(Shortcut::command(level.to_string()).alt());
            } else {
                item = item.with_shortcut(Shortcut::command("0").alt());
            }
            rows.push((item, Some(TextMenuAction::Heading(level))));
        }
        rows.push((MenuItem::separator(), None));
        for (key, ordered) in [
            ("text-menu-bulleted-list", false),
            ("text-menu-numbered-list", true),
        ] {
            let on = focused_kind.as_ref().is_some_and(|kind| {
                if ordered {
                    matches!(kind, BlockKind::Numbered { .. })
                } else {
                    matches!(kind, BlockKind::Bullet { .. })
                }
            });
            rows.push((
                MenuItem::action(label(key), || {}).with_checked(on),
                Some(TextMenuAction::List { ordered }),
            ));
        }
        let (items, actions): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        self.text_menu.menu.set_items(items);
        self.text_menu.actions = actions;
        #[allow(
            clippy::cast_possible_truncation,
            reason = "pointer coordinates are bounded on-screen positions, never near f32's range"
        )]
        self.text_menu.menu.open_at([at.x as f32, at.y as f32]);
    }

    fn run_text_menu_row(&mut self, row: usize) {
        let Some(action) = self.text_menu.actions.get(row).cloned().flatten() else {
            return;
        };
        match action {
            TextMenuAction::Clipboard(command) => {
                self.clipboard_command(command.id());
            }
            TextMenuAction::Mark(mark) => {
                self.toggle_mark(mark);
            }
            TextMenuAction::List { ordered } => {
                self.toggle_list(ordered);
            }
            TextMenuAction::Heading(level) => {
                self.set_heading(level);
            }
            TextMenuAction::Spelling {
                start,
                end,
                original,
                replacement,
            } => {
                let replaced = self
                    .focused
                    .and_then(|index| self.blocks.get_mut(index))
                    .is_some_and(|block| {
                        block
                            .line
                            .inner_mut()
                            .replace_spelling(start, end, &original, &replacement)
                    });
                if replaced {
                    self.edit_pending = true;
                    self.commit_pending = true;
                }
            }
            TextMenuAction::AddToDictionary(word) => {
                if let Some(line) = self
                    .focused
                    .and_then(|index| self.blocks.get_mut(index))
                    .map(|block| &mut block.line)
                {
                    line.inner_mut().add_word_to_dictionary(&word);
                }
            }
            TextMenuAction::IgnoreSpelling(word) => {
                let ignored = self
                    .focused
                    .and_then(|index| self.blocks.get_mut(index))
                    .is_some_and(|block| {
                        block.line.inner_mut().ignore_word_in_field(&word);
                        true
                    });
                if ignored {
                    self.edit_pending = true;
                }
            }
        }
        self.dirty = true;
    }
}
