//! The groups of a [`super::VirtualList`]: the heading a run of its rows stands under, the band it
//! is drawn in, and whether the run is open.
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};

use super::{AnyModel, ListKey, VirtualRows};
use crate::ColorCompat;
use crate::widget::section::{SectionHeaderFace, band_height, heading_count};
use tilo_ui_base::motion::{Direction, Disclose, Feedback, MotionValue, frame_now, input_source};
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::EffectiveMotion;
use tilo_ui_base::widget::Tone;
use tilo_ui_controls::widget::Interaction;

pub(super) const HEADING_TARGET: &str = "group:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Group {
    pub heading: String,
    pub tail: bool,
    pub tone: Tone,
    /// The day the heading stands for, where it is one.
    pub date: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Band {
    pub index: usize,
    pub top: f64,
    pub heading: String,
    /// Whether the group is closed: its rows take up nothing and are not built.
    pub closed: bool,
    pub tail: bool,
    pub tone: Tone,
    /// The day the heading stands for, where it is one.
    pub date: Option<String>,
}

#[derive(Default)]
pub(super) struct Groups {
    open: HashMap<String, bool>,
    // A sticky heading can point anywhere inside its run. Reuse the count
    // while scrolling, painting and reading the accessibility tree.
    counts: RefCell<HashMap<String, (Range<usize>, usize)>>,
    pub(super) bands: Vec<Band>,
    folded: Vec<usize>,
    held: Option<String>,
    hot: Option<String>,
    // Keep only fading headings, never a motion per group in the model.
    fading: HashMap<String, Feedback>,
    pub(super) feedback_dirty: bool,
    painted_feedback: Option<(Rect, bool)>,
    /// Only actively turning disclosures need a clock. Reversing a fold
    /// reuses its spring, even if the rows have already been remounted.
    turns: HashMap<String, MotionValue<f64>>,
    pub(super) branches: HashMap<ListKey, MotionValue<f64>>,
    pub(super) turn_damage: Vec<Rect>,
    /// The band height the last theme asks, in logical pixels.
    pub height: f64,
}

/// Both section and row disclosures reverse from their current angle.
pub(super) fn turn<K: Eq + std::hash::Hash>(
    turns: &mut HashMap<K, MotionValue<f64>>,
    key: K,
    open: bool,
    motion: EffectiveMotion,
) {
    let timing = Disclose::SPEC.timing(Direction::of(open), motion, input_source());
    if timing.is_instant() {
        turns.remove(&key);
    } else {
        turns
            .entry(key)
            .or_insert_with(|| MotionValue::new(f64::from(!open)))
            .set(f64::from(open), timing, frame_now());
    }
}

pub(super) fn group_of(model: &dyn AnyModel, index: usize, tail: Option<&str>) -> Option<Group> {
    Some(match model.group_at(index)? {
        super::RowGroup::Heading { text, tone, date } => Group {
            heading: text,
            tail: false,
            tone,
            date,
        },
        super::RowGroup::Tail => Group {
            heading: tail?.to_owned(),
            tail: true,
            tone: Tone::Neutral,
            date: None,
        },
    })
}

/// The words a band's heading reads: the day it stands for in the person's own format
/// (`Mon, Jun 29`), where it stands for one, and the words its rows name otherwise. A week the
/// person reads by its days reads them the toolkit's way, in their language, wherever the list
/// stands.
pub(super) fn heading_words(heading: &str, date: Option<&str>) -> String {
    date.and_then(tilo_formats::day_of)
        .map(|day| tilo_ui_base::format::day_heading_short(day))
        .unwrap_or_else(|| heading.to_owned())
}

/// What a band's heading counts beside it: nothing where the band stands for a day, which is
/// what its heading says, and the rows left to do under any other heading.
fn heading_count_of(band: &Band, open_rows: impl FnOnce() -> usize) -> Option<usize> {
    if band.date.is_some() {
        return None;
    }
    heading_count(open_rows(), None)
}

/// Whether `date` is the day a person is on: the heading of that day reads in the accent, as the
/// timeline marks today.
fn on_today(date: Option<&str>) -> bool {
    let Some(date) = date.map(str::trim).filter(|date| date.len() == 10) else {
        return false;
    };
    let today = tilo_ui_base::clock::today();
    format!(
        "{:04}-{:02}-{:02}",
        today.year(),
        today.month(),
        today.day()
    ) == date
}

impl Groups {
    pub(super) fn theme(
        &mut self,
        theme: &Theme,
        input: tilo_ui_base::interaction::InteractionEnvironment,
    ) -> f64 {
        let target = if input.supports_hover() {
            0.0
        } else {
            f64::from(input.minimum_target())
        };
        // Give successive groups breathing room above the title. A touch
        // target already supplies this space.
        self.height = (band_height(theme) + f64::from(theme.tokens.spacing.s2)).max(target);
        self.height
    }

    /// Whether the heading's group is open: a group the person has not folded takes the state
    /// its rows ask for, a tail group closed, and the person's press keeps it.
    fn is_open(&self, group: &Group) -> bool {
        self.open
            .get(&group.heading)
            .copied()
            .unwrap_or(!group.tail)
    }

    pub(super) fn shows(&self, model: &dyn AnyModel, index: usize, tail: Option<&str>) -> bool {
        match group_of(model, index, tail) {
            None => true,
            Some(group) => self.is_open(&group),
        }
    }

    pub(super) fn starts(&self, model: &dyn AnyModel, index: usize, tail: Option<&str>) -> bool {
        let Some(group) = group_of(model, index, tail) else {
            return false;
        };
        match index.checked_sub(1) {
            None => true,
            Some(before) => {
                group_of(model, before, tail).is_none_or(|before| before.heading != group.heading)
            }
        }
    }

    pub(super) fn hold(&mut self, heading: String) {
        self.feedback_dirty = true;
        self.held = Some(heading);
    }

    pub(super) fn held(&self) -> Option<&str> {
        self.held.as_deref()
    }

    pub(super) fn release(&mut self) -> Option<String> {
        self.feedback_dirty |= self.held.is_some();
        self.held.take()
    }

    pub(super) fn toggle(&mut self, heading: &str, motion: EffectiveMotion) -> bool {
        let open = !self.open.get(heading).copied().unwrap_or(true);
        self.set_open(heading, open, motion);
        open
    }

    pub(super) fn set_open(&mut self, heading: &str, open: bool, motion: EffectiveMotion) -> bool {
        if self.open.get(heading).copied().unwrap_or(true) == open {
            return false;
        }
        turn(&mut self.turns, heading.to_owned(), open, motion);
        self.open.insert(heading.to_owned(), open);
        true
    }

    pub(super) fn turning(&self) -> bool {
        !self.turns.is_empty() || !self.fading.is_empty() || !self.branches.is_empty()
    }

    pub(super) fn place(&mut self, index: usize, index_group: Group, top: f64, closed: bool) {
        // A group first placed takes the state its rows ask for, so a press on its heading
        // opens a tail group rather than closing what it never opened.
        self.open
            .entry(index_group.heading.clone())
            .or_insert(!index_group.tail);
        self.bands
            .retain(|band| band.heading != index_group.heading);
        self.bands.push(Band {
            index,
            top,
            heading: index_group.heading,
            closed,
            tail: index_group.tail,
            tone: index_group.tone,
            date: index_group.date.clone(),
        });
    }

    pub(super) fn in_view(
        &mut self,
        held: Option<(Group, bool, usize)>,
        viewport: f64,
    ) -> Vec<Band> {
        let height = self.height;
        self.bands.sort_by(|a, b| a.top.total_cmp(&b.top));
        let mut bands = std::mem::take(&mut self.bands);
        if let Some((group, closed, start)) = held {
            let at = bands.iter().position(|band| band.heading == group.heading);
            let starts = at.is_some_and(|at| bands[at].top >= 0.0);
            if !starts {
                // The group under the top holds its heading there: the one sliding out above
                // it is not drawn as well, or its label would read over the held one.
                let index = at.map_or(start, |at| bands[at].index);
                bands.retain(|band| band.heading != group.heading);
                bands.insert(
                    0,
                    Band {
                        index,
                        top: 0.0,
                        heading: group.heading,
                        closed,
                        tail: group.tail,
                        tone: group.tone,
                        date: group.date.clone(),
                    },
                );
            }
        }
        bands.retain(|band| band.top < viewport && band.top + height > 0.0);
        self.bands.clone_from(&bands);
        bands
    }

    pub(super) fn clear_folded(&mut self) {
        self.folded.clear();
    }

    pub(super) fn fold(&mut self, index: usize) {
        self.folded.push(index);
    }

    pub(super) fn take_folded(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.folded)
    }

    pub(super) fn band_at(&self, local: f64) -> Option<Band> {
        let height = self.height;
        self.bands
            .iter()
            .rev()
            .find(|band| local >= band.top && local < band.top + height)
            .cloned()
    }
}

impl VirtualRows {
    #[must_use]
    pub fn with_tail_title(mut self, title: impl Into<String>) -> Self {
        self.tail_title = Some(title.into());
        self
    }

    pub(super) fn set_tail_title(&mut self, title: Option<String>) {
        if self.tail_title == title {
            return;
        }
        self.tail_title = title;
        self.headings_changed();
    }

    pub fn set_view_title(&mut self, title: Option<String>, count: Option<usize>) {
        if self.view_title == title && self.view_count == count {
            return;
        }
        self.view_title = title;
        self.view_count = count;
        self.headings_changed();
    }

    fn headings_changed(&mut self) {
        self.regrouped();
        self.visible_window_changed();
    }

    #[must_use]
    pub fn in_view(mut self, title: impl Into<String>, count: Option<usize>) -> Self {
        self.set_view_title(Some(title.into()), count);
        self
    }

    /// Whether the view's title names the list's one group, so that heading would say nothing
    /// the title does not: the rows then stand under no heading at all. Read off the rows once,
    /// and again whenever they are grouped anew.
    pub(super) fn heads_nothing(&self) -> bool {
        if let Some(read) = self.heads_nothing.get() {
            return read;
        }
        let read = self.reads_heads_nothing();
        self.heads_nothing.set(Some(read));
        read
    }

    fn reads_heads_nothing(&self) -> bool {
        let Some(title) = self.view_title.as_deref() else {
            return false;
        };
        let len = self.model.len();
        let tail = self.tail_title.as_deref();
        let Some(first) = group_of(&*self.model, 0, tail) else {
            return false;
        };
        let open = (0..len).filter(|index| !self.model.done(*index)).count();
        if first.tail
            || heading_words(&first.heading, first.date.as_deref()) != title
            || self.view_count.unwrap_or(0) != open
        {
            return false;
        }
        (1..len).all(|index| {
            group_of(&*self.model, index, tail)
                .is_some_and(|group| !group.tail && group.heading == first.heading)
        })
    }

    pub(super) fn row_group(&mut self, index: usize) -> Option<Group> {
        if self.heads_nothing() {
            return None;
        }
        let key = self.model.key_at(index)?;
        if let Some(group) = self.row_groups.get(&key) {
            return group.clone();
        }
        let group = group_of(&*self.model, index, self.tail_title.as_deref());
        self.row_groups.insert(key, group.clone());
        group
    }

    pub(super) fn regrouped(&mut self) {
        self.row_groups.clear();
        self.heads_nothing.set(None);
        self.groups.counts.get_mut().clear();
    }

    pub(super) fn regroup_keys<'k>(&mut self, keys: impl IntoIterator<Item = &'k ListKey>)
    where
        ListKey: 'k,
    {
        self.heads_nothing.set(None);
        self.groups.counts.get_mut().clear();
        for key in keys {
            self.row_groups.remove(key);
        }
    }

    pub(super) fn row_open(&self, index: usize) -> bool {
        self.heads_nothing()
            || self
                .groups
                .shows(&*self.model, index, self.tail_title.as_deref())
    }

    pub(super) fn row_starts(&self, index: usize) -> bool {
        !self.heads_nothing()
            && self
                .groups
                .starts(&*self.model, index, self.tail_title.as_deref())
    }

    pub(super) fn grouped_height(&self, index: usize, height: f64) -> f64 {
        let band = self.band_gap(index);
        if !self.row_open(index) {
            return band;
        }
        height + band
    }

    pub(super) fn band_gap(&self, index: usize) -> f64 {
        if self.row_starts(index) {
            self.groups.height + self.band_lead_at(index)
        } else {
            0.0
        }
    }

    /// The room the band over `index` keeps over the list's own top: a page's content gutter
    /// before the first group, and nothing before any other band.
    pub(super) fn band_lead_at(&self, index: usize) -> f64 {
        if index == 0 { self.band_lead } else { 0.0 }
    }

    /// The box the row `index` itself takes: the list's width, one bleed in from its edges, at
    /// its own height. The viewport holds a row that starts a group together with the band of
    /// the heading over it, so the band comes off the top: a row's lift, focus ring and
    /// disclosure hang on the row, never on the heading above it.
    pub fn row_box(&self, index: usize) -> Option<Rect> {
        // Grid entries share a line's height in the viewport index. Its fractional
        // offsets are for scrolling only. Selection, focus and menus use the laid-out cell.
        if self.grid.is_some() {
            return self
                .mounted
                .iter()
                .find(|row| row.index == index)
                .map(|row| row.laid_out_widget().get_rect());
        }
        let top = self.viewport.item_view_top(index)?;
        let height = self.viewport.item_height(index)?;
        let band = self.band_gap(index);
        Some(self.lift_rect(top + band, (height - band).max(0.0)))
    }

    /// Where a reader finds the row `index`: its box within the list's own columns. A list
    /// inside a page hangs its rows' lift past its edge; that lift is drawn, not part of the row.
    pub(super) fn row_reach(&self, index: usize) -> Option<Rect> {
        let row = self.row_box(index)?;
        if self.follow_end {
            let visible = row.intersect(self.rows_rect());
            return (visible.height() > 0.0).then_some(visible);
        }
        Some(Rect::new(
            row.x0.max(self.rect.x0),
            row.y0,
            row.x1.min(self.rect.x1),
            row.y1,
        ))
    }

    pub(super) fn place_band(&mut self, index: usize, top: f64) {
        let Some(group) = self.row_group(index) else {
            return;
        };
        if !self.row_starts(index) {
            return;
        }
        let closed = !self.row_open(index);
        self.groups.place(index, group, top, closed);
    }

    pub(super) fn place_bands(&mut self, mounted: impl Iterator<Item = usize>) {
        let mut starts: Vec<usize> = std::mem::take(&mut self.groups.bands)
            .into_iter()
            .map(|band| band.index)
            .collect();
        starts.extend(self.groups.take_folded());
        for index in mounted {
            if self.row_starts(index) {
                starts.push(index);
            }
        }
        starts.sort_unstable();
        starts.dedup();
        for index in starts {
            let top =
                self.viewport.item_view_top(index).unwrap_or_default() + self.band_lead_at(index);
            self.place_band(index, top);
        }
    }

    pub(super) fn bands_in_view(&mut self) -> Vec<Band> {
        let lead = self.band_lead;
        for band in &mut self.groups.bands {
            if let Some(top) = self.viewport.item_view_top(band.index) {
                band.top = top + if band.index == 0 { lead } else { 0.0 };
            }
        }
        let held = self.viewport.hit_test(0.0).and_then(|top| {
            let group = self.row_group(top)?;
            if self.row_starts(top) {
                return None;
            }
            let closed = !self.row_open(top);
            let start = self.group_start(top);
            Some((group, closed, start))
        });
        let viewport = self.viewport.viewport();
        self.groups.in_view(held, viewport)
    }

    pub(super) fn update_band_hover(&mut self) {
        if self.groups.bands.is_empty() && self.groups.hot.is_none() {
            return;
        }
        let point = self
            .last_cursor
            .filter(|p| self.interaction.supports_hover() && self.rect.contains(*p));
        let next = point
            .and_then(|p| {
                self.groups
                    .bands
                    .iter()
                    .rev()
                    .find(|band| self.band_rect(band.top).contains(p))
            })
            .map(|band| band.heading.as_str());
        if next == self.groups.hot.as_deref() {
            return;
        }
        let next = next.map(str::to_owned);
        self.groups.feedback_dirty = true;
        if let Some(previous) = self.groups.hot.take()
            && !self.motion.reduced()
            && !self.motion.still()
        {
            let mut feedback = Feedback::default();
            let now = frame_now();
            feedback.set(true, self.motion, now);
            feedback.set(false, self.motion, now);
            self.groups.fading.insert(previous, feedback);
        }
        if let Some(key) = &next {
            self.groups.fading.remove(key);
        }
        self.groups.hot = next;
    }

    pub(super) fn header_rect(&self, top: f64) -> Rect {
        let band = self.band_rect(top);
        // A page can lend the list less bleed than a disclosure needs.
        // Keep the whole rotating glyph inside the interactive band.
        let x0 = band.x0 + (self.lead + self.chevron_column).max(self.disclosure);
        Rect::new(
            x0,
            band.y0,
            (self.rect.x1 - self.trailing_inset()).max(x0),
            band.y1,
        )
    }

    pub(super) fn band_rect(&self, top: f64) -> Rect {
        let x1 = if self.rows_beside_bar {
            self.rect.x1 - self.gutter
        } else {
            self.rect.x1
        };
        let top = self.shown_top(top);
        Rect::new(self.rect.x0, top, x1, top + self.groups.height)
    }

    fn paint_band_feedback(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        band: &Band,
        rect: Rect,
        pressed: bool,
    ) {
        let hot = self.groups.hot.as_ref() == Some(&band.heading);
        let level = if hot || pressed {
            1.0
        } else {
            self.groups
                .fading
                .get(&band.heading)
                .map_or(0.0, |fade| fade.level(frame_now()))
        };

        if level > 0.0 {
            let state = tilo_ui_base::chrome::SelectionState::new(false, !pressed, pressed);
            let fill = tilo_ui_base::chrome::selection_tier_on(
                theme,
                state,
                theme.tokens.colors.surfaces.content,
            )
            .fill;
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                fill.with_alpha_factor(level),
                None,
                &rect.to_rounded_rect(f64::from(theme.tokens.radii.item)),
            );
        }
    }

    pub(super) fn draw_bands(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
    ) {
        let now = frame_now();
        let bands = self.bands_in_view();
        self.update_band_hover();
        // Record the final sample before retiring the spring. Once the rows
        // settle, turning an arrow only repaints its own heading.
        if self.groups.turning() {
            for band in &bands {
                if self.groups.turns.contains_key(&band.heading)
                    || self.groups.fading.contains_key(&band.heading)
                {
                    let area = self.band_rect(band.top);
                    self.groups.turn_damage.push(area);
                }
            }
            self.groups.turns.retain(|_, turn| {
                !self.motion.reduced() && !self.motion.still() && turn.is_moving(now)
            });
        }
        self.groups.fading.retain(|name, fade| {
            !self.motion.reduced()
                && !self.motion.still()
                && fade.is_moving(now)
                && bands.iter().any(|band| &band.heading == name)
        });
        if bands.is_empty() && self.groups.painted_feedback.is_none() {
            return;
        }
        let cursor = self.last_cursor;
        let focused = if self.is_focused {
            self.focused_group
                .as_ref()
                .map(|(heading, _)| heading.clone())
        } else {
            None
        };
        let rects = bands
            .iter()
            .map(|band| self.band_rect(band.top))
            .collect::<Vec<_>>();
        for rect in &rects {
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                theme.tokens.colors.surfaces.content,
                None,
                rect,
            );
        }
        let radius = f64::from(theme.tokens.radii.item);
        let mut feedback = None;
        for band in &bands {
            let has_keyboard = focused.as_deref() == Some(band.heading.as_str());
            let rect = self.band_rect(band.top);
            let pressed = self.groups.held() == Some(band.heading.as_str())
                && cursor.is_some_and(|p| rect.contains(p));
            let hot = self.groups.hot.as_ref() == Some(&band.heading);
            if hot || pressed {
                feedback = Some((rect, pressed));
            }
            self.paint_band_feedback(scene, transform, theme, band, rect, pressed);
            if has_keyboard {
                // Inside the band, where the ring's own 1 px reach cannot fall past the
                // list's edge and be clipped away.
                tilo_ui_controls::widget::paint_focus_ring(
                    scene,
                    transform,
                    rect.inflate(-2.0, -2.0),
                    (radius - 2.0).max(0.0),
                    theme,
                );
            }
        }
        if self.groups.painted_feedback != feedback {
            for (area, _) in self.groups.painted_feedback.into_iter().chain(feedback) {
                if !self.groups.turn_damage.contains(&area) {
                    self.groups.turn_damage.push(area);
                }
            }
            self.groups.painted_feedback = feedback;
        }
        let mut ctx = PaintCtx::new(scene, transform, text, theme);
        for (band, rect) in bands.iter().zip(rects) {
            let hovered = cursor.is_some_and(|point| rect.contains(point));
            let held = self.groups.held() == Some(band.heading.as_str());
            let has_keyboard = focused.as_deref() == Some(band.heading.as_str());
            // Keep the total with its label, clear of the rows' IDs, dates and flags.
            let title = heading_words(&band.heading, band.date.as_deref());
            let mut header = SectionHeaderFace::group(&title)
                .tone(band.tone)
                .accent(on_today(band.date.as_deref()));
            if let Some(count) = self.shown_heading_count(band) {
                header = header.count(count);
            }
            header.paint_band(
                &mut ctx,
                self.header_rect(band.top),
                Interaction {
                    hovered,
                    pressed: hovered && held,
                    focused: has_keyboard,
                    ..Interaction::default()
                },
                self.groups
                    .turns
                    .get(&band.heading)
                    .map_or_else(|| f64::from(!band.closed), |turn| turn.get(now)),
            );
        }
    }

    /// The number the heading of `band` shows over its rows, where the number says something
    /// the rows do not ([`heading_count`]): a group of one row draws no count, since the row
    /// under it says the one thing there is to count. A heading that stands for a day carries
    /// none: the day is what it says, and the rows under it already say how many they are.
    pub(super) fn shown_heading_count(&self, band: &Band) -> Option<usize> {
        heading_count_of(band, || self.heading_open_rows(band))
    }

    /// How many of the rows under the band's heading a person still has to do: the ones they are
    /// not done with, since a number beside a heading says what is left ([`heading_count`]). The
    /// tail heads the rows done with, so it counts every one of them.
    pub(super) fn heading_open_rows(&self, band: &Band) -> usize {
        if let Some((range, count)) = self.groups.counts.borrow().get(&band.heading)
            && range.contains(&band.index)
        {
            return *count;
        }
        let rows = self.heading_under(band);
        let count = if band.tail {
            rows.len()
        } else {
            rows.clone()
                .filter(|index| !self.model.done(*index))
                .count()
        };
        self.groups
            .counts
            .borrow_mut()
            .insert(band.heading.clone(), (rows, count));
        count
    }

    fn heading_under(&self, band: &Band) -> std::ops::Range<usize> {
        let len = self.model.len();
        let tail = self.tail_title.as_deref();
        let group = |index: usize| super::groups::group_of(&*self.model, index, tail);
        let same = |index: usize| group(index).is_some_and(|group| group.heading == band.heading);
        let mut start = band.index.min(len);
        while start > 0 && same(start - 1) {
            start -= 1;
        }
        let mut end = start;
        while end < len && group(end).is_none_or(|group| group.heading == band.heading) {
            end += 1;
        }
        start..end
    }

    pub(super) fn hold_band(&mut self, point: Point) -> bool {
        if !self.rect.contains(point) {
            return false;
        }
        self.bands_in_view();
        let Some(band) = self.groups.band_at(point.y - self.shown_top(0.0)) else {
            return false;
        };
        self.focused_key = None;
        self.focus_arriving = None;
        self.focused_group = Some((band.heading.clone(), band.index));
        self.groups.hold(band.heading);
        true
    }

    /// A press on a heading's band let go at `point`: the group it heads opened or closed,
    /// when the pointer never left it. Whether a band was there.
    pub(super) fn release_band(&mut self, point: Point) -> bool {
        let Some(heading) = self.groups.release() else {
            return false;
        };
        self.bands_in_view();
        if !self.rect.contains(point)
            || self
                .groups
                .band_at(point.y - self.shown_top(0.0))
                .map(|band| band.heading)
                != Some(heading.clone())
        {
            // The list captured the down event. Consume the cancelled release too.
            return true;
        }
        self.groups.toggle(&heading, self.motion);
        self.regroup();
        true
    }

    fn regroup(&mut self) {
        self.mounted_range = 0..0;
        self.remount = true;
        self.visible_window_changed();
        self.structure_dirty = true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stop {
    Heading(usize),
    Row(usize),
}

impl VirtualRows {
    fn heading_focus(&mut self) -> Option<(String, usize)> {
        let (heading, index) = self.focused_group.clone()?;
        if self
            .row_group(index)
            .is_none_or(|group| group.heading != heading)
        {
            // The rows moved under it: the heading is not there any more.
            self.focused_group = None;
            return None;
        }
        let start = self.group_start(index);
        self.focused_group = Some((heading.clone(), start));
        Some((heading, start))
    }

    fn group_start(&mut self, index: usize) -> usize {
        let Some(group) = self.row_group(index) else {
            return index;
        };
        let mut start = index;
        while start > 0
            && self
                .row_group(start - 1)
                .is_some_and(|before| before.heading == group.heading)
        {
            start -= 1;
        }
        start
    }

    fn stop_at(&mut self, index: usize) -> Stop {
        if self.row_open(index) {
            Stop::Row(index)
        } else {
            Stop::Heading(self.group_start(index))
        }
    }

    fn keyboard_index(&mut self) -> Option<usize> {
        if let Some((_, start)) = self.heading_focus() {
            return Some(start);
        }
        let key = self.focused_key.clone()?;
        self.model.index_of(&key)
    }

    fn keyboard_stop(&mut self) -> Option<Stop> {
        if let Some((_, start)) = self.heading_focus() {
            return Some(Stop::Heading(start));
        }
        let key = self.focused_key.clone()?;
        self.model.index_of(&key).map(Stop::Row)
    }

    fn next_stop(&mut self) -> Option<Stop> {
        let count = self.model.len();
        match self.keyboard_stop()? {
            Stop::Heading(start) => {
                if self.row_open(start) {
                    return Some(Stop::Row(start));
                }
                let group = self.row_group(start)?;
                let mut below = start.saturating_add(1);
                while below < count
                    && self
                        .row_group(below)
                        .is_some_and(|at| at.heading == group.heading)
                {
                    below = below.saturating_add(1);
                }
                (below < count).then(|| {
                    if self.row_starts(below) {
                        Stop::Heading(below)
                    } else {
                        self.stop_at(below)
                    }
                })
            }
            Stop::Row(index) => {
                let below = index.checked_add(1)?;
                (below < count).then(|| self.stop_at(below))
            }
        }
    }

    fn prev_stop(&mut self) -> Option<Stop> {
        match self.keyboard_stop()? {
            Stop::Heading(start) => {
                let above = start.checked_sub(1)?;
                Some(self.stop_at(above))
            }
            Stop::Row(index) => {
                if self.row_starts(index) {
                    return Some(Stop::Heading(index));
                }
                let above = index.checked_sub(1)?;
                Some(self.stop_at(above))
            }
        }
    }

    fn first_stop(&mut self) -> Option<Stop> {
        (self.model.len() > 0).then(|| self.stop_at(0))
    }

    fn last_stop(&mut self) -> Option<Stop> {
        let last = self.model.len().checked_sub(1)?;
        Some(self.stop_at(last))
    }

    fn focus_stop(&mut self, stop: Stop, extend: bool) -> bool {
        match stop {
            Stop::Row(index) => self.focus_index(index, extend),
            Stop::Heading(index) => {
                let Some(group) = self.row_group(index) else {
                    return false;
                };
                let start = self.group_start(index);
                self.focused_key = None;
                self.focus_arriving = None;
                self.focused_group = Some((group.heading, start));
                self.scroll_to_index(start);
                true
            }
        }
    }

    pub(super) fn heading_start(&self, heading: &str) -> Option<usize> {
        if let Some((focused, index)) = &self.focused_group
            && focused == heading
        {
            return Some(*index);
        }
        self.groups
            .bands
            .iter()
            .find(|band| band.heading == heading)
            .map(|band| band.index)
    }

    pub(super) fn focus_heading(&mut self, heading: &str) -> bool {
        let Some(index) = self.heading_start(heading) else {
            return false;
        };
        self.focused_key = None;
        self.focus_arriving = None;
        self.focused_group = Some((heading.to_owned(), index));
        self.jump_focused = false;
        self.scroll_to_index(index);
        true
    }

    pub(super) fn toggle_heading(&mut self, heading: &str) -> bool {
        self.groups.toggle(heading, self.motion);
        self.regroup();
        true
    }

    pub(super) fn set_heading_open(&mut self, heading: &str, open: bool) -> bool {
        if !self.groups.set_open(heading, open, self.motion) {
            return false;
        }
        self.regroup();
        true
    }

    pub(super) fn heading_keyboard(&mut self) -> Option<String> {
        self.heading_focus().map(|(heading, _)| heading)
    }

    pub(super) fn keyboard_row(&mut self) -> Option<usize> {
        self.keyboard_index()
    }

    pub(super) fn move_stop(&mut self, key: &winit::keyboard::Key, extend: bool) -> Option<bool> {
        use winit::keyboard::{Key, NamedKey};
        // A list that steps on `j` and `k` takes those letters before the type-ahead that would
        // start on them: one row down, one row up.
        if self.j_k_steps
            && let Key::Character(text) = key
            && matches!(text.as_str(), "j" | "J" | "k" | "K")
        {
            let down = text.as_str().eq_ignore_ascii_case("j");
            let stop = if self.keyboard_stop().is_none() {
                self.first_stop()
            } else if down {
                self.next_stop()
            } else {
                self.prev_stop()
            };
            return Some(stop.is_some_and(|stop| self.focus_stop(stop, extend)));
        }
        let stop = match key {
            Key::Named(NamedKey::ArrowDown) => {
                if self.keyboard_stop().is_some() {
                    self.next_stop()
                } else {
                    self.first_stop()
                }
            }
            Key::Named(NamedKey::ArrowUp) => {
                if self.keyboard_stop().is_some() {
                    self.prev_stop()
                } else {
                    self.first_stop()
                }
            }
            Key::Named(NamedKey::Home) => self.first_stop(),
            Key::Named(NamedKey::End) => self.last_stop(),
            _ => return None,
        };
        Some(stop.is_some_and(|stop| self.focus_stop(stop, extend)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A band that stands for a day says the day in the person's own words — `Mon, Jun 29`,
    /// never the bare words the app grouped by — and counts nothing beside it, since the day is
    /// what it says and the rows under it say how many they are.
    #[test]
    fn a_band_that_stands_for_a_day_reads_the_day_and_counts_nothing() {
        let day = tilo_formats::day_of("2026-06-29").expect("a day");
        assert_eq!(
            heading_words("Jun 29", Some("2026-06-29")),
            tilo_ui_base::format::day_heading_short(day)
        );
        assert_eq!(heading_words("Upcoming", None), "Upcoming");
        let band = |date: Option<&str>| Band {
            index: 0,
            top: 0.0,
            heading: "Jun 29".to_owned(),
            closed: false,
            tail: false,
            tone: Tone::Neutral,
            date: date.map(str::to_owned),
        };
        assert_eq!(
            heading_count_of(&band(Some("2026-06-29")), || panic!(
                "a date must not scan its rows"
            )),
            None
        );
        assert_eq!(heading_count_of(&band(None), || 3), Some(3));
    }
}
