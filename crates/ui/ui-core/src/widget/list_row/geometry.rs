//! Where a row puts what it holds: the height it asks for and the rect of every column —
//! leading, text, meta and trailing — so a retained row and the immediate [`ListRowFace`]
//! agree.

use vello::kurbo::{Point, Rect};

use super::{ListRowFace, RowGeometry, RowLeading, RowMetrics, RowValue};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::{text_render::TextRenderer, text_render::TextStyle};
use tilo_ui_controls::widget::BadgeFace;

/// Where a row led by a mark — a glyph or a face — starts its text, past the left edge of
/// its rect: the content edge, the mark's slot and the gap to the text.
#[must_use]
pub fn mark_text_inset(theme: &Theme) -> f64 {
    let m = RowMetrics::new(theme);
    m.bleed + m.icon + m.column_gap
}

impl ListRowFace<'_> {
    /// Whether the row says anything under its title: a secondary line, or facts
    /// where a secondary line would.
    pub(super) fn has_secondary_line(&self) -> bool {
        self.secondary.is_some() || !self.facts.is_empty()
    }

    pub(super) fn extra_lines(&self) -> u8 {
        let secondary = if self.has_secondary_line() {
            self.secondary_lines
        } else {
            0
        };
        secondary
            + u8::from(self.note.is_some() && !self.note_under)
            + u8::from(self.subtitle.is_some())
            + u8::from(self.change.is_some_and(|change| !change.said.is_empty()))
            + (self.title_lines - 1)
    }

    pub(super) fn title_style(&self, m: &RowMetrics) -> TextStyle {
        let style = if self.emphasized {
            m.title_strong.clone()
        } else if self.card {
            m.title
                .clone()
                .with_weight(tilo_ui_base::text_render::TextWeight::Medium)
        } else {
            m.title.clone()
        };
        match self.title_family {
            Some(family) => style.with_family(family.clone()),
            None => style,
        }
    }

    /// The text block's height: the title lines, the subtitle and the
    /// secondary lines.
    /// Where the status dot's centre stands: on the title's line, as a
    /// presence dot beside a name; beside a check or chevron it centres with
    /// them, so the trailing column stands on one line.
    pub(super) fn dot_cy(geo: &RowGeometry, row: Rect, extra: bool, title_cy: f64) -> f64 {
        let accessory = geo.disclosure.is_some() || geo.check.is_some();
        if extra && !accessory {
            title_cy
        } else {
            row.center().y
        }
    }

    pub(super) fn text_block(&self, text: &mut TextRenderer, m: &RowMetrics) -> f64 {
        let title = RowMetrics::line(text, &self.title_style(m)) * f64::from(self.title_lines);
        let subtitle = if self.subtitle.is_some() {
            RowMetrics::line(text, &m.subtitle)
        } else {
            0.0
        };
        let secondary = if self.has_secondary_line() {
            f64::from(self.secondary_lines) * RowMetrics::line(text, &m.secondary)
        } else {
            0.0
        };
        let note = if self.note.is_some() && !self.note_under {
            RowMetrics::line(text, &m.secondary)
        } else {
            0.0
        };
        let said = if self.change.is_some_and(|change| !change.said.is_empty()) {
            RowMetrics::line(text, &m.secondary)
        } else {
            0.0
        };
        title + subtitle + secondary + note + said
    }

    pub(super) fn leading_extent(
        &self,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> (f64, f64) {
        let extra = self.extra_lines() > 0;
        let avatar = RowMetrics::avatar(theme, extra);
        let own = match self.leading {
            None if self.nested || self.leading_empty => (m.icon, m.icon),
            None if self.glyph_column => (m.icon, m.icon),
            None => (0.0, 0.0),
            Some(RowLeading::Icon(_)) if self.tile => {
                let side = RowMetrics::avatar(theme, true);
                (side, side)
            }
            Some(
                RowLeading::Icon(_)
                | RowLeading::Series(_)
                | RowLeading::Swatch(_)
                | RowLeading::Signal(_),
            ) => (m.icon, m.icon),
            // A face holds one size down a column, whether its row runs to a second line or not:
            // the names after the faces then start at one edge, and a person's face is the same
            // whether the row beside it says one thing or three.
            Some(RowLeading::Face(_) | RowLeading::Avatar(_)) => {
                let face = RowMetrics::avatar(theme, true);
                (face, face)
            }
            Some(RowLeading::Checkbox { icon, .. }) => match icon {
                Some(_) => (2.0 * m.icon + m.column_gap, m.icon),
                None if self.glyph_column => (2.0 * m.icon + m.column_gap, m.icon),
                None => (m.icon, m.icon),
            },
            Some(RowLeading::Thumbnail(_) | RowLeading::Paint(_)) => (avatar, avatar),
            // Size a cover by its short edge, just as a landscape preview is
            // sized by its height. Keep the same spine width down the list
            // when only some items have a byline.
            Some(RowLeading::Media(_, aspect @ super::MediaAspect::Portrait)) => {
                let width = RowMetrics::avatar(theme, true);
                (width, (width / aspect.ratio()).ceil())
            }
            Some(RowLeading::Media(_, aspect)) => ((avatar * aspect.ratio()).ceil(), avatar),
            Some(RowLeading::Badge(badge)) => {
                let width = super::badge_column_width(text, theme, &[badge]);
                (width, m.icon)
            }
        };
        // The column the list shares across a run of rows holds every title on one edge, whichever
        // mark or face leads each row: a row with nothing in the leading column keeps it empty, so
        // its title starts where the titled rows' do.
        if self.leading.is_none() && self.leading_column.is_none() {
            return own;
        }
        (own.0.max(self.leading_column.unwrap_or(0.0)), own.1)
    }

    /// The width the row's leading column takes, as it lays it out: what a list shares across its
    /// rows so every title starts at one edge, whichever mark or face leads each row.
    pub(crate) fn leading_width(&self, text: &mut TextRenderer, theme: &Theme) -> f64 {
        let m = self.metrics(theme);
        self.leading_extent(&m, text, theme).0
    }

    /// The row's height at this text scale.
    pub fn height(&self, text: &mut TextRenderer, theme: &Theme) -> f64 {
        let m = self.metrics(theme);
        if self.card {
            return self.card_height(text, &m, theme);
        }
        let (_, leading_h) = self.leading_extent(&m, text, theme);
        let fact_avatar = self.fact_avatar(theme).unwrap_or(0.0);
        let value = match self.value {
            Some((value, RowValue::Title)) => {
                f64::from(text.measure_style(value, None, &m.value_title).1)
            }
            _ => 0.0,
        };
        let big_leading = fact_avatar > 0.0
            || (self.tile && matches!(self.leading, Some(RowLeading::Icon(_))))
            || matches!(
                self.leading,
                Some(
                    RowLeading::Avatar(_)
                        | RowLeading::Face(_)
                        | RowLeading::Thumbnail(_)
                        | RowLeading::Media(..),
                )
            );
        let held = self
            .text_block(text, &m)
            .max(leading_h)
            .max(value)
            .max(fact_avatar)
            .max(
                self.author_extent(&m, text, theme)
                    .map_or(0.0, |(_, height)| height),
            );
        if let Some(height) = self.row_height {
            // An outline can carry more than two lines, or use larger type.
            // Keep space around the text when it outgrows the compact row.
            let (floor, padded) = if self.outline && self.extra_lines() > 0 {
                (
                    f64::from(crate::widget::TREE_ROW_DOUBLE_HEIGHT),
                    held + 2.0 * f64::from(theme.tokens.spacing.rhythm.tight),
                )
            } else {
                (height, held)
            };
            return padded.max(floor).max(self.min_target).ceil();
        }
        // A dense row is as tall as its own line and inset, never the list's row height.
        let min = if self.dense {
            self.min_target
        } else {
            RowMetrics::min_height_for(theme, self.extra_lines() > 0, big_leading)
                .max(m.min_height)
                .max(self.min_target)
        };
        (held + 2.0 * m.pad_y).max(min).ceil()
    }

    fn card_height(&self, text: &mut TextRenderer, m: &RowMetrics, theme: &Theme) -> f64 {
        (self.card_content_height(m, text, theme) + 2.0 * m.pad_y)
            .max(self.min_target)
            .ceil()
    }

    fn has_other_facts(&self) -> bool {
        self.meta.is_some()
            || !self.meta_spans.is_empty()
            || self.avatar.is_some()
            || self.author.is_some()
            || self.count.is_some()
            || self.marks.iter().flatten().next().is_some()
    }

    fn has_facts(&self) -> bool {
        self.value.is_some() || self.has_other_facts()
    }

    fn facts_height(&self, text: &mut TextRenderer, m: &RowMetrics, theme: &Theme) -> f64 {
        if !self.has_facts() {
            return 0.0;
        }
        let value = self.value.map_or(0.0, |(value, size)| {
            let style = match size {
                RowValue::Body => &m.value_body,
                RowValue::Title => &m.value_title,
            };
            f64::from(text.measure_style(value, None, style).1)
        });
        let count = self
            .count_label()
            .map_or(0.0, |_| f64::from(BadgeFace::height(theme)));
        RowMetrics::line(text, &m.meta)
            .max(self.fact_avatar(theme).unwrap_or(0.0))
            .max(
                self.author_extent(m, text, theme)
                    .map_or(0.0, |(_, height)| height),
            )
            .max(count)
            .max(m.mark)
            .max(value)
    }

    /// Keep the start of the title outside the check's touch target. In an
    /// indented row the target can grow into the gutter on both sides. At
    /// the leading edge the whole target has to fit inside the row.
    fn after_leading(&self, row: Rect, leading: Rect, m: &RowMetrics) -> f64 {
        if leading.width() <= 0.0 {
            return leading.x0;
        }
        let start = leading.x1 + m.column_gap;
        // Icon-sized marks share the adjacent check's title inset, but
        // only the checkbox itself gets a separate touch target.
        if self.check_target > 0.0
            && (matches!(
                self.leading,
                Some(
                    RowLeading::Icon(_)
                        | RowLeading::Series(_)
                        | RowLeading::Swatch(_)
                        | RowLeading::Signal(_)
                )
            ) || self.leading_empty)
        {
            return start.max(self.check_space(row, leading, m, None).x1);
        }
        self.check_hit(row, leading, m)
            .map_or(start, |hit| start.max(hit.x1))
    }

    /// Measure and paint the same lines, including the extension of a file.
    pub(super) fn wrap_label(
        &self,
        text: &mut TextRenderer,
        style: &TextStyle,
        width: f32,
        limit: usize,
    ) -> Vec<String> {
        let title = self.shown_title();
        if self.file_name {
            text.clamp_path(&title, width, limit, style)
        } else {
            text.clamp_to_lines(&title, style, width, limit)
        }
    }

    /// How many lines the title wraps to in a card `width` wide, up to [`CARD_TITLE_LINES`]:
    /// and whether a lone reference fits beside the complete title.
    pub(super) fn measure_card_title(
        &self,
        width: f64,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> (u8, bool) {
        let m = RowMetrics::card(theme);
        let left = m.bleed;
        let (lead_w, _) = self.leading_extent(&m, text, theme);
        let text_x = self.after_leading(
            Rect::new(0.0, 0.0, width, 0.0),
            Rect::new(left, 0.0, left + lead_w, 0.0),
            &m,
        );
        let spare = (width - m.bleed - text_x).max(0.0);
        let style = self.title_style(&m);
        // Never shorten the title to pull a reference up from the facts row.
        if matches!(self.value, Some((_, RowValue::Body)))
            && !self.has_other_facts()
            && self.actions.is_empty()
            && self.tags.is_empty()
            && self.prefix.is_none()
            && !self.shown_title().contains('\n')
            && f64::from(text.measure_style(&self.shown_title(), None, &style).0)
                + m.column_gap
                + self.value_width(&m, text)
                <= spare
        {
            return (1, true);
        }
        let lines = self.wrap_label(
            text,
            &style,
            tilo_ui_base::num::f32_of_f64(spare),
            usize::from(super::CARD_TITLE_LINES),
        );
        let lines = u8::try_from(lines.len()).unwrap_or(1);
        (lines.clamp(1, super::CARD_TITLE_LINES), false)
    }

    pub(super) fn shows_actions(&self) -> bool {
        !self.actions.is_empty()
            && !self.interaction.disabled
            && (self.interaction.hovered || self.interaction.focused || self.reveal_actions)
    }

    pub(super) fn value_width(&self, m: &RowMetrics, text: &mut TextRenderer) -> f64 {
        self.value.map_or(0.0, |(value, size)| {
            let style = match size {
                RowValue::Body => &m.value_body,
                RowValue::Title => &m.value_title,
            };
            f64::from(text.measure_style(value, None, style).0)
        })
    }

    pub(super) fn count_label(&self) -> Option<String> {
        self.count.map(|count| count.to_string())
    }

    /// The side of the avatar in the facts column, where the row shows one: the inline
    /// size, as a fact's line is.
    pub(super) fn fact_avatar(&self, theme: &Theme) -> Option<f64> {
        (self.avatar.is_some() || self.author.is_some()).then(|| RowMetrics::avatar(theme, false))
    }

    /// The author cell's natural width and height, when the row shows who made it: the
    /// person's face and name, and the writer's chip after them
    /// ([`ListRow::author_cell`]).
    pub(super) fn author_extent(
        &self,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> Option<(f64, f64)> {
        let author = self.author?;
        let face = RowMetrics::avatar(theme, false);
        let name = f64::from(text.measure_style(author.person, None, &m.author).0);
        let chip = author.writer.map_or(0.0, |writer| {
            tilo_ui_controls::widget::ChipFace::intrinsic_width(
                writer.label,
                tilo_ui_controls::widget::ChipLead::Agent(
                    theme.tokens.colors.presence.hue(writer.hue),
                ),
                false,
                text,
                theme,
            )
        });
        let mut width = face + m.column_gap + name;
        let mut height = face;
        if chip > 0.0 {
            width += m.tag_gap + chip;
            height = height.max(tilo_ui_controls::widget::ChipFace::height(theme));
        }
        Some((width, height))
    }

    /// The width of the marks' run, the gaps between them included.
    pub(super) fn marks_width(&self, m: &RowMetrics) -> f64 {
        #[allow(
            clippy::cast_precision_loss,
            reason = "the marks of a row are at most MAX_MARKS"
        )]
        let n = self.marks.iter().flatten().count() as f64;
        n * m.mark + (n - 1.0).max(0.0) * m.tag_gap
    }

    /// How far inside the row's edge its trailing slot ends: its own marks
    /// after it, or the width its list keeps there if that is wider.
    pub(super) fn after_trailing(&self, m: &RowMetrics) -> f64 {
        self.marks_after_trailing(m).max(self.trailing_after)
    }

    /// The width of the columns [`Self::geometry`] lays out after the
    /// trailing slot (a disclosure chevron, a check, a status dot), each
    /// with its gap.
    pub(super) fn marks_after_trailing(&self, m: &RowMetrics) -> f64 {
        let mut width = 0.0;
        if self.disclosure {
            width += m.icon + m.column_gap;
        }
        if self.checked.is_some() {
            width += m.icon + m.column_gap;
        }
        if self.status.is_some() {
            width += m.dot + m.column_gap;
        }
        width
    }

    /// Lay the columns out in `rect`, the row's outer rect.
    pub(super) fn geometry(
        &self,
        rect: Rect,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> RowGeometry {
        if self.card {
            return self.card_geometry(rect, m, text, theme);
        }
        let left = rect.x0 + m.bleed + self.chevron_column + f64::from(self.depth) * m.nest;
        let mut right = rect.x1 - m.bleed;
        let cy = rect.center().y;
        let mut geo = RowGeometry::default();
        let (lead_w, lead_h) = self.leading_extent(m, text, theme);
        geo.leading = Rect::new(left, cy - lead_h / 2.0, left + lead_w, cy + lead_h / 2.0);
        geo.text_x = self.after_leading(rect, geo.leading, m);
        if self.disclosure {
            geo.disclosure = Some(Rect::new(
                right - m.icon,
                cy - m.icon / 2.0,
                right,
                cy + m.icon / 2.0,
            ));
            right -= m.icon + m.column_gap;
        }
        if self.checked.is_some() {
            geo.check = Some(Rect::new(
                right - m.icon,
                cy - m.icon / 2.0,
                right,
                cy + m.icon / 2.0,
            ));
            right -= m.icon + m.column_gap;
        }
        if self.status.is_some() {
            geo.dot_x = Some(right - m.dot / 2.0);
            right -= m.dot + m.column_gap;
        }
        if let Some(width) = self.trailing_width
            && width > 0.0
        {
            right = right.min(rect.x1 - m.bleed - self.after_trailing(m));
            geo.trailing = Some(Rect::new(right - width, rect.y0, right, rect.y1));
            right -= width + m.column_gap;
        }
        let content_right = right;
        if self.value.is_some() || self.value_digits > 0 {
            // The value keeps the row's trailing edge, and the title keeps a
            // column: a value wider than what is left of the row elides in
            // place instead of running under the name or out of the row. What
            // stands between the value and the name — the marks, the count and
            // the author's face, each with its gap — is part of what it leaves.
            geo.value_right = right;
            let mut facts = 0.0;
            let actions = self.shows_actions();
            let marks = self.marks_width(m);
            if !actions && marks > 0.0 {
                facts += marks + m.column_gap;
            }
            if !actions && let Some(label) = self.count_label() {
                facts += BadgeFace::intrinsic_width(&label, text, theme) + m.column_gap;
            }
            if !actions && self.author.is_some() {
                facts += RowMetrics::avatar(theme, false) + m.column_gap;
            }
            let room =
                (right - geo.text_x - f64::from(theme.tokens.metrics.row_title_min_width) - facts)
                    .max(0.0);
            // The column depends on typography alone. Scrolling a new
            // row into a virtual list must never move the other columns.
            let minimum = if self.value_digits > 0 {
                f64::from(self.value_digits)
                    * f64::from(text.measure_style("0", None, &m.value_body).0)
            } else {
                0.0
            };
            let width = self.value_width(m, text).max(minimum).min(room);
            geo.value_left = right - width;
            if width > 0.0 {
                right -= width + m.column_gap;
            }
        }
        let facts_right = right;
        let actions = self.shows_actions().then(|| {
            let n = self.actions.len() as f64;
            n * m.action + (n - 1.0).max(0.0) * m.action_gap
        });
        if let Some(width) = actions {
            geo.meta_right = facts_right;
            geo.meta_left = facts_right;
            geo.text_right = facts_right - width - m.column_gap;
            geo.title_right = geo.text_right;
            geo.second_right = geo.text_right;
            return geo;
        }
        let marks = self.marks_width(m);
        if marks > 0.0 {
            geo.marks_right = Some(right);
            right -= marks + m.column_gap;
        }
        if let Some(label) = self.count_label() {
            let pill = BadgeFace::intrinsic_width(&label, text, theme);
            geo.count_right = Some(right);
            right -= pill + m.column_gap;
        }
        if self.author.is_some() {
            // Who made it, as one cell: the person's face and name, the writer's chip
            // after them. It takes the place of the face and the meta, which would
            // otherwise say only the writer's name.
            if let Some((natural, height)) = self.author_extent(m, text, theme) {
                let cap = ((right - left).max(0.0)) / 2.0;
                let width = natural.min(cap);
                geo.author = Some(Rect::new(
                    right - width,
                    cy - height / 2.0,
                    right,
                    cy + height / 2.0,
                ));
                if width > 0.0 {
                    right -= width + m.column_gap;
                }
            }
            geo.meta_right = right;
            geo.meta_left = right;
        } else {
            if let Some(side) = self.fact_avatar(theme) {
                geo.avatar = Some(Rect::new(
                    right - side,
                    cy - side / 2.0,
                    right,
                    cy + side / 2.0,
                ));
                right -= side + m.column_gap;
            }
            geo.meta_right = right;
            let meta_w = self.meta_width(m, text, ((right - left).max(0.0)) / 2.0);
            geo.meta_left = right - meta_w;
            if meta_w > 0.0 {
                right -= meta_w + m.column_gap;
            }
        }
        geo.title_right = right;
        // Timestamps sit on the first baseline. A preview starts below
        // the entire title, even when it wraps. Never borrow control space.
        let under_facts = ((self.subtitle.is_some() && self.title_lines == 1)
            || (self.multiline_preview
                && self.secondary.is_some()
                && self.meta.is_some()
                && !matches!(self.leading, Some(RowLeading::Checkbox { .. }))))
            && self.avatar.is_none()
            && self.author.is_none();
        geo.text_right = right;
        geo.second_right = if under_facts { facts_right } else { right };
        // A checklist often has enough height for two lines even in a fixed
        // virtual slot. Keep the checkbox target stable when the title needs
        // the width occupied by its date, flags and reference.
        if matches!(self.leading, Some(RowLeading::Checkbox { .. }))
            && self.extra_lines() == self.title_lines - 1
            && self.actions.is_empty()
            && self.author.is_none()
            && self.note.is_none()
            && self.value_digits == 0
            && self.has_facts()
        {
            self.stack_checklist_facts(&mut geo, content_right, rect, m, text, theme);
        }
        geo.change = self.said_face(rect, &geo, m, text, theme);
        geo
    }

    fn stack_checklist_facts(
        &self,
        geo: &mut RowGeometry,
        right: f64,
        rect: Rect,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) {
        let title = self.shown_title();
        let style = self.title_style(m);
        let width = text.measure_style(&title, None, &style).0;
        // Match the web checklist breakpoint. Keep dates aligned under the
        // title across a narrow list even when a short name leaves room beside
        // it. A lone reference can stay at the end of the title line.
        let dated = self.meta.is_some() || !self.meta_spans.is_empty();
        if !(dated && rect.width() < 500.0) && width <= self.title_width(geo, text, theme, m) {
            return;
        }
        // A measured second line may only be needed because the facts
        // share the first. Spend it on the facts if the title fits above.
        let full = RowGeometry {
            title_right: right,
            ..*geo
        };
        let block = if self.title_lines > 1
            && !title.contains('\n')
            && width <= self.title_width(&full, text, theme, m)
        {
            RowMetrics::line(text, &style)
        } else {
            self.text_block(text, m)
        };
        let facts = self.facts_height(text, m, theme);
        let spare = rect.height() - block - facts;
        if spare >= f64::from(theme.tokens.spacing.rhythm.tight) {
            geo.stacked_top = Some(rect.y0 + spare / 2.0);
            geo.facts_cy = rect.y1 - (spare + facts) / 2.0;
            geo.title_right = right;
            geo.text_right = right;
            geo.second_right = right;
            self.place_facts(geo, right, m, text, theme);
        }
    }

    fn said_face(
        &self,
        rect: Rect,
        geo: &RowGeometry,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> Option<Rect> {
        self.change.filter(|change| !change.said.is_empty())?;
        let title_style = self.title_style(m);
        let title_line = RowMetrics::line(text, &title_style);
        let secondary_line = RowMetrics::line(text, &m.secondary);
        let reserved = usize::from(self.title_lines);
        let spare = self.title_width(geo, text, theme, m);
        let drawn = self
            .wrap_label(text, &title_style, spare, reserved)
            .len()
            .clamp(1, reserved);
        let unused = reserved - drawn;
        let block = self.text_block(text, m) - title_line * tilo_ui_base::num::f64_of_usize(unused);
        let text_top = if self.card {
            self.card_content_top(rect, m, text, theme)
        } else {
            rect.center().y - block / 2.0
        };
        let mut top = text_top + title_line * tilo_ui_base::num::f64_of_usize(drawn);
        if self.subtitle.is_some() {
            top += RowMetrics::line(text, &m.subtitle);
        }
        if self.has_secondary_line() {
            top += secondary_line * f64::from(self.secondary_lines);
        }
        let cy = top + secondary_line / 2.0;
        Some(Rect::new(
            geo.text_x,
            cy - m.icon / 2.0,
            geo.text_x + m.icon,
            cy + m.icon / 2.0,
        ))
    }

    /// Where a card's content starts: under its own padding, and centred in the card where
    /// the row's minimum height (the target a finger needs) leaves it taller than the
    /// content it holds, so a grown card carries no dead space under its text.
    pub(super) fn card_content_top(
        &self,
        rect: Rect,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> f64 {
        let held = self.card_content_height(m, text, theme);
        rect.y0 + m.pad_y + ((rect.height() - 2.0 * m.pad_y - held) / 2.0).max(0.0)
    }

    fn card_content_height(&self, m: &RowMetrics, text: &mut TextRenderer, theme: &Theme) -> f64 {
        let facts = self.facts_height(text, m, theme);
        let gap = if facts > 0.0 {
            f64::from(theme.tokens.spacing.rhythm.tight)
        } else {
            0.0
        };
        let (_, lead_h) = self.leading_extent(m, text, theme);
        let block = self.text_block(text, m);
        if self.inline_card_value {
            block.max(lead_h).max(facts)
        } else {
            (block + gap + facts).max(lead_h)
        }
    }

    fn card_geometry(
        &self,
        rect: Rect,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> RowGeometry {
        let left = rect.x0 + m.bleed;
        let right = (rect.x1 - m.bleed).max(left);
        let (lead_w, lead_h) = self.leading_extent(m, text, theme);
        let title_line = RowMetrics::line(text, &self.title_style(m));
        let top = self.card_content_top(rect, m, text, theme);
        let first_cy = top + title_line / 2.0;
        let leading = Rect::new(
            left,
            first_cy - lead_h / 2.0,
            left + lead_w,
            first_cy + lead_h / 2.0,
        );
        let mut geo = RowGeometry {
            leading,
            text_x: self.after_leading(rect, leading, m),
            ..RowGeometry::default()
        };
        geo.text_right = right;
        geo.title_right = right;
        geo.second_right = right;
        let block = self.text_block(text, m);
        let facts = self.facts_height(text, m, theme);
        if facts <= 0.0 {
            return geo;
        }
        if self.inline_card_value {
            geo.facts_cy = first_cy;
            self.place_facts(&mut geo, right, m, text, theme);
            geo.title_right = (geo.value_left - m.column_gap).max(geo.text_x);
            return geo;
        }
        if self.shows_actions() {
            geo.meta_right = right;
            geo.meta_left = right;
            geo.facts_cy = top + block + f64::from(theme.tokens.spacing.rhythm.tight) + facts / 2.0;
            return geo;
        }
        let gap = f64::from(theme.tokens.spacing.rhythm.tight);
        let mut cy = top + block + gap + facts / 2.0;
        cy = cy
            .min(rect.y1 - m.pad_y - facts / 2.0)
            .max(rect.y0 + m.pad_y + facts / 2.0);
        geo.facts_cy = cy;
        self.place_facts(&mut geo, right, m, text, theme);
        geo
    }

    fn place_facts(
        &self,
        geo: &mut RowGeometry,
        right: f64,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) {
        let cy = geo.facts_cy;
        // The facts that stand: only those the card has, in the row's order, a single spacing
        // token apart. An absent fact takes up nothing, so the run never leaves a hole.
        let avatar = self.fact_avatar(theme);
        let count = self
            .count_label()
            .map(|label| BadgeFace::intrinsic_width(&label, text, theme));
        let marks = self.marks_width(m);
        let tail = avatar.unwrap_or(0.0) + count.unwrap_or(0.0) + marks;
        let tail_items =
            usize::from(avatar.is_some()) + usize::from(count.is_some()) + usize::from(marks > 0.0);
        let has_meta = self.meta.is_some() || !self.meta_spans.is_empty();
        let items = tail_items + usize::from(has_meta);
        #[allow(
            clippy::cast_precision_loss,
            reason = "a card shows at most a dozen facts"
        )]
        let gaps = items.saturating_sub(1) as f64 * m.tag_gap;
        // Reserve the end value before fitting a date. Long translated
        // dates and progress labels must never paint over one another.
        let room = (right - geo.text_x - tail - gaps).max(0.0);
        let gap = if items > 0 && self.value.is_some() {
            m.tag_gap
        } else {
            0.0
        };
        let value = self.value_width(m, text).min((room - gap).max(0.0));
        geo.value_right = right;
        geo.value_left = right - value;
        geo.meta_left = geo.text_x;
        geo.meta_right = geo.text_x;
        let meta = self
            .meta_width(m, text, (room - gap - value).max(0.0))
            .min(room - value);
        let mut x = geo.text_x;
        let mut gap = 0.0;
        if meta > 0.0 {
            geo.meta_left = x;
            geo.meta_right = x + meta;
            x += meta;
            gap = m.tag_gap;
        }
        if let Some(side) = avatar {
            let at = x + gap;
            geo.avatar = Some(Rect::new(at, cy - side / 2.0, at + side, cy + side / 2.0));
            x = at + side;
            gap = m.tag_gap;
        }
        if let Some(width) = count {
            let at = x + gap;
            geo.count_right = Some(at + width);
            x = at + width;
            gap = m.tag_gap;
        }
        if marks > 0.0 {
            geo.marks_right = Some(x + gap + marks);
        }
    }

    /// The meta's painted width, capped at `cap`.
    pub(super) fn meta_width(&self, m: &RowMetrics, text: &mut TextRenderer, cap: f64) -> f64 {
        if !self.meta_spans.is_empty() {
            let gap = m.tag_gap;
            let width: f64 = self
                .meta_spans
                .iter()
                .map(|(span, _)| f64::from(text.measure_style(span, None, &m.meta).0))
                .sum::<f64>()
                + gap * (self.meta_spans.len() as f64 - 1.0).max(0.0);
            return width.min(cap);
        }
        self.meta.map_or(0.0, |meta| {
            let shown =
                text.elide_to_width_style(meta, tilo_ui_base::num::f32_of_f64(cap), &m.meta);
            f64::from(text.measure_style(&shown, None, &m.meta).0)
        })
    }

    /// Where each hover action sits in `rect`, in order. Empty unless the
    /// row is hovered, focused or revealing its actions.
    pub fn action_rects(&self, rect: Rect, theme: &Theme) -> Vec<Rect> {
        tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            self.action_rects_with(rect, &self.metrics(theme), text, theme)
        })
    }

    pub(super) fn action_rects_with(
        &self,
        rect: Rect,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> Vec<Rect> {
        if !self.shows_actions() {
            return Vec::new();
        }
        self.action_slots_with(rect, m, text, theme)
    }

    /// Where each of the row's actions stands in `rect`, in order, whether or not the row
    /// shows them: assistive technology reaches an action without hovering the row, so its
    /// node says where it is.
    pub(super) fn action_slots_with(
        &self,
        rect: Rect,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> Vec<Rect> {
        if self.actions.is_empty() || self.interaction.disabled {
            return Vec::new();
        }
        let geo = self.geometry(rect, m, text, theme);
        let mut right = geo.meta_right;
        let cy = if self.card {
            geo.facts_cy
        } else {
            rect.center().y
        };
        let mut rects: Vec<Rect> = self
            .actions
            .iter()
            .rev()
            .map(|_| {
                let r = Rect::new(
                    right - m.action,
                    cy - m.action / 2.0,
                    right,
                    cy + m.action / 2.0,
                );
                right -= m.action + m.action_gap;
                r
            })
            .collect();
        rects.reverse();
        rects
    }

    /// The slot [`Self::trailing_width`] reserved in `rect`, as tall as the row; centre the
    /// control in it.
    pub fn trailing_rect(
        &self,
        rect: Rect,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> Option<Rect> {
        self.geometry(rect, &self.metrics(theme), text, theme)
            .trailing
    }

    /// The leading column's rect in `rect`: the checkbox's hit target, or
    /// the badge a tooltip explains.
    pub fn leading_rect(&self, rect: Rect, text: &mut TextRenderer, theme: &Theme) -> Rect {
        let m = self.metrics(theme);
        let geo = self.geometry(rect, &m, text, theme);
        self.check_hit(rect, geo.leading, &m).unwrap_or(geo.leading)
    }

    fn check_hit(&self, rect: Rect, leading: Rect, m: &RowMetrics) -> Option<Rect> {
        let Some(RowLeading::Checkbox { icon, .. }) = self.leading else {
            return None;
        };
        Some(self.check_space(rect, leading, m, icon))
    }

    fn check_space(
        &self,
        rect: Rect,
        leading: Rect,
        m: &RowMetrics,
        icon: Option<tilo_ui_base::icons::Icon>,
    ) -> Rect {
        // A glyph after the check belongs to the row. Otherwise use the
        // space up to the title, then allow for the minimum touch target.
        let end = if icon.is_some() {
            leading.x0 + m.icon
        } else {
            leading.x1 + m.column_gap
        };
        let hit = Rect::new(leading.x0 - m.bleed, rect.y0, end, rect.y1);
        self.reach_target(hit, checkbox_box(leading, icon, m), rect)
    }

    /// `hit` grown about `boxed` to the smallest target a pointer needs, kept inside `row` by
    /// moving it, never by shrinking it: a press at the row's edge still reaches all of it. A row
    /// smaller than the target (a band measured for another pointer, a dense row) gives the
    /// target all the same, centred on the row: a press is not painted, so it reaches past the
    /// row's band rather than under the least the person's pointer presses.
    fn reach_target(&self, hit: Rect, boxed: Rect, row: Rect) -> Rect {
        let side = self.check_target;
        let grown = hit.union(Rect::from_center_size(boxed.center(), (side, side)));
        let along = |centre: f64, size: f64, from: f64, to: f64| {
            if to - from >= size {
                (from + size / 2.0).max((to - size / 2.0).min(centre))
            } else {
                (from + to) / 2.0
            }
        };
        let centre = grown.center();
        Rect::from_center_size(
            Point::new(
                along(centre.x, grown.width(), row.x0, row.x1),
                along(centre.y, grown.height(), row.y0, row.y1),
            ),
            (grown.width(), grown.height()),
        )
    }

    /// Where the title starts: the inset separator starts here too.
    pub(super) fn text_x(
        &self,
        rect: Rect,
        m: &RowMetrics,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> f64 {
        self.geometry(rect, m, text, theme).text_x
    }
}

/// Where a row draws the box it leads with, in `slot` (its leading column): first in the column,
/// with the glyph after it where the row says what kind of thing it is.
pub(super) fn checkbox_box(
    slot: Rect,
    icon: Option<tilo_ui_base::icons::Icon>,
    m: &RowMetrics,
) -> Rect {
    match icon {
        Some(_) => Rect::new(
            slot.x0,
            slot.center().y - m.icon / 2.0,
            slot.x0 + m.icon,
            slot.center().y + m.icon / 2.0,
        ),
        None => Rect::from_center_size(slot.center(), (m.icon, m.icon)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::presence::Face;
    use tilo_ui_base::tokens::PresenceHue;
    use tilo_ui_base::widget::AvatarFace;

    #[test]
    fn folder_dates_align_with_file_dates_across_different_sizes() {
        let theme = Theme::light();
        let mut text = TextRenderer::new();
        let metrics = RowMetrics::new(&theme);
        let mut layout = |row: ListRowFace<'_>, width| {
            row.meta("Today").value_digits(9).geometry(
                Rect::new(0.0, 0.0, width, 44.0),
                &metrics,
                &mut text,
                &theme,
            )
        };
        let folder = layout(ListRowFace::new("Photos"), 560.0);
        for size in ["3 B", "235.9 MB"] {
            let file = layout(ListRowFace::new("Dunes.jpg").value(size), 560.0);
            assert!((file.meta_right - folder.meta_right).abs() < 0.5);
            assert!(file.meta_right < file.value_left);
        }
        let narrow = layout(ListRowFace::new("Dunes.jpg").value("235.9 MB"), 128.0);
        assert!(narrow.text_right > narrow.text_x);
        assert!(narrow.text_right <= narrow.value_left);
    }

    /// A face holds one size down a list's leading column, whether its row carries a second line
    /// or not: the names after the faces start at one edge, and a person's face is one size
    /// wherever their row stands.
    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "a face's side is the same measure whether its row carries a second line or not"
    )]
    fn a_face_holds_one_size_down_a_leading_column() {
        let theme = Theme::dark();
        let mut text = TextRenderer::new();
        let m = RowMetrics::new(&theme);
        let colour = theme
            .tokens
            .colors
            .presence
            .hue(PresenceHue::of_identity("bob"));
        let face = || Face {
            avatar: AvatarFace::new("Bob Builder", "bob").presence(colour),
            colour,
            dimmed: false,
            active: None,
            scale: 1.0,
            follows_you: false,
        };
        let plain = ListRowFace::new("Bob Builder").leading(RowLeading::Face(face()));
        let with_line = ListRowFace::new("Bob Builder")
            .secondary("Following you")
            .leading(RowLeading::Face(face()));
        let contact = ListRowFace::new("Grace Hopper")
            .leading(RowLeading::Avatar(AvatarFace::new("Grace Hopper", "grace")));
        assert_eq!(
            contact.leading_extent(&m, &mut text, &theme),
            with_line.leading_extent(&m, &mut text, &theme),
            "a contact without a second line aligns with a member with one"
        );
        let (plain_width, plain_height) = plain.leading_extent(&m, &mut text, &theme);
        let (line_width, line_height) = with_line.leading_extent(&m, &mut text, &theme);
        assert_eq!(
            plain_width, line_width,
            "a face's column is as wide with a second line as without"
        );
        assert_eq!(
            plain_height, line_height,
            "a face is as tall with a second line as without"
        );
        assert_eq!(
            plain_height,
            RowMetrics::avatar(&theme, true),
            "a face is the list's face size"
        );
    }
}
