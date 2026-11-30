//! `FloatingList` — the one floating option list: a Panel of rows that scrolls, arms a row
//! for the pointer and the keys, and places itself beside its anchor.

use std::ops::Range;

use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, Vec2};
use vello::peniko::{BlendMode, Fill};
use winit::event::WindowEvent;

use crate::widget::floating_surface;
use crate::widget::spinner::Spinner;
use crate::widget::{PanelAlign, PopoverSide};
use tilo_ui_base::motion::Extent;
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::scroll::ScrollViewport;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::DrawChild;

const DEFAULT_MAX_VISIBLE: usize = 8;

/// The pickable row after (or, not `forward`, before) row `from` of
/// `count`: past the last it wraps round to the first, or without `wrap`
/// stays on the last; from no row it is the first (last) pickable row.
/// `None` when no row is pickable.
pub fn step_pickable(
    count: usize,
    from: Option<usize>,
    forward: bool,
    wrap: bool,
    pickable: impl Fn(usize) -> bool,
) -> Option<usize> {
    let first = (0..count).find(|&i| pickable(i))?;
    let last = (0..count).rev().find(|&i| pickable(i))?;
    let (past_end, past_start) = if wrap { (first, last) } else { (last, first) };
    Some(match from {
        None if forward => first,
        None => last,
        Some(cur) if forward => (cur.saturating_add(1)..count)
            .find(|&i| pickable(i))
            .unwrap_or(past_end),
        Some(cur) => (0..cur.min(count))
            .rev()
            .find(|&i| pickable(i))
            .unwrap_or(past_start),
    })
}

/// The geometry of a floating list in one theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatingMetrics {
    pub row: f64,
    pub inset: f64,
    pub gap: f64,
    pub pad: f64,
    pub icon: f64,
    pub check: f64,
    pub gutter: f64,
    pub spacing: f64,
}

impl FloatingMetrics {
    /// The geometry in `theme` for labels in `role`; `two_line` rows hold a caption line
    /// under the label.
    #[must_use]
    pub fn of(theme: &Theme, role: TextRole, two_line: bool) -> Self {
        let tokens = &theme.tokens;
        let line = f64::from(theme.text(role).line_height_px());
        let lines = if two_line {
            line + f64::from(theme.text(TextRole::Caption).line_height_px())
        } else {
            line
        };
        Self {
            row: f64::from(tokens.metrics.menu_row_height)
                .max((lines + 2.0 * f64::from(tokens.spacing.s1)).ceil()),
            inset: floating_surface::menu_inset(theme),
            gap: f64::from(tokens.spacing.s1),
            pad: f64::from(tokens.spacing.s3),
            icon: f64::from(tokens.metrics.icon_sm).max(line.round() - 2.0),
            check: f64::from(tokens.metrics.icon_sm),
            gutter: f64::from(tokens.metrics.scrollbar_gutter),
            spacing: f64::from(tokens.spacing.s2),
        }
    }

    /// A member's avatar: a little larger than an icon, inside the row.
    #[must_use]
    pub fn avatar(&self) -> f64 {
        (self.icon + 4.0).min(self.row - 2.0 * self.inset.min(4.0))
    }

    /// The stock geometry, for hit-testing before the first paint.
    #[must_use]
    pub fn stock() -> Self {
        let spacing = tilo_ui_base::tokens::Spacing::BASE;
        let metrics = tilo_ui_base::tokens::Metrics::BASE;
        Self {
            row: f64::from(metrics.menu_row_height),
            inset: f64::from(spacing.s2),
            gap: f64::from(spacing.s1),
            pad: f64::from(spacing.s3),
            icon: f64::from(metrics.icon_sm),
            check: f64::from(metrics.icon_sm),
            gutter: f64::from(metrics.scrollbar_gutter),
            spacing: f64::from(spacing.s2),
        }
    }
}

/// What the list needs to know about a row it lays out; the owner paints it.
pub trait FloatingRow {
    type Columns: Default;

    fn height(&self, metrics: &FloatingMetrics) -> f64;

    fn same(&self, _other: &Self) -> bool {
        false
    }

    /// What tells this row apart from another when the rows change under the person: the armed
    /// row keeps armed when the row with the same key shows again, wherever it now stands.
    /// `None` keeps it by its place, as a list whose rows are never re-ranked does.
    fn keeps(&self) -> Option<&str> {
        None
    }

    fn pickable(&self) -> bool;

    /// Whether a panel holding only this row rounds itself concentric with
    /// it (`floating_surface::single_row_radius`): a menu's action rows do,
    /// a suggestion list's rows keep the panel's radius.
    fn alone_row(&self) -> bool {
        false
    }

    fn reveals_lead(&self) -> bool {
        false
    }

    fn busy(&self) -> bool {
        false
    }

    fn two_line(&self) -> bool {
        false
    }

    fn cell_count(&self) -> usize {
        0
    }

    fn rows_inset(metrics: &FloatingMetrics, _panel: Rect) -> Vec2 {
        Vec2::new(metrics.inset, metrics.inset)
    }

    fn content_width(
        &self,
        _metrics: &FloatingMetrics,
        _role: TextRole,
        _text: &mut TextRenderer,
        _theme: &Theme,
    ) -> f64 {
        0.0
    }

    fn columns(_rows: &[Self]) -> Self::Columns
    where
        Self: Sized,
    {
        Self::Columns::default()
    }

    fn paint(
        &self,
        ctx: &mut PaintCtx<'_>,
        row: Rect,
        state: RowState<'_, Self::Columns>,
    ) -> Option<f64>
    where
        Self: Sized;
}

/// How a row is painted: where it stands, whether it is armed, and what its list's rows
/// share.
pub struct RowState<'a, C> {
    pub index: usize,
    pub armed: bool,
    pub marked: bool,
    pub hovered: bool,
    pub cell: usize,
    pub metrics: FloatingMetrics,
    pub role: TextRole,
    /// The panel's corner radius, for a row that must run concentric with it.
    pub radius: f64,
    pub columns: &'a C,
}

struct WidthKey {
    style: tilo_ui_base::text_render::TextStyle,
    metrics: FloatingMetrics,
    epoch: std::sync::Arc<()>,
    text_scale: f32,
}

impl WidthKey {
    /// Whether the width measured for this key still holds for `style` and
    /// `metrics` in `text`.
    #[inline(never)]
    fn holds(
        &self,
        style: &tilo_ui_base::text_render::TextStyle,
        metrics: &FloatingMetrics,
        text: &TextRenderer,
    ) -> bool {
        self.style == *style
            && self.metrics == *metrics
            && self.text_scale.to_bits() == text.text_scale().to_bits()
            && std::sync::Arc::ptr_eq(&self.epoch, text.layout_epoch())
    }
}

/// A floating list of rows under (or, without height, above) an anchor: the
/// one menu list behind [`crate::widget::Autocomplete`], a code editor's
/// caret completion, the filter and slash menus, a dropdown's open list and
/// every context menu.
///
/// It is a floating Panel (`floating_surface`, the panel radius, the floating
/// shadow) placed by `floating_surface::place_aligned`, so it flips above its
/// anchor near the window's bottom and shifts to stay inside it. More rows
/// than fit scroll, the armed row always in view; a list taller than the height
/// beside its anchor shrinks to it. While rows are on their way the
/// framework's placeholder stands where the first will be
/// ([`tilo_ui_base::arriving`]); a status line stands in for rows when there are
/// none.
pub struct FloatingList<R: FloatingRow> {
    rows: Vec<R>,
    heights: Vec<f64>,
    highlight: Option<usize>,
    hover: Option<usize>,
    cell: usize,
    marked: Option<usize>,
    /// The rows' scrolling: where they are scrolled to, the bar beside them
    /// while they overflow, and the wheel over them.
    scroll: ScrollViewport,
    theme: Theme,
    max_visible: usize,
    max_height: Option<f64>,
    min_row: f64,
    pinned_row: Option<f64>,
    status: Option<String>,
    arriving: Option<tilo_ui_base::arriving::ArrivalClock>,
    drawn_step: Option<tilo_ui_base::arriving::Step>,
    anchor: Rect,
    viewport: Option<Rect>,
    role: TextRole,
    metrics: FloatingMetrics,
    content_width: f64,
    measured: Option<WidthKey>,
    min_width: f64,
    header: f64,
    side: PopoverSide,
    align: PanelAlign,
    docked: bool,
    placed: Option<Rect>,
    height: Extent,
    spinner: Spinner,
}

/// Take `theme` for `own` where its tokens differ: one comparison and copy
/// for every kind of row.
#[inline(never)]
fn keep_theme(own: &mut Theme, theme: &Theme) {
    if own.tokens != theme.tokens {
        *own = theme.clone();
    }
}

impl<R: FloatingRow> Default for FloatingList<R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: FloatingRow> FloatingList<R> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            heights: Vec::new(),
            highlight: None,
            hover: None,
            cell: 0,
            marked: None,
            scroll: ScrollViewport::vertical().with_no_bars(),
            theme: Theme::dark(),
            max_visible: DEFAULT_MAX_VISIBLE,
            max_height: None,
            min_row: 0.0,
            pinned_row: None,
            status: None,
            arriving: None,
            drawn_step: None,
            anchor: Rect::ZERO,
            viewport: None,
            role: TextRole::Body,
            metrics: FloatingMetrics::stock(),
            content_width: 0.0,
            measured: None,
            min_width: 0.0,
            header: 0.0,
            side: PopoverSide::Below,
            align: PanelAlign::Leading,
            docked: false,
            placed: None,
            height: Extent::default(),
            spinner: Spinner::new(),
        }
    }

    /// Open on `side` of the anchor when it fits there: above a composer at the
    /// bottom of a window, below a field near its top.
    pub fn set_side(&mut self, side: PopoverSide) {
        self.side = side;
    }

    /// Line the panel up with the anchor's `align` edge: a menu button's list hangs from
    /// its trailing edge.
    pub fn set_align(&mut self, align: PanelAlign) {
        self.align = align;
    }

    /// Span the viewport's width right above the anchor, rows a finger tall: a phone's
    /// drawer docked above the keyboard.
    pub fn set_docked(&mut self, docked: bool) {
        self.docked = docked;
    }

    /// Whether the panel is docked across the viewport.
    #[must_use]
    pub fn is_docked(&self) -> bool {
        self.docked
    }

    /// Whether the panel's height is still moving, or a row is on its way: the list asks
    /// for frames until it rests.
    #[must_use]
    pub fn is_animating(&self, now: tilo_process_services::time::Instant) -> bool {
        self.height.is_moving(now) || self.rows.iter().any(FloatingRow::busy)
    }

    /// Never narrower than `width`, so a picker over short labels keeps
    /// width for its field and hints.
    #[must_use]
    pub fn with_min_width(mut self, width: f64) -> Self {
        self.set_min_width(width);
        self
    }

    /// See [`Self::with_min_width`].
    pub fn set_min_width(&mut self, width: f64) {
        self.min_width = width.max(0.0);
    }

    /// Keep a band `height` tall at the top of the panel, above the rows, for its owner to
    /// paint in ([`Self::header_rect`]).
    pub fn set_header(&mut self, height: f64) {
        self.header = height.max(0.0);
    }

    /// The header band ([`Self::set_header`]) inside the panel, inset like the rows.
    pub fn header_rect(&self) -> Option<Rect> {
        if self.header <= 0.0 {
            return None;
        }
        let panel = self.rect()?;
        let m = &self.metrics;
        Some(Rect::new(
            panel.x0 + m.inset,
            panel.y0 + m.inset,
            panel.x1 - m.inset,
            panel.y0 + m.inset + self.header,
        ))
    }

    /// Set the rows' labels in `role` (a code completion's labels are Code).
    #[must_use]
    pub fn with_text_role(mut self, role: TextRole) -> Self {
        self.role = role;
        self
    }

    /// Rows beyond this scroll instead of growing the panel.
    #[must_use]
    pub fn with_max_visible(mut self, rows: usize) -> Self {
        self.max_visible = rows.max(1);
        self
    }

    /// Rows taller than `height` together scroll instead of growing the
    /// panel; `None` leaves only [`Self::with_max_visible`].
    pub fn set_max_height(&mut self, height: Option<f64>) {
        self.max_height = height;
        self.place_scroll();
    }

    /// No row shorter than `height`: a touch target on a coarse pointer.
    pub fn set_min_row_height(&mut self, height: f64) {
        self.min_row = height.max(0.0);
        self.metrics.row = self.metrics.row.max(self.min_row);
        self.resolve_heights();
    }

    /// Pin every row's height over the theme's (`None` derives it from the label's line).
    pub fn set_row_height(&mut self, height: Option<f64>) {
        self.pinned_row = height;
        if let Some(height) = height {
            self.metrics.row = height.max(self.min_row);
        }
        self.resolve_heights();
    }

    /// Show a bar beside the rows while they overflow, which a drag of its
    /// thumb scrolls as every bar does.
    #[must_use]
    pub fn with_scrollbar(mut self) -> Self {
        self.scroll = ScrollViewport::vertical();
        self
    }

    /// Keep the bar over the rows' edge instead of beside them (a menu).
    pub fn set_overlaid_bars(&mut self) {
        self.scroll = ScrollViewport::vertical().with_overlaid_bars();
    }

    /// Set the rows' label role; see [`Self::with_text_role`].
    pub fn set_text_role(&mut self, role: TextRole) {
        self.role = role;
    }

    /// The theme the geometry came from.
    #[must_use]
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// The geometry of the latest paint (stock before it).
    #[must_use]
    pub fn metrics(&self) -> &FloatingMetrics {
        &self.metrics
    }

    /// Take `theme`'s geometry now, before a paint measures the labels, so
    /// rows are hit where they will be drawn.
    pub fn set_theme(&mut self, theme: &Theme) {
        let two_line = self.rows.iter().any(FloatingRow::two_line);
        self.metrics = FloatingMetrics::of(theme, self.role, two_line);
        if self.docked {
            self.metrics.row = self
                .metrics
                .row
                .max(f64::from(theme.tokens.metrics.panel_row_height));
        }
        if let Some(pinned) = self.pinned_row {
            self.metrics.row = pinned;
        }
        self.metrics.row = self.metrics.row.max(self.min_row);
        keep_theme(&mut self.theme, theme);
        self.resolve_heights();
    }

    /// Each row's height from the geometry and the floor. The floor is a target's: a row a
    /// person presses (or whose cells they press) is never shorter, while a rule or a caption,
    /// which nobody presses, keeps its own height.
    fn resolve_heights(&mut self) {
        let m = self.metrics;
        let min = self.min_row;
        self.heights = self
            .rows
            .iter()
            .map(|row| {
                let height = row.height(&m);
                if row.pickable() || row.cell_count() > 0 {
                    height.max(min)
                } else {
                    height
                }
            })
            .collect();
        self.place_scroll();
    }

    /// Replace the rows. The same rows again leave the list as it is: scrolled
    /// where the person scrolled it and its width measured. Otherwise the armed
    /// row stays armed while it is still there — by its key where its rows carry
    /// one, so a row that moved keeps the person's selection — and the status
    /// line clears once rows arrive.
    pub fn set_rows(&mut self, rows: Vec<R>) {
        if self.rows.len() == rows.len() && self.rows.iter().zip(&rows).all(|(a, b)| a.same(b)) {
            return;
        }
        let armed = self
            .highlight
            .and_then(|at| self.rows.get(at))
            .and_then(|row| row.keeps().map(str::to_owned));
        self.rows = rows;
        self.measured = None;
        self.heights.clear();
        if !self.rows.is_empty() {
            self.status = None;
            self.arriving = None;
        }
        match armed.and_then(|key| {
            self.rows
                .iter()
                .position(|row| row.keeps() == Some(key.as_str()))
        }) {
            Some(at) => self.highlight = Some(at).filter(|&at| self.rows[at].pickable()),
            None => self.keep_highlight(),
        }
        self.resolve_heights();
        self.reveal();
    }

    /// The rows, in order.
    #[must_use]
    pub fn rows(&self) -> &[R] {
        &self.rows
    }

    fn keep_highlight(&mut self) {
        if self
            .highlight
            .is_some_and(|h| self.rows.get(h).is_none_or(|row| !row.pickable()))
        {
            self.highlight = None;
        }
    }

    /// The armed row's index.
    #[must_use]
    pub fn highlight(&self) -> Option<usize> {
        self.highlight
    }

    #[must_use]
    pub fn highlighted(&self) -> Option<&R> {
        self.highlight.and_then(|i| self.rows.get(i))
    }

    /// Arm row `index` (`None` disarms) and scroll it into view.
    pub fn set_highlight(&mut self, index: Option<usize>) {
        self.set_highlight_in_place(index);
        self.reveal();
    }

    /// Arm row `index` where it stands, without scrolling it into view: the pointer picked
    /// the row it is over.
    pub fn set_highlight_in_place(&mut self, index: Option<usize>) {
        self.highlight = index.filter(|&i| self.rows.get(i).is_some_and(FloatingRow::pickable));
    }

    /// Track the pointer for the hover lift (`None` for off the rows), without arming or
    /// scrolling anything.
    pub fn set_hover(&mut self, index: Option<usize>) {
        self.hover = index.filter(|&i| i < self.rows.len());
    }

    /// The armed cell, of a row that offers cells.
    #[must_use]
    pub fn cell(&self) -> usize {
        self.cell
    }

    pub fn set_cell(&mut self, cell: usize) {
        self.cell = cell;
    }

    /// Draw row `index` armed beside the armed one (`None` clears it): the row that leads
    /// elsewhere, as a menu's open submenu parent.
    pub fn set_marked(&mut self, index: Option<usize>) {
        self.marked = index.filter(|&i| i < self.rows.len());
    }

    /// The row drawn armed beside the armed one.
    #[must_use]
    pub fn marked(&self) -> Option<usize> {
        self.marked
    }

    /// The whole rows in view, at least one.
    fn rows_in_view(&self) -> usize {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a non-negative count of rows in view, floored"
        )]
        let rows = (self.view_height() / self.metrics.row.max(1.0)).floor() as usize;
        rows.max(1)
    }

    /// Arm the row a page (the rows in view) further on or back, stopping at the ends: Page
    /// Down and Page Up.
    pub fn page(&mut self, forward: bool) {
        let pickable: Vec<usize> = (0..self.rows.len())
            .filter(|&i| self.rows[i].pickable())
            .collect();
        let (Some(&first), Some(&last)) = (pickable.first(), pickable.last()) else {
            return;
        };
        let step = self.rows_in_view().saturating_sub(1).max(1);
        let from = self.highlight.unwrap_or(if forward { first } else { last });
        let target = if forward {
            from.saturating_add(step)
        } else {
            from.saturating_sub(step)
        };
        let next = if forward {
            pickable
                .iter()
                .copied()
                .find(|&i| i >= target)
                .unwrap_or(last)
        } else {
            pickable
                .iter()
                .rev()
                .copied()
                .find(|&i| i <= target)
                .unwrap_or(first)
        };
        self.set_highlight(Some(next));
    }

    /// Arm the next (or previous) row, wrapping at both ends.
    pub fn move_highlight(&mut self, forward: bool) {
        self.step_highlight(forward, true);
    }

    /// Arm the next (or previous) row; at either end wrap round, or stay there without
    /// `wrap` (a chooser's list).
    pub fn step_highlight(&mut self, forward: bool, wrap: bool) {
        let next = step_pickable(self.rows.len(), self.highlight, forward, wrap, |i| {
            self.rows.get(i).is_some_and(FloatingRow::pickable)
        });
        if next.is_some() {
            self.set_highlight(next);
        }
    }

    /// A line shown while there are no rows ("Searching…", "No matches"); `None` clears it.
    pub fn set_status(&mut self, status: Option<String>) {
        if self.status != status {
            self.status = status;
            self.measured = None;
        }
    }

    /// Rows are on their way, with `clock`'s timing (asked when, from
    /// where): the framework's placeholder stands where the first will be.
    /// `None` once they are in, or nothing is asked.
    pub fn set_arriving(&mut self, clock: Option<tilo_ui_base::arriving::ArrivalClock>) {
        self.arriving = clock;
    }

    /// The timing of the rows on their way, for an owner that names them.
    #[must_use]
    pub fn arriving(&self) -> Option<&tilo_ui_base::arriving::ArrivalClock> {
        self.arriving.as_ref()
    }

    /// Whether rows are on their way.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.arriving.is_some()
    }

    fn arriving_step(
        &self,
        now: tilo_process_services::time::Instant,
    ) -> Option<tilo_ui_base::arriving::Step> {
        self.rows
            .is_empty()
            .then_some(self.arriving.as_ref())
            .flatten()
            .map(|clock| clock.step(now))
    }

    /// When the placeholder steps on next.
    pub fn next_arriving_step(
        &self,
        now: tilo_process_services::time::Instant,
    ) -> Option<tilo_process_services::time::Instant> {
        if !self.rows.is_empty() {
            return None;
        }
        self.arriving.as_ref()?.next_step_at(now)
    }

    /// Whether the placeholder stepped on since the last paint.
    pub fn arriving_moved(&self) -> bool {
        self.arriving_step(tilo_ui_base::motion::frame_now()) != self.drawn_step
    }

    /// The rect the list opens from (a field, or the caret's line).
    pub fn set_anchor(&mut self, anchor: Rect) {
        self.anchor = anchor;
        self.place_scroll();
    }

    /// The rect the list opens from.
    #[must_use]
    pub fn anchor(&self) -> Rect {
        self.anchor
    }

    /// The bounds the list stays inside, normally the window.
    pub fn set_viewport(&mut self, viewport: Rect) {
        self.viewport = Some(viewport);
        self.place_scroll();
    }

    /// Whether there is anything to show: rows, a status line, a header band or rows on
    /// their way.
    #[must_use]
    pub fn has_content(&self) -> bool {
        !self.rows.is_empty()
            || self.status.is_some()
            || self.arriving.is_some()
            || self.header > 0.0
    }

    /// Clear rows, status and armed row.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.heights.clear();
        self.measured = None;
        self.highlight = None;
        self.hover = None;
        self.cell = 0;
        self.scroll.set_offset(Vec2::ZERO);
        self.status = None;
        self.arriving = None;
    }

    fn reveal(&mut self) {
        let Some(h) = self.highlight else {
            return;
        };
        if self.rect().is_none() {
            return;
        }
        self.place_scroll();
        let mut top = self.row_top(h);
        if self.rows.get(h).is_some_and(FloatingRow::reveals_lead) {
            for index in (0..h).rev() {
                if self.rows[index].pickable() {
                    break;
                }
                top -= self.heights.get(index).copied().unwrap_or(0.0);
            }
        }
        self.scroll.scroll_into_view(Rect::new(
            0.0,
            top,
            0.0,
            top + self.heights.get(h).copied().unwrap_or(self.metrics.row),
        ));
    }

    /// The height of every row together.
    #[must_use]
    pub fn content_height(&self) -> f64 {
        self.heights.iter().sum()
    }

    /// Where row `index` starts below the first row.
    #[must_use]
    pub fn row_top(&self, index: usize) -> f64 {
        self.heights.iter().take(index).sum()
    }

    fn view_height(&self) -> f64 {
        let m = &self.metrics;
        if self.rows.is_empty() {
            return m.row;
        }
        let mut height = self
            .content_height()
            .min(tilo_ui_base::num::f64_of_usize(self.max_visible) * m.row);
        if let Some(max) = self.max_height {
            height = height.min(max.max(m.row));
        }
        if let Some(viewport) = self.viewport.filter(|_| !self.docked) {
            use PopoverSide::{Above, Below};
            let spare = [Above, Below]
                .into_iter()
                .map(|side| floating_surface::anchored_extent(self.anchor, side, m.gap, viewport))
                .fold(0.0, f64::max);
            height = height.min((spare - 2.0 * m.inset - self.header).max(0.0));
        }
        height
    }

    fn rows_area(&self, panel: Rect) -> Rect {
        let inset = R::rows_inset(&self.metrics, panel);
        let y1 = (panel.y1 - inset.y).max(panel.y0);
        Rect::new(
            panel.x0 + inset.x,
            (panel.y0 + inset.y + self.header).min(y1),
            (panel.x1 - inset.x).max(panel.x0),
            y1,
        )
    }

    /// Give the rows' scroll region its box, how tall the rows are, and the step a wheel
    /// line takes (one row).
    pub fn place_scroll(&mut self) {
        let Some(panel) = self.rect() else {
            return;
        };
        let area = self.rows_area(panel);
        self.scroll.set_viewport(area, &self.theme);
        self.scroll
            .set_content_size(area.width(), self.content_height());
        self.scroll.set_line_step(self.metrics.row);
    }

    /// The panel's size for the rows as measured, which is what a host that places the list
    /// by hand needs before it paints once.
    #[must_use]
    pub fn wanted_size(&self) -> (f64, f64) {
        let m = &self.metrics;
        let height = self.view_height() + 2.0 * m.inset + self.header;
        let width = self
            .anchor
            .width()
            .max(self.content_width)
            .max(self.min_width);
        (width, height)
    }

    /// Put the panel where a host placed it, keeping the rows inside: a host
    /// that places the list by the rules of its own surface (a menu beside a
    /// control it must not cover) measures with [`Self::measure`], places,
    /// and hands the rect over here.
    pub fn set_rect(&mut self, rect: Rect) {
        self.placed = Some(rect);
        self.place_scroll();
    }

    /// The panel's rect: under the anchor, or above it when there is more height there,
    /// inside the viewport.
    #[must_use]
    pub fn rect(&self) -> Option<Rect> {
        if !self.has_content() {
            return None;
        }
        let m = &self.metrics;
        let height = self.view_height() + 2.0 * m.inset + self.header;
        let viewport = self
            .viewport
            .unwrap_or(Rect::new(-1.0e6, -1.0e6, 1.0e6, 1.0e6));
        if let Some(placed) = self.placed {
            return Some(placed);
        }
        if self.docked {
            let y1 = self.anchor.y0 - m.gap;
            let y0 = (y1 - height).max(viewport.y0);
            return Some(Rect::new(viewport.x0, y0, viewport.x1, y1));
        }
        let width = self
            .anchor
            .width()
            .max(self.content_width)
            .max(self.min_width)
            .min(viewport.width().max(1.0));
        Some(
            floating_surface::place_aligned(
                self.anchor,
                (width, height),
                self.side,
                self.align,
                m.gap,
                viewport,
            )
            .0,
        )
    }

    fn rows_box(&self) -> Rect {
        self.scroll.content_rect()
    }

    fn row_in(&self, index: usize) -> Rect {
        let top = self.row_top(index);
        let height = self.heights.get(index).copied().unwrap_or(self.metrics.row);
        Rect::new(0.0, top, self.rows_box().width(), top + height)
    }

    /// The rows at least partly in view.
    pub fn in_view(&self) -> Range<usize> {
        let offset = self.scroll.offset().y;
        let shown = self.rows_box().height();
        let (from, to) = (offset, offset + shown);
        let first = (0..self.rows.len()).find(|&i| self.row_top(i) + self.heights[i] > from);
        let last = (0..self.rows.len()).rev().find(|&i| self.row_top(i) < to);
        match (first, last) {
            (Some(first), Some(last)) => first..last.saturating_add(1),
            _ => 0..0,
        }
    }

    /// Where row `index` is drawn in host coordinates, on screen or scrolled past the
    /// panel's edge: a reader of the list finds it there rather than nowhere.
    pub fn row_bounds(&self, index: usize) -> Option<Rect> {
        if index >= self.rows.len() {
            return None;
        }
        let shown = self.rows_box();
        Some(self.row_in(index) + (shown.origin().to_vec2() - self.scroll.offset()))
    }

    /// The part of row `index` in view, in host coordinates.
    pub fn row_rect(&self, index: usize) -> Option<Rect> {
        let shown = self.rows_box();
        let clipped = self.row_bounds(index)?.intersect(shown);
        (!shown.is_zero_area() && clipped.height() > 0.0).then_some(clipped)
    }

    /// The row under `point`, pickable or not.
    pub fn row_at_point(&self, point: Point) -> Option<usize> {
        let shown = self.rows_box();
        if !shown.contains(point) || self.rows.is_empty() {
            return None;
        }
        let y = point.y - shown.y0 + self.scroll.offset().y;
        let index = (0..self.rows.len()).rev().find(|&i| self.row_top(i) <= y)?;
        (y < self.row_top(index) + self.heights.get(index).copied().unwrap_or(0.0)).then_some(index)
    }

    /// The pickable row under `point`.
    #[must_use]
    pub fn row_at(&self, point: Point) -> Option<usize> {
        self.row_at_point(point)
            .filter(|&i| self.rows[i].pickable())
    }

    /// Arm the row under `point`, as a pointer on a menu does, without scrolling a row half
    /// in view.
    pub fn arm_at(&mut self, point: Point) -> bool {
        match self.row_at(point) {
            Some(index) if self.highlight != Some(index) => {
                self.highlight = Some(index);
                true
            }
            _ => false,
        }
    }

    /// Track the pointer for the hover lift; returns whether it changed.
    pub fn hover_at(&mut self, point: Point) -> bool {
        let hover = self.row_at(point);
        let changed = hover != self.hover;
        self.hover = hover;
        changed
    }

    /// Scroll by `rows` (positive scrolls down), within the rows.
    pub fn scroll_by(&mut self, rows: i32) {
        self.scroll_px(f64::from(rows) * self.metrics.row);
    }

    /// Scroll by `dy` pixels (positive scrolls down), within the rows.
    pub fn scroll_px(&mut self, dy: f64) {
        self.scroll.scroll_by(Vec2::new(0.0, dy));
    }

    /// Scroll by `delta` (positive scrolls down), within the rows.
    pub fn scroll_delta(&mut self, delta: Vec2) -> bool {
        self.scroll.scroll_by(delta)
    }

    /// How far the rows can scroll.
    #[must_use]
    pub fn max_scroll_offset(&self) -> f64 {
        self.scroll.max_offset().y
    }

    /// Whether the rows are taller than their box.
    #[must_use]
    pub fn overflows(&self) -> bool {
        self.scroll.overflows_vertically()
    }

    /// Scroll the rows back to their start.
    pub fn reset_scroll(&mut self) {
        self.scroll.set_offset(Vec2::ZERO);
    }

    /// How far the rows are scrolled, in pixels.
    #[must_use]
    pub fn scroll_offset(&self) -> f64 {
        self.scroll.offset().y
    }

    /// Whether the rows' bar is held, hovered or has the pointer on it.
    #[must_use]
    pub fn is_scrollbar_active(&self) -> bool {
        self.scroll.is_bar_active()
    }

    /// Whether the bar's thumb is being dragged: the pointer stays captured until it is
    /// released.
    #[must_use]
    pub fn is_dragging(&self) -> bool {
        self.scroll.is_dragging()
    }

    /// The pointer left the window: the bar shows no hover, and a held thumb is let go (the
    /// window reports no release for it).
    pub fn pointer_left(&mut self) {
        self.scroll.cancel_interaction();
    }

    /// Whether the rows' scroll is animating: a glide after a flick, or the bar fading in
    /// or out.
    #[must_use]
    pub fn needs_animation_frame(&self) -> bool {
        self.scroll.needs_animation_frame(&self.theme)
    }

    /// Step the scroll's animation to this frame; returns whether a glide moved the rows.
    pub fn advance(&mut self) -> bool {
        self.scroll.advance()
    }

    /// A press on the rows' bar: it grabs or pages it, answered in `on_bar` apart from the
    /// context's own handled flag (a host that routed the press here may have marked it
    /// already).
    pub fn press_bar(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
        on_bar: &mut bool,
    ) -> bool {
        self.place_scroll();
        self.scroll.handle_window_event(
            event,
            ctx.scale_factor,
            ctx.modifiers.state(),
            on_bar,
            &self.theme,
        )
    }

    /// Forward `event` to the rows' scroll region: the wheel over the rows,
    /// a press on their bar, a drag of its thumb. `ctx.handled` says whether
    /// the region took it; the return value is whether the scroll changed
    /// (a repaint, not consumed input).
    pub fn scroll_event(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        if self.rect().is_none() {
            return false;
        }
        self.place_scroll();
        self.scroll.handle_event(event, ctx, &self.theme)
    }

    /// One row's height.
    #[must_use]
    pub fn row_height(&self) -> f64 {
        self.metrics.row
    }

    /// The inset the rows keep from the panel's edge on every side.
    #[must_use]
    pub fn row_inset(&self) -> f64 {
        self.metrics.inset
    }

    /// The height of row `index`.
    #[must_use]
    pub fn row_height_at(&self, index: usize) -> f64 {
        self.heights.get(index).copied().unwrap_or(0.0)
    }

    /// The rows' bar thumb and track, for a test outside this crate.
    #[cfg(any(test, feature = "test-support"))]
    pub fn scrollbar_thumb_for_tests(&self) -> Option<(Rect, Rect)> {
        self.scrollbar_thumb()
    }

    /// The rows' bar thumb and track.
    #[cfg(any(test, feature = "test-support"))]
    pub fn scrollbar_thumb(&self) -> Option<(Rect, Rect)> {
        self.scroll.vertical_thumb(&self.theme)
    }

    /// The width every row needs, as the next paint will: a host that
    /// places a list by hand measures before it has painted once.
    pub fn measure(&mut self, text: &mut TextRenderer, theme: &Theme) {
        self.set_theme(theme);
        if self.placed.is_some() {
            return;
        }
        let style = theme.text(self.role);
        if self
            .measured
            .as_ref()
            .is_some_and(|key| key.holds(&style, &self.metrics, text))
        {
            return;
        }
        let widest = self
            .rows
            .iter()
            .map(|row| row.content_width(&self.metrics, self.role, text, theme))
            .fold(0.0, f64::max);
        let status = self.status.as_ref().map_or(0.0, |status| {
            f64::from(text.measure_style(status, None, &style).0)
                + self.metrics.icon
                + self.metrics.spacing
        });
        self.content_width =
            (widest.max(status) + 2.0 * (self.metrics.pad + self.metrics.inset)).ceil();
        self.measured = Some(WidthKey {
            style,
            metrics: self.metrics,
            epoch: std::sync::Arc::clone(text.layout_epoch()),
            text_scale: text.text_scale(),
        });
    }

    /// Whether the rows' width is measured already, by a paint or a layout: placing the
    /// list again measures nothing.
    #[must_use]
    pub fn is_measured(&self) -> bool {
        self.measured.is_some()
    }

    /// Forget the measured width, so the next paint or layout measures the rows again: the
    /// theme's type changed under them.
    pub fn forget_width(&mut self) {
        self.measured = None;
    }

    /// The panel's radius: one row alone is concentric with it.
    pub fn panel_radius(&self, theme: &Theme) -> f64 {
        let single =
            self.header <= 0.0 && self.rows.iter().filter(|row| row.alone_row()).count() == 1;
        if single {
            floating_surface::single_row_radius(theme)
        } else {
            floating_surface::radius(theme)
        }
    }

    /// Paint the list in the window's top layer.
    pub fn paint(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
    ) {
        self.paint_holding(
            scene,
            transform,
            text,
            theme,
            tilo_ui_base::motion::Pose::REST,
        );
    }

    /// [`Self::paint`], its rows drawn under `rows` over the panel: an arriving menu's rows come
    /// in once its panel is opaque ([`tilo_ui_base::motion::Appear::contents`]).
    pub fn paint_holding(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
        rows: tilo_ui_base::motion::Pose,
    ) {
        self.measure(text, theme);
        let Some(target) = self.rect() else {
            return;
        };
        self.place_scroll();
        let now = tilo_ui_base::motion::frame_now();
        let shown = if self.placed.is_some() {
            target.height()
        } else {
            self.height.follow(
                target.height(),
                theme.motion(),
                tilo_ui_base::motion::input_source(),
                now,
            );
            self.height.get(now).clamp(0.0, target.height())
        };
        let above = target.y1 <= self.anchor.y0 + 0.5;
        let panel = if above {
            Rect::new(target.x0, target.y1 - shown, target.x1, target.y1)
        } else {
            Rect::new(target.x0, target.y0, target.x1, target.y0 + shown)
        };
        if let Some(settles) = self.height.settles_at() {
            tilo_ui_base::motion::want_frames_until(settles);
        }
        let radius = self.panel_radius(theme);
        floating_surface::paint_rounded(scene, transform, panel, radius, theme);
        rows.paint(scene, transform, panel, |scene, transform| {
            self.paint_rows_in(scene, transform, text, theme, panel);
        });
    }

    /// Paint the rows alone, into a panel the host draws itself ([`Self::set_rect`] placed
    /// them): a card that already has its ground, edge and shadow.
    pub fn paint_rows(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
    ) {
        self.measure(text, theme);
        let Some(panel) = self.rect() else {
            return;
        };
        self.place_scroll();
        self.paint_rows_in(scene, transform, text, theme, panel);
    }

    fn paint_rows_in(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
        panel: Rect,
    ) {
        let now = tilo_ui_base::motion::frame_now();
        let m = self.metrics;
        let radius = self.panel_radius(theme);
        self.drawn_step = self.arriving_step(now);
        let columns = R::columns(&self.rows);
        if self.rows.is_empty() {
            self.paint_placeholder(scene, transform, text, theme, panel);
            return;
        }
        let clip = self.scroll.content_rect().intersect(self.rows_area(panel));
        let content = self.scroll.content_transform(transform);
        scene.push_layer(Fill::NonZero, BlendMode::default(), 1.0, transform, &clip);
        let mut busy_at = None;
        for index in self.in_view() {
            let Some(item) = self.rows.get(index) else {
                continue;
            };
            let rect = self.row_in(index);
            let busy = item.busy();
            let state = RowState {
                index,
                armed: self.highlight == Some(index),
                marked: self.marked == Some(index),
                hovered: self.hover == Some(index),
                cell: self.cell,
                metrics: m,
                role: self.role,
                radius,
                columns: &columns,
            };
            let mut ctx = PaintCtx::new(scene, content, text, theme);
            let end = item.paint(&mut ctx, rect, state);
            if busy && let Some(end) = end {
                busy_at = Some((rect, end));
            }
        }
        if let Some((rect, end)) = busy_at {
            let side = f64::from(theme.text(TextRole::Caption).line_height_px());
            let x = end + m.spacing;
            self.spinner.set_rect(Rect::new(
                x,
                rect.center().y - side / 2.0,
                x + side,
                rect.center().y + side / 2.0,
            ));
            DrawChild::draw_child(
                &mut self.spinner,
                scene,
                content,
                text,
                theme,
                &tilo_ui_base::presence::PresenceCtx::default().draw_env(),
            );
            if theme.motion().loops() {
                tilo_ui_base::motion::want_frames_until(
                    now + tilo_process_services::time::Duration::from_millis(100),
                );
            }
        }
        scene.pop_layer();
        self.scroll.note_shown(transform, theme);
        self.scroll.paint_bars(scene, transform, theme);
    }

    fn paint_placeholder(
        &self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
        panel: Rect,
    ) {
        let m = self.metrics;
        let area = self.rows_area(panel);
        let x = area.x0 + m.pad;
        if let Some(clock) = &self.arriving {
            let mut ctx = PaintCtx::new(scene, transform, text, theme);
            let line = ctx.line_box(self.role);
            let slot = Rect::new(
                x,
                area.center().y - line / 2.0,
                area.x1 - m.pad,
                area.center().y + line / 2.0,
            );
            crate::widget::arrival_face::ArrivalFace::new(
                Some(crate::widget::arrival_face::TextLines::new(1)),
                clock,
                tilo_ui_base::motion::frame_now(),
            )
            .paint(&mut ctx, slot);
            return;
        }
        let Some(status) = &self.status else {
            return;
        };
        let style = theme.text(self.role);
        let shown = text.elide_to_width_style(
            status,
            tilo_ui_base::num::f32_of_f64((area.x1 - m.pad - x).max(0.0)),
            &style,
        );
        let (_, h) = text.measure_style(&shown, None, &style);
        text.draw_style(
            scene,
            &shown,
            theme.text_dim,
            transform.pre_translate(Vec2::new(x, area.center().y - f64::from(h) / 2.0)),
            None,
            &style,
        );
    }

    /// The status line the list shows, if any.
    #[must_use]
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }
}
