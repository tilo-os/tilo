//! The way back a list that follows its end offers: to the first unseen row while it stands
//! above the view, else to what is new, as a pill at the foot of the list.

use vello::kurbo::Rect;

use super::{ListKey, VirtualRows};

/// What a press on the pill reaches the list by, as its accessible node names it: the way back is
/// one control wherever it stands, so a reader or an agent holds it across the rows moving.
pub(super) const PILL_TARGET: &str = "jump-pill";

impl VirtualRows {
    #[must_use]
    pub fn following_end(mut self) -> Self {
        self.follow_end = true;
        self.at_end = true;
        self.keep_end();
        self
    }

    #[must_use]
    pub fn unread_from(mut self, item: Option<String>) -> Self {
        self.unread = item;
        self
    }

    pub(super) fn unread_row(&self) -> Option<ListKey> {
        self.key_of_item(self.unread.as_deref()?)
    }

    pub fn set_key_presenting(&mut self, f: impl Fn(&str) -> Option<ListKey> + 'static) {
        *self.names_item.borrow_mut() = Some(Box::new(f));
    }

    pub fn set_unread(&mut self, item: Option<String>) {
        if self.unread == item {
            return;
        }
        let before = self.unread_row();
        self.unread = item;
        // An offscreen marker can add or remove the navigation row.
        self.layout_dirty |= self.follow_end;
        let after = self.unread_row();
        for row in before.into_iter().chain(after) {
            if self.mounted.iter().any(|mounted| mounted.key == row) {
                self.invalidated.insert(row);
            }
        }
        if !self.invalidated.is_empty() {
            self.remount = true;
            self.layout_dirty = true;
        }
    }

    #[must_use]
    pub(super) fn jump(&self) -> Option<crate::widget::jump::Jump> {
        use crate::widget::jump::Jump;
        if !self.follow_end || self.model.is_empty() {
            return None;
        }
        if let Some(key) = self.unread_row() {
            let in_view = self.model.index_of(&key).is_some_and(|index| {
                self.viewport
                    .item_view_top(index)
                    .is_some_and(|top| top + self.viewport.item_height(index).unwrap_or(0.0) > 1.0)
            });
            return (!in_view).then_some(Jump::Unread);
        }
        (!self.at_end && !self.returning).then_some(Jump::Present)
    }

    pub(super) fn jump_to_unread(&mut self) {
        let Some(key) = self.unread_row() else {
            return;
        };
        self.at_end = false;
        tilo_ui_base::motion::note_source(tilo_ui_base::tokens::MotionSource::Pointer);
        self.reveal(&key);
        let landed = self
            .scroll
            .to
            .take_over(tilo_ui_base::motion::frame_now())
            .map_or_else(|| self.scroll_offset(), |to| to.y);
        self.set_scroll_offset(landed);
    }

    pub(super) fn jump_to_present(&mut self) {
        tilo_ui_base::motion::note_source(tilo_ui_base::tokens::MotionSource::Pointer);
        self.scroll.momentum.stop();
        let _ = self.scroll.to.take_over(tilo_ui_base::motion::frame_now());
        self.return_to_end();
        self.layout_dirty = true;
    }

    pub(super) fn return_to_end(&mut self) {
        use tilo_ui_base::motion::{ScrollJump, frame_now};
        use tilo_ui_base::tokens::MotionSource;
        use vello::kurbo::Vec2;

        let from = self.viewport.offset();
        let end = self.viewport.max_offset();
        let height = self.viewport.viewport();
        // Keep nearby context in motion. Do not mount screens of unrelated
        // messages on a long return, even when the list is virtualized.
        self.returning = height > 0.0
            && (self.returning || end - from <= 1.5 * height)
            && self.scroll.to.go_from(
                Vec2::new(0.0, from),
                Vec2::new(0.0, end),
                Vec2::new(self.rect.width(), height),
                self.motion,
                MotionSource::Pointer,
                frame_now(),
            ) == ScrollJump::Glide;
        if !self.returning {
            let _ = self.scroll.to.take_over(frame_now());
            self.set_scroll_offset(end);
            self.at_end = true;
        }
    }

    /// The pill becomes the control the keyboard or a reader is on: Return or Space takes it, as
    /// a press does. `false` while the list offers no way back.
    pub(super) fn focus_pill(&mut self) -> bool {
        if self.pill_rect().is_none() {
            return false;
        }
        self.focused_key = None;
        self.focus_arriving = None;
        self.focused_group = None;
        self.jump_focused = true;
        true
    }

    /// Take the way back the pill offers, as pressing it does.
    pub(super) fn press_pill(&mut self) -> bool {
        if self.jump().is_none() {
            return false;
        }
        self.jump_focused = false;
        self.follow_pill();
        true
    }

    pub(super) fn follow_pill(&mut self) {
        match self.jump() {
            Some(crate::widget::jump::Jump::Unread) => self.jump_to_unread(),
            Some(crate::widget::jump::Jump::Present) => self.jump_to_present(),
            None => {}
        }
    }

    /// An inline editor and its actions share a row. Make room when the
    /// field opens or grows, or the keyboard takes space from the transcript.
    /// Scrolling alone never pulls the reader back to that row.
    pub(super) fn keep_writing_visible(&mut self) -> bool {
        fn typing(widget: &dyn tilo_ui_base::widget::Widget) -> bool {
            if widget.is_focused() && widget.ime_cursor_rect().is_some() {
                return true;
            }
            let mut found = false;
            widget.for_each_child(&mut |child| found = found || typing(child));
            found
        }

        let previous = self.writing.take();
        let Some(row) = self.mounted.iter().find(|row| typing(row.widget.as_ref())) else {
            return false;
        };
        let room = self.viewport.viewport();
        let top = self.row_top(row.index);
        let height = row.widget.get_rect().height();
        self.writing = Some((row.key.clone(), height, room));
        let offset = self.viewport.offset();
        if self.returning || room <= 0.0 || height > room {
            return false;
        }
        if let Some((key, old_height, old_room)) = previous
            && key == row.key
            && ((height <= old_height && room >= old_room)
                || top >= offset + old_room
                || top + old_height <= offset)
        {
            return false;
        }
        let margin = self.gutter.min((room - height) / 2.0);
        let target = offset.max(top + height + margin - room).min(top - margin);
        self.viewport.set_offset(target);
        if (self.viewport.offset() - offset).abs() <= f64::EPSILON {
            return false;
        }
        self.note_scrolled();
        true
    }

    /// Navigation is outside the scrolling rows. Keep the full box for the
    /// scrollbar and the jump target, including the minimum touch area.
    pub(super) fn available_rows(&self) -> Rect {
        let mut area = self.rect;
        if self.follow_end
            && let Some(target) = self.pill_target()
        {
            let top = target.y0 - self.gutter.max(self.bleed) / 2.0;
            // In a very short pane, keep at least one line available.
            if top >= area.y0 + self.pill_height {
                area.y1 = top;
            }
        }
        area
    }

    /// The same clip for drawing, picking and accessibility, without
    /// resolving the unread item again for every row.
    pub(super) fn rows_rect(&self) -> Rect {
        let mut area = self.rect;
        if self.follow_end {
            area.y1 = area.y1.min(area.y0 + self.viewport.viewport());
        }
        area
    }

    /// Where the button stands in the full box, against the trailing edge.
    pub(super) fn pill_rect_for(&self, area: Rect) -> Option<(crate::widget::jump::Jump, Rect)> {
        let jump = self.jump()?;
        let rect = crate::widget::jump::pill_rect(
            area,
            self.gutter.max(self.bleed),
            self.pill_width(jump),
            self.pill_height,
        );
        Some((jump, rect))
    }

    /// The width the pill says `jump` in: the words measured at the face they are drawn in.
    pub(super) fn pill_width(&self, jump: crate::widget::jump::Jump) -> f64 {
        self.pill_widths[jump.slot()]
    }

    pub(super) fn pill_rect(&self) -> Option<Rect> {
        self.pill_rect_for(self.rect).map(|(_, rect)| rect)
    }

    /// Where a press on the pill lands: its face grown to the host's minimum target about its
    /// centre, as every control's target is, so a finger meets the way back however thin its
    /// face is drawn.
    pub(super) fn pill_target(&self) -> Option<Rect> {
        self.pill_rect()
            .map(|rect| self.interaction.minimum_target_rect(rect))
    }

    pub(super) fn jump_face(&self) -> Option<crate::widget::jump::JumpFace> {
        let (jump, rect) = self.pill_rect_for(self.rect)?;
        Some(
            crate::widget::jump::JumpFace::new(jump, rect)
                .hovered(self.jump_hovered)
                .focused(self.jump_focused),
        )
    }

    /// The way back the list offers over its rows, and whether the pill fits its words:
    /// what a layout check reads to see a floating pill shows what it says.
    pub(super) fn pill_layout(&self) -> Option<tilo_ui_base::widget::ListPillLayout> {
        let (jump, rect) = self.pill_rect_for(self.rect)?;
        Some(tilo_ui_base::widget::ListPillLayout {
            needs: tilo_ui_base::num::f32_of_f64(self.pill_width(jump)),
            has: tilo_ui_base::num::f32_of_f64(rect.width()),
        })
    }

    pub(super) fn end_slack(&self) -> f64 {
        if self.follow_end {
            (self.viewport.viewport() - self.viewport.content_extent()).max(0.0)
        } else {
            0.0
        }
    }

    #[must_use]
    pub fn is_at_end(&self) -> bool {
        self.follow_end && self.at_end
    }
}
