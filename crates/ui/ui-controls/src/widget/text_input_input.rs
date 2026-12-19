//! A text field's input: pointer, keyboard, IME and clipboard, and the
//! field chrome its pointer state draws.

#[allow(
    clippy::wildcard_imports,
    reason = "the field's input reads the field module's own types and its chrome"
)]
use super::*;

impl TextInput {
    fn quiet_entry(&self, theme: &Theme) -> bool {
        (self.entry || !self.begin_event.is_none())
            && self.placeholder_icon.is_some()
            && self.shows_placeholder()
            && !self.multiline
            && !self.invalid
            && !self.read_only
            && !theme.colors_are_forced()
            && !theme.tokens.colors.palette.high_contrast
    }

    // Only a hovered quick entry needs a transition. The insertion point
    // and keyboard focus ring must be ready on the very first frame.
    pub(super) fn follow_entry_hover(&mut self, theme: &Theme, now: Instant) {
        if !self.is_hovered && self.entry_hover.is_none() {
            return;
        }
        if self.is_focused
            || self.effectively_disabled()
            || theme.reduce_motion
            || !self.quiet_entry(theme)
        {
            self.entry_hover = None;
            return;
        }
        let mark = self.entry_hover.get_or_insert_with(Box::default);
        if mark.is_on() != self.is_hovered {
            mark.set(
                self.is_hovered,
                theme.motion(),
                tilo_ui_base::tokens::MotionSource::Pointer,
                now,
            );
        }
        if !self.is_hovered && !mark.is_moving(now) {
            self.entry_hover = None;
        }
    }

    pub fn draw_field_chrome(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        shape: &RoundedRect,
    ) {
        let shown = crate::widget::shown::interaction(crate::widget::Interaction {
            hovered: self.is_hovered,
            pressed: false,
            focused: self.is_focused,
            disabled: self.effectively_disabled(),
        });
        // Fade only the field surface. The placeholder stays legible and
        // stationary throughout, including when the pointer turns back.
        let alpha = if !shown.disabled && !shown.focused && self.quiet_entry(theme) {
            self.entry_hover.as_ref().map_or_else(
                || if shown.hovered { 1.0 } else { 0.0 },
                |mark| mark.level(tilo_ui_base::motion::frame_now()),
            )
        } else {
            1.0
        };
        if alpha <= 0.0 {
            return;
        }
        if alpha < 1.0 {
            scene.push_layer(
                vello::peniko::Fill::NonZero,
                BlendMode::default(),
                alpha,
                transform,
                shape,
            );
        }
        paint_field_chrome(
            scene,
            transform,
            theme,
            shape,
            FieldState {
                hovered: shown.hovered || alpha < 1.0,
                focused: shown.focused,
                invalid: self.invalid,
                disabled: shown.disabled,
                read_only: self.read_only,
            },
        );
        if alpha < 1.0 {
            scene.pop_layer();
        }
    }

    pub fn handle_cursor_moved(
        &mut self,
        position: winit::dpi::PhysicalPosition<f64>,
        scale_factor: f64,
        handled: &mut bool,
    ) {
        let logical_pos = Point::new(position.x / scale_factor, position.y / scale_factor);
        self.update_pointer_position(logical_pos);
        let over_accessory = self
            .accessory_rect()
            .is_some_and(|rect| rect.contains(logical_pos));
        if let Some(accessory) = self.accessory.as_mut() {
            accessory.hovered = over_accessory;
        }

        if !self.is_dragging {
            return;
        }
        *handled = true;
        let raw_position = self.resolve_position(logical_pos);
        let raw = raw_position.byte;
        let (anchor_lo, anchor_hi) = self.drag_anchor_span;
        // Selection always *contains* the original span clicked.
        let (new_anchor, new_cursor) = match self.drag_unit {
            DragUnit::Char => (anchor_lo, raw),
            DragUnit::Word => {
                let (w_start, w_end) = word_boundaries(&self.text, raw);
                extend_span_drag(anchor_lo, anchor_hi, raw, w_start, w_end)
            }
            DragUnit::Line => {
                let (line_start, line_end) = line_boundaries(&self.text, raw);
                extend_span_drag(anchor_lo, anchor_hi, raw, line_start, line_end)
            }
        };
        let affinity = if self.drag_unit == DragUnit::Char {
            raw_position.affinity
        } else {
            TextAffinity::Before
        };
        let cursor = TextPosition::with_affinity(new_cursor, affinity);
        if (self.core.anchor(), self.core.caret_position()) != (new_anchor, cursor) {
            self.core.set_selection_position(new_anchor, cursor);
            *handled = true;
        }
    }

    pub fn handle_right_click(
        &mut self,
        focus_target: &mut Option<NodeId>,
        node_id: NodeId,
        handled: &mut bool,
    ) {
        if !self.is_focused {
            *focus_target = Some(node_id);
        }
        #[allow(
            clippy::cast_possible_truncation,
            reason = "pointer coordinates are bounded on-screen positions, never near f32's range"
        )]
        let pos = [self.last_mouse_pos.x as f32, self.last_mouse_pos.y as f32];
        self.open_context_menu(pos);
        *handled = true;
    }

    fn click_place_caret(&mut self, pos: usize, affinity: TextAffinity, modifiers: Modifiers) {
        let extend = modifiers.state().shift_key();
        self.core
            .place_position(TextPosition::with_affinity(pos, affinity), extend);
        let anchor = self.core.anchor();
        self.drag_unit = DragUnit::Char;
        self.drag_anchor_span = (anchor, anchor);
        self.is_dragging = true;
    }

    fn click_select_word(&mut self, pos: usize) {
        self.core.select_word(&self.text, pos);
        self.drag_unit = DragUnit::Word;
        self.drag_anchor_span = (self.core.anchor(), self.core.caret());
        self.is_dragging = true;
        self.publish_primary_selection();
    }

    fn click_select_line(&mut self, pos: usize) {
        self.core.select_line(&self.text, pos);
        self.drag_unit = DragUnit::Line;
        self.drag_anchor_span = (self.core.anchor(), self.core.caret());
        self.is_dragging = true;
        self.publish_primary_selection();
    }

    pub fn handle_left_press(
        &mut self,
        modifiers: Modifiers,
        focus_target: &mut Option<NodeId>,
        node_id: NodeId,
        handled: &mut bool,
    ) {
        if !self.is_focused {
            *focus_target = Some(node_id);
            // The site is a summary. A position in it is never a byte offset in the URL.
            if self.resting_site().is_some() {
                *handled = true;
                return;
            }
        }

        let intent = self
            .drag_select
            .press(self.last_mouse_pos, modifiers.state().shift_key());
        let position = self.resolve_position(self.last_mouse_pos);
        let pos = position.byte;
        match intent.granularity {
            Granularity::Char => self.click_place_caret(pos, position.affinity, modifiers),
            Granularity::Word => self.click_select_word(pos),
            Granularity::Line if self.multiline => self.click_select_line(pos),
            Granularity::Line => self.click_select_line(pos),
        }
        *handled = true;
    }

    pub fn end_drag(&mut self) {
        self.is_dragging = false;
        self.drag_select.release();
        self.publish_primary_selection();
        if self.read_only && !self.has_selection() {
            let byte = self.resolve_position(self.last_mouse_pos).byte;
            if let Some(target) = self.link_at(byte) {
                tilo_ui_base::platform::os_open(&target);
            }
        }
        self.report_selection();
    }

    pub fn handle_left_click(
        &mut self,
        element_state: ElementState,
        modifiers: Modifiers,
        focus_target: &mut Option<NodeId>,
        node_id: NodeId,
        handled: &mut bool,
    ) {
        match element_state {
            ElementState::Pressed if self.is_hovered && self.press_accessory() => {
                *handled = true;
            }
            ElementState::Pressed if self.is_hovered => {
                self.handle_left_press(modifiers, focus_target, node_id, handled);
            }
            ElementState::Released if self.is_dragging => {
                self.end_drag();
                *handled = true;
            }
            _ => {}
        }
    }

    /// Linux primary selection is intentionally available only for ordinary
    /// text. A password must never leave its protected widget merely because
    /// the user dragged across its bullets; middle click may still paste a
    /// primary selection *into* a secret field, matching GTK password inputs.
    pub fn publish_primary_selection(&self) {
        if let Some(selected) = self.shareable_selection() {
            clipboard_copy_primary(selected);
        }
    }

    /// The selection as it may leave the field — for the clipboard, the
    /// primary selection or a host's text action. Never a secret's.
    pub fn shareable_selection(&self) -> Option<&str> {
        (!self.holds_secret())
            .then(|| self.selected_str())
            .flatten()
    }

    pub fn handle_middle_click(
        &mut self,
        focus_target: &mut Option<NodeId>,
        node_id: NodeId,
        handled: &mut bool,
    ) {
        let primary = clipboard_paste_primary();
        self.handle_middle_click_with_primary(primary.as_deref(), focus_target, node_id, handled);
    }

    pub fn handle_middle_click_with_primary(
        &mut self,
        primary: Option<&str>,
        focus_target: &mut Option<NodeId>,
        node_id: NodeId,
        handled: &mut bool,
    ) {
        if !self.is_focused {
            *focus_target = Some(node_id);
        }
        let position = self.resolve_position(self.last_mouse_pos);
        self.core.set_caret_position(position);
        self.goal_x = None;
        if let Some(paste) = primary {
            let cleaned = self.clean_pasted_text(paste);
            if !cleaned.is_empty() {
                self.insert_str(&cleaned);
            }
        }
        *handled = true;
    }

    fn visual_step(&self, forward: bool) -> Option<TextPosition> {
        if (self.multiline && !self.multiline_shaped) || self.masked() {
            return None;
        }
        let layout = self.single_layout.as_ref()?;
        let target =
            self.layout_to_text_position(layout.visual_motion_position(
                self.text_to_layout_position(self.caret_position()),
                forward,
            ));
        Some(TextPosition::with_affinity(
            target.byte.min(self.text.len()),
            target.affinity,
        ))
    }

    fn handle_arrow(&mut self, forward: bool, shift: bool, ctrl: bool, handled: &mut bool) {
        let motion = match (forward, ctrl) {
            (false, false) => Motion::Left,
            (true, false) => Motion::Right,
            (false, true) => Motion::WordLeft,
            (true, true) => Motion::WordRight,
        };
        match (!ctrl).then(|| self.visual_step(forward)).flatten() {
            Some(target) => self.core.motion_to(motion, target, shift),
            None => self.core.motion(&self.text, motion, shift),
        }
        self.goal_x = None;
        *handled = true;
    }

    fn handle_home(&mut self, shift: bool, ctrl: bool, handled: &mut bool) {
        let target = if ctrl {
            0
        } else if self.multiline_shaped
            && let Some(layout) = &self.single_layout
        {
            let (home, _) = layout.visual_line_edges(self.text_to_layout_byte(self.core.caret()));
            self.layout_to_text_byte(home)
        } else if self.multiline && !self.lines.is_empty() {
            let (i, _) = self.locate_ml(self.core.caret());
            self.lines.get(i).map_or(0, |r| r.start)
        } else {
            0
        };
        self.set_cursor(target, shift);
        *handled = true;
    }

    fn handle_end(&mut self, shift: bool, ctrl: bool, handled: &mut bool) {
        let target = if ctrl {
            self.text.len()
        } else if self.multiline_shaped
            && let Some(layout) = &self.single_layout
        {
            let (_, end) = layout.visual_line_edges(self.text_to_layout_byte(self.core.caret()));
            self.layout_to_text_byte(end)
        } else if self.multiline && !self.lines.is_empty() {
            let (i, _) = self.locate_ml(self.core.caret());
            self.lines.get(i).map_or(self.text.len(), |r| r.end)
        } else {
            self.text.len()
        };
        self.set_cursor(target, shift);
        *handled = true;
    }

    fn handle_enter_key(&mut self, shift: bool, handled: &mut bool) {
        let correction = (self.enter_submits || self.multiline)
            .then(|| self.autocorrect_previous_word())
            .flatten();
        if self.enter_submits && shift && !self.multiline {
            // Shift+Enter asks for what Enter steps past: the match before the one it stands on.
            if let Some(callback) = self.on_shift_submit.as_mut() {
                let text = self.text.clone();
                callback(&text);
            }
            *handled = true;
            return;
        }
        if self.enter_submits && !shift {
            if let Some(correction) = correction {
                self.apply_autocorrection(correction);
            }
            self.fire_submit();
            *handled = true;
        } else if self.multiline {
            self.insert_str("\n");
            if let Some(correction) = correction {
                self.apply_autocorrection(correction);
            }
            *handled = true;
        }
    }

    /// Only reached when `self.tab_spaces.is_some()` — otherwise the host keeps Tab for focus traversal.
    fn handle_tab_key(&mut self, shift: bool, handled: &mut bool) {
        let width = self.tab_spaces.unwrap_or(0);
        if shift {
            self.outdent(width);
        } else if width == 0 {
            self.insert_str("\t");
        } else {
            let spaces = " ".repeat(width);
            self.insert_str(&spaces);
        }
        *handled = true;
    }

    pub fn handle_backspace_key(&mut self, ctrl: bool, handled: &mut bool) {
        if !ctrl && self.undo_last_autocorrection(true) {
            *handled = true;
            return;
        }
        self.last_autocorrection = None;
        let edit = self.core.delete_backward(&self.text, ctrl);
        self.apply_edit(&edit);
        *handled = true;
    }

    fn handle_delete_key(&mut self, ctrl: bool, handled: &mut bool) {
        let edit = self.core.delete_forward(&self.text, ctrl);
        self.apply_edit(&edit);
        *handled = true;
    }

    fn handle_ctrl_shortcut(&mut self, c: &str, handled: &mut bool) {
        let lc = c.to_lowercase();
        match lc.as_str() {
            "a" => {
                self.do_select_all();
                *handled = true;
            }
            "c" => {
                self.do_copy();
                *handled = true;
            }
            "x" => {
                self.do_cut();
                *handled = true;
            }
            "v" => {
                self.do_paste();
                *handled = true;
            }
            _ => {}
        }
    }

    pub fn handle_keyboard_input(
        &mut self,
        logical_key: &Key,
        text: Option<&str>,
        element_state: ElementState,
        modifiers: Modifiers,
        handled: &mut bool,
    ) {
        if element_state != ElementState::Pressed {
            return;
        }
        if !self.is_focused {
            return;
        }
        let shift = modifiers.state().shift_key();
        let ctrl = modifiers.state().control_key() || modifiers.state().super_key();
        if self.read_only && !Self::read_only_key(logical_key, ctrl) {
            return;
        }

        // A fast paste followed by Enter is one ordered interaction. Keep
        // that Enter with the reply so moving away cancels both together.
        if let Some(paste) = self.pending_paste.as_mut() {
            if matches!(logical_key, Key::Named(NamedKey::Enter))
                && self.enter_submits
                && !shift
                && !self.completion.is_open()
                && !self.core.has_preedit()
            {
                paste.submit = true;
                *handled = true;
                return;
            }
            self.pending_paste = None;
        }

        // Find, while a find's field has the keyboard: the search asks for its next step rather
        // than the field typing the control character.
        if ctrl
            && !modifiers.state().alt_key()
            && let Key::Character(text) = logical_key
            && text.eq_ignore_ascii_case("f")
            && let Some(callback) = self.on_find_chord.as_mut()
        {
            callback();
            *handled = true;
            return;
        }

        // An open candidate list owns its keys before editing does: the
        // caret stays put while Up and Down arm a row, and Enter or Tab
        // accepts it instead of submitting or leaving the field.
        if !ctrl && !modifiers.state().alt_key() && !self.is_composing() {
            match self.completion.handle_key(logical_key) {
                CompletionKey::Handled => {
                    *handled = true;
                    return;
                }
                CompletionKey::Accept(pick) => {
                    *handled = true;
                    self.accept_completion(pick);
                    return;
                }
                CompletionKey::Pass => {}
            }
        }

        match logical_key {
            Key::Named(NamedKey::ArrowLeft) => self.handle_arrow(false, shift, ctrl, handled),
            Key::Named(NamedKey::ArrowRight) => self.handle_arrow(true, shift, ctrl, handled),
            Key::Named(NamedKey::ArrowUp) if self.multiline => {
                self.move_vertical(false, shift);
                *handled = true;
            }
            Key::Named(NamedKey::ArrowDown) if self.multiline => {
                self.move_vertical(true, shift);
                *handled = true;
            }
            Key::Named(NamedKey::Home) => self.handle_home(shift, ctrl, handled),
            Key::Named(NamedKey::End) => self.handle_end(shift, ctrl, handled),
            Key::Named(NamedKey::Enter) => self.handle_enter_key(shift, handled),
            Key::Named(NamedKey::Escape) if self.cancel() => {
                *handled = true;
            }
            Key::Named(NamedKey::Escape) if self.entry && !self.text.is_empty() => {
                self.set_text("");
                *handled = true;
            }
            Key::Named(NamedKey::Tab) if self.tab_spaces.is_some() => {
                self.handle_tab_key(shift, handled);
            }
            Key::Named(NamedKey::Backspace) => {
                self.handle_backspace_key(ctrl, handled);
            }
            Key::Named(NamedKey::Delete) => self.handle_delete_key(ctrl, handled),
            Key::Named(NamedKey::Space) => {
                self.insert_word_boundary(" ");
                *handled = true;
            }
            Key::Character(c) if ctrl => {
                self.handle_ctrl_shortcut(c.as_str(), handled);
            }
            _ => {
                if let Some(t) = text
                    && !t.chars().all(char::is_control)
                {
                    if t.chars().next().is_some_and(is_autocorrect_boundary) {
                        self.insert_word_boundary(t);
                    } else {
                        self.insert_str(t);
                    }
                    *handled = true;
                }
            }
        }
    }

    fn read_only_key(key: &Key, ctrl: bool) -> bool {
        match key {
            Key::Named(
                NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::Home
                | NamedKey::End,
            ) => true,
            Key::Character(c) if ctrl => matches!(c.to_lowercase().as_str(), "a" | "c"),
            _ => false,
        }
    }

    pub fn handle_ime_commit(&mut self, t: &str, handled: &mut bool) {
        if self.read_only {
            return;
        }
        if !self.is_focused {
            return;
        }
        let trailing_boundary = t
            .char_indices()
            .next_back()
            .filter(|&(_, boundary)| is_autocorrect_boundary(boundary));
        if self.multiline && t.contains('\n') && t.chars().all(|c| c == '\n' || !c.is_control()) {
            let edit = self.core.commit(t);
            self.apply_insert(&edit);
            *handled = true;
        } else if t.chars().all(char::is_control) {
            self.core.clear_preedit();
        } else if let Some((boundary_at, boundary)) = trailing_boundary {
            self.core.clear_preedit();
            if let Some(prefix) = t.get(..boundary_at)
                && !prefix.is_empty()
            {
                self.insert_str(prefix);
            }
            let mut encoded = [0; 4];
            self.insert_word_boundary(boundary.encode_utf8(&mut encoded));
            *handled = true;
        } else {
            let edit = self.core.commit(t);
            self.apply_insert(&edit);
            *handled = true;
        }
    }

    pub fn handle_ime_preedit(
        &mut self,
        t: &str,
        cursor: Option<(usize, usize)>,
        handled: &mut bool,
    ) {
        if self.read_only {
            return;
        }
        if !self.is_focused {
            return;
        }
        self.core.set_preedit(t, cursor);
        *handled = true;
    }
}
