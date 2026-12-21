//! `Popover`: the one anchored floating Panel.

use std::collections::HashMap;

use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use vello::kurbo::{Affine, Point, Rect, Vec2};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use crate::widget::autocomplete::{Suggestion, SuggestionList};
use crate::widget::floating_surface;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::{widget::AppModel, widget::ModelPath, widget::TaffyTreeExt, widget::Widget};

/// Side of the anchor a popover prefers to open on. It flips to the
/// opposite side when the window is too small there; see
/// [`Popover::resolved_side`].
pub use crate::widget::floating_surface::PopoverSide;

pub use crate::widget::floating_surface::PanelAlign;
use tilo_ui_base::widget::DrawChild;

#[derive(Clone, Copy, Debug, Default)]
#[tilo_ui_base::component::not_a_component(part, "a popover with no body of its own")]
pub struct NoContent;

impl Widget for NoContent {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        _node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        taffy.leaf_node(Style::default())
    }

    fn name(&self) -> &'static str {
        "NoContent"
    }
}

#[derive(Clone, Debug, Default)]
struct Options {
    items: Vec<String>,
    /// Row the keyboard / pointer highlight sits on.
    highlighted: usize,
    selected: Option<usize>,
    /// The row the person just chose, drained by `take_selection`.
    pending: Option<usize>,
}

/// Narrower than this, a panel that stands as a sheet in a narrow window
/// ([`Popover::set_sheet_when_narrow`]) does: the width a phone holds a list on, where a panel
/// under its button is too small to be one.
pub const SHEET_WIDTH: f64 = 480.0;

/// Where the first primary button in `content` stands, as it is laid out: a panel's main answer,
/// a destructive one where what it does Undo does not bring back.
fn primary_button(content: &dyn Widget) -> Option<Rect> {
    use crate::widget::ButtonRole;
    let mut pending: Vec<&dyn Widget> = vec![content];
    while let Some(widget) = pending.pop() {
        if let Some(button) = widget
            .as_any()
            .and_then(|any| any.downcast_ref::<crate::widget::Button>())
            && matches!(
                button.role_of(),
                ButtonRole::Primary | ButtonRole::Destructive
            )
        {
            return Some(widget.get_rect());
        }
        // Children first in the order they stand.
        pending.extend(widget.children().into_iter().rev());
    }
    None
}

/// Mark the main answer of `content` ([`primary_button`]) as the control an opening panel's
/// keyboard starts on, and clear the mark from every other button: what a press at the answer
/// under the panel does is what Enter does. The control a view marked
/// ([`crate::widget::Button::with_default_focus`]) still wins over it.
fn mark_main_answer(content: &mut dyn Widget) {
    use crate::widget::ButtonRole;
    fn walk(widget: &mut dyn Widget, marked: &mut bool) {
        if let Some(button) = widget
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<crate::widget::Button>())
        {
            let main = !*marked
                && matches!(
                    button.role_of(),
                    ButtonRole::Primary | ButtonRole::Destructive
                );
            button.set_main_answer(main);
            *marked |= main;
        }
        for child in widget.children_mut() {
            walk(child, marked);
        }
    }
    let mut marked = false;
    walk(content, &mut marked);
}

/// An anchored floating Panel holding an option menu or any content widget.
/// See the module docs for the contract.
#[tilo_ui_base::component::not_a_component(
    part,
    "the panel `ui.Popover` is built from, around the view's content"
)]
pub struct Popover<C: Widget = NoContent> {
    content: C,
    panel: PopoverPanel,
}

/// Everything a [`Popover`] is but its content: the panel, its placement and
/// an option menu, compiled once whatever the content is.
struct PopoverPanel {
    options: Option<Options>,
    /// The rows of an option menu: the one list every menu of rows is
    /// ([`SuggestionList`]), beside the anchor with its own panel,
    /// scroll and motion.
    menu: SuggestionList,
    label: Option<String>,
    open: bool,
    anchor: Rect,
    /// A point the panel stands its main answer on ([`Popover::set_aim`]): where a press raised
    /// it, so pressing again there answers it.
    aim: Option<Point>,
    side: PopoverSide,
    resolved_side: PopoverSide,
    fallback_side: Option<PopoverSide>,
    /// Descriptive paint this panel should avoid when an alternate placement
    /// genuinely fits. It never changes the anchor or hit testing.
    avoid: Option<Rect>,
    align: PanelAlign,
    /// Bounds the panel stays inside. `None` uses the window the top layer
    /// paints over.
    viewport: Option<Rect>,
    /// Prefer retaining the complete panel over preserving anchor separation
    /// when neither side has enough height. Ordinary menus keep their policy.
    confine_to_viewport: bool,
    /// The widest the panel's body may be, however wide the window: a list it
    /// holds reads as a list, not as a page across the window. `None` bounds it
    /// only by the width the window leaves.
    max_width: Option<f64>,
    /// Stand at the bottom edge, as wide as the window, while the window is
    /// narrow ([`SHEET_WIDTH`]): a sheet, as a phone shows one, rather than a
    /// panel hanging under its button where a narrow window cannot fit
    /// one.
    sheet_when_narrow: bool,
    presented: Option<Rect>,
    /// The panel, resolved by [`Popover::place`] (also run by layout and paint).
    rect: Rect,
    /// Closing itself, published as the popover's close control
    /// ([`Popover::on_dismiss`]).
    dismiss: Option<super::dismissal::Dismissal>,
    last_cursor: Point,
    layout_theme: Theme,
    detached: Option<floating_surface::DetachedContent>,
    /// The content's node in the host's tree, once a host has built it: a
    /// field in it then takes focus like any other.
    host_content: Option<NodeId>,
    content_size: (f64, f64),
    content_origin: Point,
    /// The host must place the content again.
    stale: bool,
    /// Its coming from the anchor and going back (`motion::Appear`).
    appear: tilo_ui_base::motion::Appearing,
    drawn: tilo_ui_base::motion::Pose,

    /// Input or a new document value changed what this widget paints: it
    /// repaints once, and rests after the frame draws it.
    dirty: bool,
}

impl Default for Popover {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: Widget> Popover<C> {
    fn with_body(content: C, options: Option<Options>) -> Self {
        Self {
            content,
            panel: PopoverPanel {
                dirty: true,
                options,
                menu: SuggestionList::new(),
                label: None,
                open: false,
                anchor: Rect::ZERO,
                aim: None,
                side: PopoverSide::Below,
                resolved_side: PopoverSide::Below,
                fallback_side: None,
                avoid: None,
                align: PanelAlign::Leading,
                viewport: None,
                confine_to_viewport: false,
                max_width: None,
                sheet_when_narrow: false,
                presented: None,
                rect: Rect::ZERO,
                dismiss: None,
                last_cursor: Point::ZERO,
                layout_theme: Theme::dark(),
                detached: None,
                host_content: None,
                content_size: (0.0, 0.0),
                content_origin: Point::ZERO,
                stale: false,
                appear: tilo_ui_base::motion::Appearing::closed(),
                drawn: tilo_ui_base::motion::Pose::REST,
            },
        }
    }

    /// Line the panel up with the anchor's trailing edge instead of its
    /// leading edge: a popover from a button at the end of a header row.
    #[must_use]
    pub fn aligned(mut self, align: PanelAlign) -> Self {
        self.panel.align = align;
        self
    }

    /// Keep a panel that fits the viewport entirely on screen, with the shared theme edge
    /// margin, even when neither side of its anchor fits.
    #[must_use]
    pub fn confined_to_viewport(mut self) -> Self {
        self.panel.confine_to_viewport = true;
        self
    }

    /// A closed popover showing `content` next to `anchor`.
    pub fn with_content(content: C) -> Self {
        Self::with_body(content, None)
    }

    /// Anchor the panel to `anchor` (window coordinates).
    #[must_use]
    pub fn anchored(mut self, anchor: Rect) -> Self {
        self.panel.anchor = anchor;
        self
    }

    /// Prefer opening on `side` of the anchor (default [`PopoverSide::Below`]).
    #[must_use]
    pub fn side(mut self, side: PopoverSide) -> Self {
        self.panel.side = side;
        self.panel.resolved_side = side;
        self
    }

    /// Try this axis when the ordinary preferred/opposite placement would cover `avoid`.
    #[must_use]
    pub fn fallback_side(mut self, side: PopoverSide) -> Self {
        self.panel.fallback_side = Some(side);
        self
    }

    #[must_use]
    pub fn open(mut self, open: bool) -> Self {
        self.panel.open = open;
        self.panel.appear.snap(open);
        self
    }

    /// Called when the popover closes itself: Escape, or a click outside.
    #[must_use]
    pub fn on_dismiss<F: FnMut() + 'static>(mut self, f: F) -> Self {
        self.panel.set_on_dismiss(Some(Box::new(f)));
        self
    }

    /// Keep the panel inside `viewport` rather than the window.
    #[must_use]
    pub fn with_viewport(mut self, viewport: Rect) -> Self {
        self.panel.viewport = Some(viewport);
        self
    }

    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.panel.set_label(label);
        self
    }

    pub fn content(&self) -> &C {
        &self.content
    }

    pub fn content_mut(&mut self) -> &mut C {
        &mut self.content
    }

    /// Resolve the panel from the anchor, the body's size and the viewport.
    /// Callable without a paint, so a hand-drawn host or a test can hit-test
    /// right after opening.
    pub fn place(&mut self, tr: &mut TextRenderer, theme: &Theme) {
        self.panel.place(&mut self.content, tr, theme);
    }

    pub fn set_confined_to_viewport(&mut self, confine: bool) {
        self.panel.confine_to_viewport = confine;
        self.panel.stale = true;
    }

    /// Bound the panel's body to `width` logical pixels, however wide the
    /// window is.
    pub fn set_max_width(&mut self, width: f64) {
        self.panel.max_width = Some(width);
        self.panel.stale = true;
    }

    /// Stand at the window's bottom edge, as wide as the window, while the
    /// window is narrower than [`SHEET_WIDTH`].
    pub fn set_sheet_when_narrow(&mut self, sheet: bool) {
        self.panel.sheet_when_narrow = sheet;
        self.panel.stale = true;
    }

    /// Whether the panel stands as a sheet at the window's bottom edge now: a
    /// panel that prefers a sheet in a narrow window, in one.
    pub fn is_sheet(&self) -> bool {
        self.panel.is_sheet()
    }

    /// [`Popover::aligned`] after construction.
    pub fn set_align(&mut self, align: PanelAlign) {
        self.panel.dirty = true;
        self.panel.align = align;
    }

    /// Open on `side` of the anchor from now on: a panel that stands beside
    /// its subject on a wide screen and along the bottom of a narrow one.
    pub fn set_side(&mut self, side: PopoverSide) {
        self.panel.dirty = true;
        self.panel.side = side;
        self.panel.resolved_side = side;
    }

    /// Protect exact painted geometry from an optional fallback placement.
    /// This is presentation metadata, never an expanded input target.
    pub fn set_avoid(&mut self, avoid: Option<Rect>) {
        self.panel.dirty = true;
        self.panel.avoid = avoid;
    }

    /// [`Popover::on_dismiss`] after construction; `None` takes it away.
    pub fn set_on_dismiss(&mut self, f: Option<Box<dyn FnMut()>>) {
        self.panel.set_on_dismiss(f)
    }

    pub fn set_label(&mut self, label: impl Into<String>) {
        self.panel.set_label(label)
    }

    pub fn set_label_option(&mut self, label: Option<String>) {
        self.panel.set_label_option(label)
    }

    pub fn set_viewport(&mut self, viewport: Rect) {
        self.panel.dirty = true;
        self.panel.viewport = Some(viewport);
    }

    pub fn set_anchor(&mut self, anchor: Rect) {
        self.panel.set_anchor(anchor)
    }

    /// Stand the panel where a press at `aim` (window coordinates) raised it: anchored there,
    /// with its main answer, the primary button of its content, under the point, so the next
    /// press at the same spot takes it. It stays inside the window, so a point near an edge
    /// moves it only as far as the window allows. `None` anchors it as before.
    pub fn set_aim(&mut self, aim: Option<Point>) {
        if self.panel.aim == aim {
            return;
        }
        self.panel.aim = aim;
        if let Some(point) = aim {
            self.panel
                .set_anchor(Rect::from_origin_size(point, (0.0, 0.0)));
        }
        self.panel.stale = true;
        self.panel.dirty = true;
    }

    pub fn set_open(&mut self, open: bool) {
        self.panel.set_open(open)
    }

    pub fn close(&mut self) {
        self.panel.open = false;
        self.panel.appear.show(self.panel.open);
    }

    pub fn is_open(&self) -> bool {
        self.panel.open
    }

    /// The resolved panel (valid after layout, [`Popover::place`] or paint).
    pub fn rect(&self) -> Rect {
        self.panel.rect
    }

    /// The side the panel opened on: the preferred one unless the window
    /// had no height there.
    pub fn resolved_side(&self) -> PopoverSide {
        self.panel.resolved_side
    }

    pub fn contains(&self, point: Point) -> bool {
        self.panel.open && self.panel.rect.contains(point)
    }

    /// Width available to the body inside the current placement viewport.
    /// Hosts use this before measuring responsive content, not after clipping.
    pub fn available_content_width(&self, theme: &Theme) -> f32 {
        tilo_ui_base::num::f32_of_f64(
            (self.panel.area(theme).width() - 2.0 * self.panel.padding(theme))
                .floor()
                .max(0.0),
        )
    }
}

impl PopoverPanel {
    fn is_sheet(&self) -> bool {
        self.sheet_when_narrow && self.presented.is_some_and(|w| w.width() < SHEET_WIDTH)
    }

    /// The width the window leaves the panel's body: the window less the panel's padding, narrowed
    /// to its `max_width`. A sheet, and a panel with a width of its own, stand at it; a panel that
    /// names no width hugs its content and wraps it only where this is narrower.
    fn body_width(&self, theme: &Theme) -> f64 {
        let Some(window) = self.presented else {
            return 0.0;
        };
        let area = (floating_surface::panel_area(window, theme).width()
            - 2.0 * self.padding(theme))
        .max(0.0);
        if self.is_sheet() {
            area
        } else {
            area.min(self.max_width.unwrap_or(f64::INFINITY))
        }
    }

    fn set_on_dismiss(&mut self, f: Option<Box<dyn FnMut()>>) {
        self.dismiss = f.map(super::dismissal::Dismissal::own);
    }

    fn set_label(&mut self, label: impl Into<String>) {
        self.set_label_option(Some(label.into()));
    }

    fn set_label_option(&mut self, label: Option<String>) {
        self.dirty = true;
        self.label = label;
    }

    fn set_anchor(&mut self, anchor: Rect) {
        self.dirty = true;
        self.anchor = anchor;
    }

    fn set_open(&mut self, open: bool) {
        self.dirty = true;
        if open && !self.open {
            self.stale = self.host_content.is_some();
        }
        self.open = open;
        self.appear.show(self.open);
    }

    fn padding(&self, theme: &Theme) -> f64 {
        f64::from(theme.tokens.spacing.s4)
    }

    /// Where the panel may go: the given viewport, else the window the top
    /// layer last painted over (less the edge margin every floating panel
    /// keeps), else anywhere.
    fn place(&mut self, content: &mut dyn Widget, tr: &mut TextRenderer, theme: &Theme) {
        let viewport = self.area(theme);
        self.place_in(content, viewport, tr, theme);
    }

    fn area(&self, theme: &Theme) -> Rect {
        self.viewport
            .map(|viewport| {
                if self.confine_to_viewport {
                    floating_surface::panel_area(viewport, theme)
                } else {
                    viewport
                }
            })
            .or_else(|| {
                self.presented
                    .map(|window| floating_surface::panel_area(window, theme))
            })
            .unwrap_or(Rect::new(-1.0e6, -1.0e6, 1.0e6, 1.0e6))
    }

    fn place_in(
        &mut self,
        content: &mut dyn Widget,
        viewport: Rect,
        tr: &mut TextRenderer,
        theme: &Theme,
    ) {
        if self.options.is_some() {
            self.place_menu(viewport, tr, theme);
            return;
        }
        let pad = self.padding(theme);
        let (body_w, body_h) = if self.host_content.is_some() {
            self.content_size
        } else {
            let (w, h) = Self::measure_content(content, tr, theme);
            (w + 1.0, h)
        };
        let (w, h) = (body_w.ceil() + pad * 2.0, body_h.ceil() + pad * 2.0);
        if self.is_sheet() {
            let h = h.min(viewport.height());
            self.rect = floating_surface::on_device_pixels(Rect::new(
                viewport.x0,
                viewport.y1 - h,
                viewport.x1,
                viewport.y1,
            ));
            self.resolved_side = PopoverSide::Below;
            if self.host_content.is_none() {
                self.place_content(content, tr, theme);
            }
            return;
        }
        self.panel_in(viewport, (w, h), theme);
        if self.host_content.is_none() {
            self.place_content(content, tr, theme);
            // Aimed at a press: moved so its main answer stands under it.
            if let Some(moved) = self.aimed(content, theme) {
                self.rect = moved;
                self.place_content(content, tr, theme);
            }
        }
    }

    /// The option menu's panel: the rows' own list measures itself, and this
    /// places it by the same rules as any other body.
    fn place_menu(&mut self, viewport: Rect, tr: &mut TextRenderer, theme: &Theme) {
        self.menu.set_side(self.side);
        self.menu.set_align(self.align);
        self.menu
            .set_min_width(f64::from(theme.tokens.metrics.panel_width_utility) / 2.0);
        self.menu.set_viewport(viewport);
        self.menu.set_anchor(self.anchor);
        self.refresh_menu(theme, tr);
        let (w, h) = self.menu.wanted_size();
        if self.is_sheet() {
            let h = h.min(viewport.height());
            self.rect = floating_surface::on_device_pixels(Rect::new(
                viewport.x0,
                viewport.y1 - h,
                viewport.x1,
                viewport.y1,
            ));
            self.resolved_side = PopoverSide::Below;
        } else {
            self.panel_in(viewport, (w, h), theme);
        }
        self.menu.set_rect(self.rect);
    }

    /// Stand a panel of `size` beside the anchor: its side, the rect it keeps
    /// from `avoid`, the window it stays in, and the display's pixels.
    fn panel_in(&mut self, viewport: Rect, (w, h): (f64, f64), theme: &Theme) {
        let gap = f64::from(theme.tokens.spacing.s1);
        let place = |side| {
            floating_surface::place_aligned(self.anchor, (w, h), side, self.align, gap, viewport)
        };
        let confine = |rect: Rect| {
            if !self.confine_to_viewport {
                return rect;
            }
            let x = if w <= viewport.width() {
                rect.x0.clamp(viewport.x0, viewport.x1 - w)
            } else {
                rect.x0
            };
            let y = if h <= viewport.height() {
                rect.y0.clamp(viewport.y0, viewport.y1 - h)
            } else {
                rect.y0
            };
            Rect::new(x, y, x + w, y + h)
        };
        let (default_rect, default_side) = place(self.side);
        let mut chosen = (confine(default_rect), default_side);
        if let Some(avoid) = self.avoid
            && chosen.0.intersect(avoid).area() > 0.0
        {
            // The opposite side, then the fallback axis both ways (below,
            // then above): the first that fits and covers nothing protected.
            // When none does, whichever covers least of it.
            let mut least = (chosen.0.intersect(avoid).area(), chosen);
            let mut clear = false;
            for candidate_side in [
                Some(self.side.opposite()),
                self.fallback_side,
                self.fallback_side.map(PopoverSide::opposite),
            ]
            .into_iter()
            .flatten()
            {
                let (candidate, resolved) = place(candidate_side);
                let candidate = confine(candidate);
                let contained = w <= viewport.width()
                    && h <= viewport.height()
                    && viewport.contains_rect(candidate);
                if !contained {
                    continue;
                }
                let covered = candidate.intersect(avoid).area();
                if covered == 0.0 {
                    chosen = (candidate, resolved);
                    clear = true;
                    break;
                }
                if covered < least.0 {
                    least = (covered, (candidate, resolved));
                }
            }
            if !clear {
                chosen = least.1;
            }
        }
        self.rect = floating_surface::on_device_pixels(chosen.0);
        self.resolved_side = chosen.1;
    }

    /// Hand the options to the list that paints them: one row each, the one
    /// the highlight sits on, and the applied one checked.
    fn refresh_menu(&mut self, theme: &Theme, tr: &mut TextRenderer) {
        let Some(options) = &self.options else {
            return;
        };
        let rows = options
            .items
            .iter()
            .enumerate()
            .map(|(idx, label)| {
                let row = Suggestion::new(label.clone());
                if options.selected == Some(idx) {
                    row.with_checked(true)
                } else {
                    row
                }
            })
            .collect();
        self.menu.set_rows(rows);
        self.menu.set_highlight(Some(options.highlighted));
        self.menu.measure(tr, theme);
    }

    fn measure_content(
        content: &mut dyn Widget,
        tr: &mut TextRenderer,
        theme: &Theme,
    ) -> (f64, f64) {
        let available = Size {
            width: taffy::AvailableSpace::MaxContent,
            height: taffy::AvailableSpace::MaxContent,
        };
        floating_surface::DetachedContent::lay_out(content, theme, available, tr).size()
    }

    fn content_target(&self, theme: &Theme) -> Point {
        self.rect.inset(-self.padding(theme)).origin()
    }

    fn place_content(&mut self, content: &mut dyn Widget, tr: &mut TextRenderer, theme: &Theme) {
        let inner = self.rect.inset(-self.padding(theme));
        if inner.width() <= 0.0 || inner.height() <= 0.0 {
            return;
        }
        let available = Size {
            width: taffy::AvailableSpace::Definite(tilo_ui_base::num::f32_of_f64(inner.width())),
            height: taffy::AvailableSpace::Definite(tilo_ui_base::num::f32_of_f64(inner.height())),
        };
        let laid_out = floating_surface::DetachedContent::lay_out(content, theme, available, tr);
        content.apply_layout(&laid_out.taffy, laid_out.node, inner.origin());
        self.content_origin = inner.origin();
        self.detached = Some(laid_out);
    }

    fn dismiss(&mut self) {
        self.open = false;
        self.appear.show(self.open);
        if let Some(dismiss) = self.dismiss.as_mut() {
            dismiss.emit();
        }
    }

    fn options(&self) -> &Options {
        static EMPTY: Options = Options {
            items: Vec::new(),
            highlighted: 0,
            selected: None,
            pending: None,
        };
        self.options.as_ref().unwrap_or(&EMPTY)
    }

    fn options_mut(&mut self) -> &mut Options {
        self.options.get_or_insert_with(Options::default)
    }

    /// Record `idx` as the chosen option and close; out of range is ignored.
    fn choose(&mut self, idx: usize) {
        let Some(options) = self.options.as_mut() else {
            return;
        };
        if idx < options.items.len() {
            options.selected = Some(idx);
            options.highlighted = idx;
            options.pending = Some(idx);
            self.open = false;
            self.appear.show(self.open);
        }
    }

    /// Forward `event` to the content; returns whether it consumed it.
    fn forward_to_content(
        &self,
        content: &mut dyn Widget,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        floating_surface::DetachedContent::forward(
            content,
            self.host_content,
            self.detached.as_ref(),
            event,
            ctx,
        )
    }

    /// Where the panel stands so the primary button of `content`, laid out where the panel is
    /// now, has its centre on the point it is aimed at ([`Popover::set_aim`]), kept inside the
    /// window: `None` where it is aimed nowhere, holds no primary button, or stands there
    /// already.
    fn aimed(&self, content: &dyn Widget, theme: &Theme) -> Option<Rect> {
        let aim = self.aim?;
        let button = primary_button(content)?;
        let moved = self.rect + (aim - button.center());
        let area = self.area(theme);
        let (w, h) = (moved.width(), moved.height());
        let x = if w <= area.width() {
            moved.x0.clamp(area.x0, area.x1 - w)
        } else {
            area.x0
        };
        let y = if h <= area.height() {
            moved.y0.clamp(area.y0, area.y1 - h)
        } else {
            area.y0
        };
        let moved = floating_surface::on_device_pixels(Rect::new(x, y, x + w, y + h));
        (moved != self.rect).then_some(moved)
    }

    fn apply_layout(&mut self, content: &mut dyn Widget, taffy: &TaffyTree<()>, node: NodeId) {
        if let Some(hosted) = taffy
            .children(node)
            .ok()
            .and_then(|c| c.first().copied())
            .filter(|&c| Some(c) == self.host_content)
        {
            let l = taffy.layout(hosted).copied().unwrap_or_default();
            self.content_size = (f64::from(l.size.width), f64::from(l.size.height));
            let theme = self.layout_theme.clone();
            if self.open {
                tilo_ui_base::text_render::with_layout_renderer(&theme, |tr| {
                    self.place(content, tr, &theme);
                });
            }
            let at = |target: Point| {
                Point::new(
                    target.x - f64::from(l.location.x),
                    target.y - f64::from(l.location.y),
                )
            };
            let target = self.content_target(&theme);
            content.apply_layout(taffy, hosted, at(target));
            // Aimed at a press: moved so its main answer stands under it, and laid out again
            // there.
            if self.open
                && let Some(moved) = self.aimed(content, &theme)
            {
                self.rect = moved;
                let target = self.content_target(&theme);
                content.apply_layout(taffy, hosted, at(target));
            }
            self.content_origin = self.content_target(&theme);
            self.stale = false;
            return;
        }
        if self.open {
            let theme = self.layout_theme.clone();
            tilo_ui_base::text_render::with_layout_renderer(&theme, |tr| {
                self.place(content, tr, &theme)
            });
        }
    }

    fn draw_overlay(
        &mut self,
        content: &mut dyn Widget,
        ctx: &mut tilo_ui_base::draw::DrawCtx<'_>,
    ) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        // It comes from its anchor and goes back (`motion::Appear`); a
        // closing panel is drawn until it has gone, but takes no input.
        self.appear.follow(self.open, theme.motion());
        if !self.appear.is_drawn() {
            self.drawn = tilo_ui_base::motion::Pose::REST;
            return;
        }
        self.layout_theme = theme.clone();
        if let Some(window) = env.viewport {
            if self.open
                && self
                    .presented
                    .is_none_or(|w| (w.width() - window.width()).abs() > 0.5)
            {
                self.stale = self.host_content.is_some();
            }
            self.presented = Some(window);
        }
        let viewport = self.area(theme);
        self.place_in(content, viewport, text_renderer, theme);
        let pose = self.appear.pose(self.rect, self.anchor.center());
        self.drawn = pose;
        let bounds = floating_surface::painted_bounds(self.rect, theme);
        pose.paint(scene, transform, bounds, |scene, transform| {
            if self.options.is_some() {
                self.menu.paint(scene, transform, text_renderer, theme);
            } else {
                floating_surface::paint(scene, transform, self.rect, theme);
                let on_panel = theme.on_ground(tilo_ui_base::chrome::panel_ground(theme));
                // A hosted content follows the panel on the host's next
                // layout pass; until then it is drawn where it belongs.
                let shift = self.content_target(theme) - self.content_origin;
                if self.open && shift.hypot() > 0.01 {
                    self.stale = true;
                }
                let transform = transform * Affine::translate(shift);
                content.draw_child(scene, transform, text_renderer, &on_panel, &env);
                content.draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                    scene,
                    transform,
                    text_renderer,
                    &on_panel,
                    env,
                ));
            }
        });
    }

    fn handle_event(
        &mut self,
        content: &mut dyn Widget,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        self.dirty = true;
        if !self.open {
            return;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.last_cursor = ctx.logical(position);
                if self.options.is_some() {
                    let at = self.drawn.to_local(self.last_cursor);
                    if let Some(idx) = self.menu.row_at(at)
                        && let Some(options) = self.options.as_mut()
                    {
                        options.highlighted = idx;
                        self.menu.set_highlight(Some(idx));
                    }
                } else {
                    self.forward_to_content(content, event, ctx);
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: key,
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                if matches!(key, Key::Named(NamedKey::Escape)) {
                    self.dismiss();
                } else if let Some(options) = self.options.as_ref() {
                    let max = options.items.len().saturating_sub(1);
                    let at = options.highlighted;
                    if matches!(key, Key::Named(NamedKey::Enter)) {
                        self.choose(at);
                    } else {
                        let next = match key {
                            Key::Named(NamedKey::ArrowDown) => at.saturating_add(1).min(max),
                            Key::Named(NamedKey::ArrowUp) => at.saturating_sub(1),
                            Key::Named(NamedKey::Home) => 0,
                            Key::Named(NamedKey::End) => max,
                            _ => at,
                        };
                        self.options_mut().highlighted = next;
                        self.menu.set_highlight(Some(next));
                    }
                } else if !self.forward_to_content(content, event, ctx)
                    && matches!(key, Key::Named(NamedKey::Enter | NamedKey::Space))
                {
                    // The panel takes these before the window does, as a dialog does: the answer
                    // the keyboard is on is pressed here, and Enter gives it.
                    tilo_ui_base::widget::activate_focused(
                        content,
                        &mut ctx.state,
                        ctx.path,
                        matches!(key, Key::Named(NamedKey::Enter)),
                    );
                }
                // An open popover owns the keyboard: nothing leaks behind it.
                *ctx.handled = true;
            }
            WindowEvent::Ime(_) => {
                if self.options.is_none() {
                    self.forward_to_content(content, event, ctx);
                }
                *ctx.handled = true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let at = self.drawn.to_local(self.last_cursor);
                if !self.rect.contains(at) {
                    self.dismiss();
                } else if self.options.is_some() {
                    if let Some(idx) = self.menu.row_at(at) {
                        self.choose(idx);
                    }
                } else {
                    self.forward_to_content(content, event, ctx);
                }
                *ctx.handled = true;
            }
            WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } => {
                if self.options.is_none() && self.rect.contains(self.last_cursor) {
                    self.forward_to_content(content, event, ctx);
                }
                *ctx.handled = true;
            }
            _ => {}
        }
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let Some(options) = self.options.as_ref() else {
            return self.label.as_ref().map(|label| {
                AccessNode::new(Role::Group)
                    .with_name(label.clone())
                    .with_state(AccessState {
                        hidden: self.hidden(),
                        ..Default::default()
                    })
            });
        };
        let n = options.items.len();
        let children = options
            .items
            .iter()
            .enumerate()
            .map(|(i, label)| {
                AccessNode::new(Role::MenuItem)
                    .with_name(label.clone())
                    .with_position(i.saturating_add(1), n)
                    .with_state(
                        AccessState::new()
                            .focusable(true)
                            .focused(self.open && i == options.highlighted)
                            .selected(options.selected == Some(i)),
                    )
            })
            .collect();
        Some(
            AccessNode::new(Role::Menu)
                .with_optional_name(self.label.clone())
                .with_state(AccessState {
                    expanded: Some(self.open),
                    hidden: self.hidden(),
                    ..Default::default()
                })
                .with_children(children),
        )
    }

    fn hidden(&self) -> bool {
        !self.open && (self.options.is_some() || self.label.is_some())
    }

    /// The width the body is given and the width that bounds it, which is the content's box in the
    /// tree: a sheet, and a panel with a width of its own, stand at it; a panel that names no width
    /// hugs its content within the width the window leaves, once the top layer has named the
    /// window, and wraps only where that is narrower.
    fn body_size_style(&self, theme: &Theme) -> (Dimension, Dimension) {
        if self.presented.is_none() {
            let given = self.max_width.map_or(Dimension::auto(), |width| {
                Dimension::length(tilo_ui_base::num::f32_of_f64(width))
            });
            return (given, Dimension::auto());
        }
        let available = Dimension::length(tilo_ui_base::num::f32_of_f64(self.body_width(theme)));
        if self.is_sheet() || self.max_width.is_some() {
            (available, Dimension::auto())
        } else {
            (Dimension::auto(), available)
        }
    }

    /// The style of the node the content is laid out under.
    fn body_style(&self, theme: &Theme) -> Style {
        let (width, max_width) = self.body_size_style(theme);
        Style {
            position: taffy::Position::Absolute,
            inset: taffy::Rect {
                left: taffy::LengthPercentageAuto::length(0.0),
                top: taffy::LengthPercentageAuto::length(0.0),
                right: taffy::LengthPercentageAuto::auto(),
                bottom: taffy::LengthPercentageAuto::auto(),
            },
            size: Size {
                width,
                height: Dimension::auto(),
            },
            max_size: Size {
                width: max_width,
                height: Dimension::auto(),
            },
            flex_direction: taffy::FlexDirection::Row,
            align_items: Some(taffy::AlignItems::FlexStart),
            ..Default::default()
        }
    }
}

/// The body of a prompt popover ([`Popover::prompt`]): a caption, one
/// field and a hint under it. Enter submits what was typed; Escape closes
/// the popover without it.
#[tilo_ui_base::component::not_a_component(part, "the body of a prompt popover")]
pub struct PopoverPrompt {
    caption: String,
    hint: String,
    input: crate::widget::TextInput,
    submitted: Option<String>,
    chars: usize,
    rect: Rect,
    theme: Theme,
    dirty: bool,
    /// Its size reads its caption and its hint, so a hint given after it was laid out asks the
    /// solver for its box again.
    layout_dirty: bool,
}

impl PopoverPrompt {
    fn new(caption: &str, placeholder: &str, hint: &str) -> Self {
        let mut input = crate::widget::TextInput::local().with_placeholder(placeholder);
        input.set_focus(true);
        Self {
            dirty: true,
            caption: caption.to_string(),
            hint: hint.to_string(),
            input,
            submitted: None,
            chars: 24,
            rect: Rect::ZERO,
            theme: Theme::dark(),
            layout_dirty: true,
        }
    }

    pub fn value(&self) -> &str {
        self.input.value()
    }

    pub fn input_mut(&mut self) -> &mut crate::widget::TextInput {
        &mut self.input
    }

    pub fn set_hint(&mut self, hint: &str) {
        if self.hint != hint {
            hint.clone_into(&mut self.hint);
            self.layout_dirty = true;
        }
        self.dirty = true;
    }

    fn line(theme: &Theme, role: TextRole) -> f64 {
        f64::from(theme.text(role).line_height_px())
    }

    fn gap(theme: &Theme) -> f64 {
        f64::from(theme.tokens.spacing.s2)
    }

    /// The prompt's size: the field is wide enough for `chars` characters of
    /// body text, never narrower than a utility panel's half.
    fn size(&self, theme: &Theme) -> (f64, f64) {
        let em = f64::from(theme.text(TextRole::Body).size) * 0.6;
        #[allow(
            clippy::cast_precision_loss,
            reason = "a prompt's character count is small"
        )]
        let width =
            (em * self.chars as f64).max(f64::from(theme.tokens.metrics.panel_width_utility) / 2.0);
        let mut height = crate::widget::ControlSize::Regular.height(theme);
        if !self.caption.is_empty() {
            height += Self::line(theme, TextRole::Label) + Self::gap(theme);
        }
        if !self.hint.is_empty() {
            height += Self::line(theme, TextRole::Caption) + Self::gap(theme);
        }
        (width, height)
    }

    fn field_rect(&self) -> Rect {
        let theme = &self.theme;
        let top = if self.caption.is_empty() {
            self.rect.y0
        } else {
            self.rect.y0 + Self::line(theme, TextRole::Label) + Self::gap(theme)
        };
        Rect::new(
            self.rect.x0,
            top,
            self.rect.x1,
            top + crate::widget::ControlSize::Regular.height(theme),
        )
    }
}

impl Widget for PopoverPrompt {
    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        let (state, path) = tilo_ui_base::doc::document(state, path);
        Widget::perform_action(&mut self.input, action, &[], state, path)
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.theme = theme.clone();
        let (w, h) = self.size(theme);
        let style = Style {
            size: Size::from_lengths(
                tilo_ui_base::num::f32_of_f64(w),
                tilo_ui_base::num::f32_of_f64(h),
            ),
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        let field = self.field_rect();
        self.input.apply_layout_external(field);
    }

    /// Its size is its caption's line and its hint's, which a hint given after the fact changes:
    /// it asks layout until placed, and again when either changed.
    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO || self.layout_dirty
    }

    fn layout_measured(&mut self) {
        self.layout_dirty = false;
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, tr, theme, mut env) = ctx.parts();
        let colors = &theme.tokens.colors;
        if !self.caption.is_empty() {
            tr.draw_style(
                scene,
                &self.caption,
                colors.text_primary,
                transform.pre_translate(Vec2::new(self.rect.x0, self.rect.y0)),
                Some(tilo_ui_base::num::f32_of_f64(self.rect.width())),
                &theme.text(TextRole::Label),
            );
        }
        self.input.draw_child(scene, transform, tr, theme, &env);
        if !self.hint.is_empty() {
            let y = self.field_rect().y1 + Self::gap(theme);
            tr.draw_style(
                scene,
                &self.hint,
                colors.text_dim,
                transform.pre_translate(Vec2::new(self.rect.x0, y)),
                Some(tilo_ui_base::num::f32_of_f64(self.rect.width())),
                &theme.text(TextRole::Caption),
            );
        }
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if let WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    logical_key: Key::Named(NamedKey::Enter),
                    state: ElementState::Pressed,
                    ..
                },
            ..
        } = event
        {
            self.submitted = Some(self.input.value().to_string());
            *ctx.handled = true;
            return;
        }
        self.input.handle_event(event, ctx);
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn set_focus(&mut self, focused: bool) {
        self.input.set_focus(focused);
    }

    fn is_focused(&self) -> bool {
        self.input.is_focused()
    }

    fn ime_cursor_rect(&self) -> Option<Rect> {
        Widget::ime_cursor_rect(&self.input)
    }

    fn ime_edit_fingerprint(&self, key: &[u8; 32]) -> Option<[u8; 32]> {
        self.ime_cursor_rect()?;
        self.input.ime_edit_fingerprint(key)
    }

    fn ime_content(&self) -> Option<tilo_ui_base::ime::InputContent> {
        Widget::ime_content(&self.input)
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        let mut node = Widget::accessibility(&self.input)?;
        if !self.caption.is_empty() {
            node.name = Some(self.caption.clone());
        }
        if !self.hint.is_empty() {
            node.description = Some(self.hint.clone());
        }
        Some(node)
    }

    fn needs_redraw(&self) -> bool {
        self.dirty || self.input.needs_redraw() || self.input.needs_animation_frame()
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        self.input.mark_drawn();
    }

    fn name(&self) -> &'static str {
        "PopoverPrompt"
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }
}

impl Popover<PopoverPrompt> {
    /// A prompt next to the control that asks for one value ("Go to
    /// offset"): `caption` over one field, `hint` under it. Enter submits
    /// ([`Self::take_submitted`]), Escape or a click outside closes.
    pub fn prompt(caption: &str, placeholder: &str, hint: &str) -> Self {
        Self::with_content(PopoverPrompt::new(caption, placeholder, hint))
    }

    /// Size the field for `chars` characters (default 24).
    #[must_use]
    pub fn with_field_chars(mut self, chars: usize) -> Self {
        self.content.chars = chars.max(4);
        self
    }

    #[must_use]
    pub fn with_field(
        mut self,
        configure: impl FnOnce(crate::widget::TextInput) -> crate::widget::TextInput,
    ) -> Self {
        let input = std::mem::replace(&mut self.content.input, crate::widget::TextInput::local());
        self.content.input = configure(input);
        self
    }

    /// Open at `anchor` with `initial` in the field, selected so typing
    /// replaces it, and the field focused.
    pub fn open_prompt(&mut self, anchor: Rect, initial: &str) {
        self.panel.set_anchor(anchor);
        self.content.input.set_text(initial);
        self.content.input.select_all();
        self.content.input.set_focus(true);
        self.content.submitted = None;
        self.panel.set_open(true);
    }

    /// What was submitted with Enter, once; the popover closes with it.
    pub fn take_submitted(&mut self) -> Option<String> {
        let submitted = self.content.submitted.take();
        if submitted.is_some() {
            self.panel.open = false;
            self.panel.appear.show(false);
        }
        submitted
    }
}

impl Popover {
    pub fn new() -> Self {
        Self::with_body(NoContent, Some(Options::default()))
    }

    #[must_use]
    pub fn with_items<I, S>(mut self, items: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.set_items(items);
        self
    }

    /// Replace the options. Clamps the highlight into range.
    pub fn set_items<I, S>(&mut self, items: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.panel.dirty = true;
        let options = self.panel.options_mut();
        options.items = items.into_iter().map(Into::into).collect();
        if options.highlighted >= options.items.len() {
            options.highlighted = options.items.len().saturating_sub(1);
        }
    }

    pub fn items(&self) -> &[String] {
        &self.panel.options().items
    }

    /// Open anchored to `anchor`, with `selected` checked and highlighted
    /// (or the first row when nothing is selected).
    pub fn open_at(&mut self, anchor: Rect, selected: Option<usize>) {
        self.panel.anchor = anchor;
        let options = self.panel.options_mut();
        options.selected = selected.filter(|&i| i < options.items.len());
        options.highlighted = options
            .selected
            .unwrap_or(0)
            .min(options.items.len().saturating_sub(1));
        options.pending = None;
        self.panel.open = true;
        self.panel.appear.show(true);
    }

    pub fn selected(&self) -> Option<usize> {
        self.panel.options().selected
    }

    pub fn highlighted(&self) -> usize {
        self.panel.options().highlighted
    }

    /// Move the highlight by `dir` rows, clamped to the ends.
    pub fn move_highlight(&mut self, dir: i32) {
        let options = self.panel.options_mut();
        if options.items.is_empty() {
            return;
        }
        let max = options.items.len().saturating_sub(1);
        options.highlighted = if dir.is_negative() {
            let step = usize::try_from(dir.unsigned_abs()).unwrap_or(usize::MAX);
            options.highlighted.saturating_sub(step)
        } else {
            let step = usize::try_from(dir).unwrap_or(0);
            options.highlighted.saturating_add(step).min(max)
        };
    }

    /// Record `idx` as selected and pending, and close. Out-of-range
    /// indices are ignored.
    pub fn select(&mut self, idx: usize) {
        self.panel.choose(idx);
    }

    pub fn select_highlighted(&mut self) {
        let idx = self.highlighted();
        self.select(idx);
    }

    pub fn take_selection(&mut self) -> Option<usize> {
        self.panel.options_mut().pending.take()
    }

    pub fn item_at(&self, point: Point) -> Option<usize> {
        if !self.panel.open {
            return None;
        }
        self.panel.menu.row_at(point)
    }

    /// One option row after [`Self::place`], so a hand-drawn host or a test
    /// can synthesize a click without restating the menu's metrics.
    pub fn item_rect(&self, index: usize) -> Option<Rect> {
        self.panel.menu.row_rect(index).filter(|_| self.panel.open)
    }
}

impl<C: Widget + 'static> tilo_ui_base::widget::controls::ActionControls for Popover<C> {
    fn attach_controls(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
        if let Some(dismiss) = self.panel.dismiss.as_mut() {
            dismiss.attach(domain, attachment);
        }
        for child in self.children_mut() {
            tilo_ui_base::widget::controls::attach_controls(child, domain, attachment);
        }
    }

    fn take_control_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        self.panel
            .dismiss
            .as_mut()
            .and_then(super::dismissal::Dismissal::take)
            .or_else(|| {
                self.children_mut()
                    .into_iter()
                    .find_map(tilo_ui_base::widget::controls::take_control_invocation)
            })
    }

    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        if let Some(dismiss) = self.panel.dismiss.as_mut() {
            dismiss.refresh_availability(allowed);
        }
        for child in self.children_mut() {
            tilo_ui_base::widget::controls::refresh_control_action_availability(child, allowed);
        }
    }
}

impl<C: Widget + 'static> Widget for Popover<C> {
    tilo_ui_base::provides!(dyn tilo_ui_base::widget::controls::ActionControls,);

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        if self.panel.open && self.panel.stale {
            tilo_ui_base::widget::note_layout_moved();
        }
        let content = tilo_ui_base::widget::defaults::update(self.children_mut(), state, path);
        content | self.panel.menu.advance()
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        self.panel.dirty = true;
        self.content.sync(state, path);
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.panel.layout_theme = theme.clone();
        if self.panel.options.is_some() {
            let node = taffy.leaf_node(Style {
                position: taffy::Position::Absolute,
                size: Size::from_lengths(0.0, 0.0),
                ..Default::default()
            });
            node_map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
            return node;
        }
        self.panel.detached = None;
        let content = self.content.build_layout(taffy, theme, node_map);
        // The answers exist now, whether or not the host applies the layout before it reads the
        // focus order: the panel's main answer takes an opening panel's keyboard.
        if self.panel.open {
            mark_main_answer(&mut self.content);
        }
        self.panel.host_content = Some(content);
        let style = self.panel.body_style(theme);
        taffy.widget_node(style, &[content], node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, _origin: Point) {
        if self.panel.open {
            mark_main_answer(&mut self.content);
        }
        self.panel.apply_layout(&mut self.content, taffy, node);
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        self.panel.draw_overlay(
            &mut self.content,
            &mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ),
        );
    }

    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut TextRenderer,
    ) -> bool {
        // Once the top layer has named the window it floats in, the width the window leaves
        // bounds the body; a panel with no width of its own keeps hugging its content inside it.
        let (Some(_), true) = (self.panel.presented, self.panel.host_content.is_some()) else {
            return false;
        };
        let Ok(mut style) = taffy.style(node).cloned() else {
            return false;
        };
        let (width, max_width) = self.panel.body_size_style(&self.panel.layout_theme);
        if style.size.width == width && style.max_size.width == max_width {
            return false;
        }
        style.size.width = width;
        style.max_size.width = max_width;
        taffy.set_style(node, style).is_ok()
    }

    fn is_layout_dirty(&self) -> bool {
        self.panel.stale
            || (self.panel.open && self.panel.options.is_none() && self.content.is_layout_dirty())
    }

    fn layout_needs_measure(&self) -> bool {
        self.panel.stale
            || (self.panel.open
                && self.panel.options.is_none()
                && self.content.layout_needs_measure())
    }

    fn needs_animation_frame(&self) -> bool {
        self.panel.appear.is_moving()
            || (self.panel.open
                && (self.panel.stale
                    || self.content.needs_animation_frame()
                    || self.panel.menu.needs_animation_frame()))
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        self.panel.handle_event(&mut self.content, event, ctx);
    }

    fn needs_redraw(&self) -> bool {
        tilo_ui_base::widget::redraw_or_children(self.panel.dirty, self)
    }

    fn mark_drawn(&mut self) {
        self.panel.dirty = false;
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
        // A closed panel's content is laid out in the host's tree (so reopening finds its
        // nodes) but not painted ([`Self::for_each_layout_child`] reaches it,
        // [`Self::children_mut`] does not).
        if !self.panel.open && self.panel.options.is_none() {
            self.content.mark_drawn();
        }
    }

    fn name(&self) -> &'static str {
        "Popover"
    }

    fn get_rect(&self) -> Rect {
        self.panel.rect
    }

    fn appears_from(&self) -> Option<Point> {
        Some(self.panel.anchor.center())
    }

    /// An open popover captures input, so the host's global shortcuts and
    /// click-through stay off while it is up.
    fn modal_capture(&self) -> Option<Rect> {
        self.panel.open.then_some(self.panel.rect)
    }

    fn traps_focus(&self) -> bool {
        self.panel.open
    }

    fn children(&self) -> Vec<&dyn Widget> {
        if self.panel.open && self.panel.options.is_none() {
            vec![&self.content]
        } else {
            Vec::new()
        }
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        if self.panel.open && self.panel.options.is_none() {
            visitor(&self.content);
        }
    }

    /// The content is laid out open or closed (so reopening finds its
    /// nodes), so the layout walk reaches it either way.
    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        if self.panel.options.is_none() {
            visitor(&self.content);
        }
        true
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        if self.panel.open && self.panel.options.is_none() {
            vec![&mut self.content]
        } else {
            Vec::new()
        }
    }

    fn accessibility_hidden(&self) -> bool {
        self.panel.hidden()
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.panel.accessibility()
    }
}

/// A button that opens a popover anchored to its own rect
/// ([`crate::widget::Button::with_popover`]): a filter's options, a share sheet's details.
#[tilo_ui_base::component::not_a_component(
    part,
    "the button and its panel `ui.PopoverButton` is built from"
)]
pub struct PopoverButton<C: Widget + 'static> {
    button: crate::widget::Button,
    popover: Popover<C>,
    request: std::rc::Rc<std::cell::Cell<bool>>,
}

impl crate::widget::Button {
    /// Make this button open `content` in a popover anchored to its own
    /// rect.
    #[must_use]
    pub fn with_popover<C: Widget + 'static>(self, content: C) -> PopoverButton<C> {
        let request = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = std::rc::Rc::clone(&request);
        PopoverButton {
            button: self.on_open(move || flag.set(true)),
            popover: Popover::with_content(content),
            request,
        }
    }
}

/// The button a `PopoverButton` is: a header row folds it as it folds the button alone, the
/// panel it opens standing behind its own face.
impl<C: Widget + 'static> tilo_ui_base::widget::Decorated for PopoverButton<C> {
    fn decorated(&self) -> &dyn Widget {
        &self.button
    }
}

impl<C: Widget + 'static> tilo_ui_base::widget::DecoratedMut for PopoverButton<C> {
    fn decorated_mut(&mut self) -> &mut dyn Widget {
        &mut self.button
    }
}

/// The button and the panel it opens are one action surface: the panel's own controls — the
/// slider of a volume menu, the rows of a filter — are reached, bound and drained as the button
/// is, so a bound control inside the panel runs its action and is read by whoever asks what the
/// button offers.
impl<C: Widget + 'static> tilo_ui_base::widget::controls::ActionControls for PopoverButton<C> {
    fn attach_controls(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
        tilo_ui_base::widget::controls::attach_controls(&mut self.button, domain, attachment);
        tilo_ui_base::widget::controls::attach_controls(&mut self.popover, domain, attachment);
    }

    fn take_control_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        tilo_ui_base::widget::controls::take_control_invocation(&mut self.button)
            .or_else(|| tilo_ui_base::widget::controls::take_control_invocation(&mut self.popover))
    }

    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        let mut bindings = tilo_ui_base::widget::controls::control_action_bindings(&self.button);
        bindings.extend(tilo_ui_base::widget::controls::control_action_bindings(
            &self.popover,
        ));
        bindings
    }

    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        tilo_ui_base::widget::controls::refresh_control_action_availability(
            &mut self.button,
            allowed,
        );
        tilo_ui_base::widget::controls::refresh_control_action_availability(
            &mut self.popover,
            allowed,
        );
    }
}

impl<C: Widget + 'static> PopoverButton<C> {
    /// Prefer opening on `side` of the button.
    #[must_use]
    pub fn side(mut self, side: PopoverSide) -> Self {
        self.popover = self.popover.side(side);
        self
    }

    #[must_use]
    pub fn aligned(mut self, align: PanelAlign) -> Self {
        self.popover.set_align(align);
        self
    }

    pub fn popover(&self) -> &Popover<C> {
        &self.popover
    }

    pub fn popover_mut(&mut self) -> &mut Popover<C> {
        &mut self.popover
    }

    pub fn button_mut(&mut self) -> &mut crate::widget::Button {
        &mut self.button
    }

    pub fn is_open(&self) -> bool {
        self.popover.is_open()
    }

    pub fn open(&mut self) {
        self.popover.set_anchor(Widget::get_rect(&self.button));
        self.popover.set_open(true);
    }

    pub fn close(&mut self) {
        self.popover.close();
    }

    /// Answer the button's click (or its keyboard activation): open, or
    /// close an open popover.
    fn take_request(&mut self) {
        if self.request.replace(false) {
            if self.popover.is_open() {
                self.popover.close();
            } else {
                self.open();
            }
        }
    }

    fn nodes(taffy: &TaffyTree<()>, node: NodeId) -> Option<(NodeId, NodeId)> {
        let children = taffy.children(node).ok()?;
        Some((*children.first()?, *children.get(1)?))
    }
}

impl<C: Widget + 'static> Widget for PopoverButton<C> {
    fn provide<'a>(&'a self, request: &mut tilo_ui_base::widget::capability::Request<'a, '_>)
    where
        Self: tilo_ui_base::widget::Decorated,
    {
        if request.wants::<dyn tilo_ui_base::widget::Decorated>() {
            request.provide::<dyn tilo_ui_base::widget::Decorated>(self);
            return;
        }
        if request.wants::<dyn tilo_ui_base::widget::controls::ActionControls>() {
            request.provide::<dyn tilo_ui_base::widget::controls::ActionControls>(self);
            return;
        }
        self.button.provide(request);
    }

    fn provide_mut<'a>(
        &'a mut self,
        request: &mut tilo_ui_base::widget::capability::RequestMut<'a, '_>,
    ) where
        Self: tilo_ui_base::widget::DecoratedMut,
    {
        if request.wants::<dyn tilo_ui_base::widget::DecoratedMut>() {
            request.provide::<dyn tilo_ui_base::widget::DecoratedMut>(self);
            return;
        }
        if request.wants::<dyn tilo_ui_base::widget::controls::ActionControls>() {
            request.provide::<dyn tilo_ui_base::widget::controls::ActionControls>(self);
            return;
        }
        self.button.provide_mut(request);
    }

    fn set_platform_conventions(
        &mut self,
        conventions: tilo_ui_base::platform::PlatformConventions,
    ) {
        self.button.set_platform_conventions(conventions);
        self.popover.set_platform_conventions(conventions);
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        self.button.sync(state, path);
        self.popover.sync(state, path);
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let button = self.button.build_layout(taffy, theme, node_map);
        let popover = self.popover.build_layout(taffy, theme, node_map);
        // The popover's node stands out of flow beside the button's, so the
        // pair is as big as the button and the popover's content joins the
        // window's tree (and its focus order) while it is open.
        // Rows negotiate with the pair. Preserve the trigger's minimum
        // target there so a long label beside it yields before the button
        // spills past the edge of the row.
        #[allow(
            clippy::expect_used,
            reason = "the button was just built in this tree and has not been removed"
        )]
        let style = Style {
            min_size: taffy.style(button).expect("just built the button").min_size,
            ..Style::default()
        };
        taffy.widget_node(style, &[button, popover], node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let at = tilo_ui_base::widget::layout_rect(taffy, node, origin).origin();
        let Some((button, popover)) = Self::nodes(taffy, node) else {
            return;
        };
        self.button.apply_layout(taffy, button, at);
        self.popover.set_anchor(self.button.get_rect());
        self.popover.apply_layout(taffy, popover, at);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        // A keyboard activation reaches the button through the host.
        self.take_request();
        self.button
            .draw_child(scene, transform, text_renderer, theme, &env);
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        self.button
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ));
        self.popover.set_anchor(self.button.get_rect());
        self.popover
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ));
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let nodes = Self::nodes(ctx.taffy, ctx.node_id);
        let (button, popover) = nodes.unwrap_or((ctx.node_id, ctx.node_id));
        if self.popover.is_open() {
            self.popover
                .handle_event(event, &mut ctx.reborrow(ctx.path, popover));
            if !self.popover.is_open() {
                // The press that closed it on the button must not reopen it.
                self.request.set(false);
            }
            return;
        }
        self.button
            .handle_event(event, &mut ctx.reborrow(ctx.path, button));
        let path = ctx.path;
        crate::widget::resources::start_pending_control_invocations(
            &mut self.button,
            &mut ctx.edits(),
            path,
        );
        self.take_request();
    }

    fn children(&self) -> Vec<&dyn Widget> {
        vec![&self.button, &self.popover]
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        visitor(&self.button);
        visitor(&self.popover);
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        vec![&mut self.button, &mut self.popover]
    }

    /// A press still to answer, and its button's and panel's own change or motion: an open panel
    /// at rest asks for nothing.
    fn needs_redraw(&self) -> bool {
        tilo_ui_base::widget::redraw_or_children(self.request.get(), self)
    }

    fn modal_capture(&self) -> Option<Rect> {
        self.popover.modal_capture()
    }

    fn wants_pointer_capture(&self) -> bool {
        self.popover.is_open() || self.button.wants_pointer_capture()
    }

    fn name(&self) -> &'static str {
        "PopoverButton"
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        if !self.button.perform_action(action, key_path, state, path) {
            return false;
        }
        self.request.set(true);
        self.take_request();
        true
    }

    fn get_rect(&self) -> Rect {
        self.button.get_rect()
    }
}

#[cfg(test)]
#[path = "popover_tests.rs"]
mod tests;

#[cfg(test)]
mod protected_placement_tests {
    use super::*;

    tilo_test_env::scenario! {
        fn a_protected_panel_is_placed_clear_of_what_it_protects;

        phase protected_measured_panel_uses_shared_opposite_placement_without_moving_anchor;
        {
            let viewport = Rect::new(0.0, 0.0, 800.0, 600.0);
            let anchor = Rect::new(350.0, 250.0, 370.0, 270.0);
            let protected = Rect::new(375.0, 230.0, 700.0, 400.0);
            for theme in [Theme::light(), Theme::dark(), Theme::high_contrast()] {
                let mut panel = Popover::new()
                    .with_items(["Message", "Queue task", "Steer current task"])
                    .anchored(anchor)
                    .side(PopoverSide::Right)
                    .fallback_side(PopoverSide::Above)
                    .with_viewport(viewport)
                    .confined_to_viewport()
                    .open(true);
                panel.set_avoid(Some(protected));
                let area = panel.panel.area(&theme);
                let capacity = panel.available_content_width(&theme);
                assert!(f64::from(capacity) <= area.width() - 2.0 * panel.panel.padding(&theme));
                panel.place(&mut TextRenderer::new(), &theme);
                assert_eq!(
                    panel.panel.anchor, anchor,
                    "placement never changes the source input locus"
                );
                assert!(area.contains_rect(panel.rect()));
                assert_eq!(panel.rect().intersect(protected).area(), 0.0);
                assert_eq!(panel.resolved_side(), PopoverSide::Left);
            }
        }

        // A panel protected from a wide block of text low in the viewport:
        // neither side nor below fits, so it goes above the block.
        phase a_protected_panel_tries_the_fallback_axis_both_ways;
        {
            let viewport = Rect::new(0.0, 0.0, 800.0, 600.0);
            let block = Rect::new(40.0, 420.0, 760.0, 560.0);
            let theme = Theme::dark();
            let mut panel = Popover::new()
                .with_items(["Message", "Queue task", "Steer current task"])
                .anchored(block)
                .side(PopoverSide::Right)
                .fallback_side(PopoverSide::Below)
                .with_viewport(viewport)
                .confined_to_viewport()
                .open(true);
            panel.set_avoid(Some(block));
            panel.place(&mut TextRenderer::new(), &theme);
            assert_eq!(
                panel.rect().intersect(block).area(),
                0.0,
                "{:?}",
                panel.rect()
            );
            assert_eq!(panel.resolved_side(), PopoverSide::Above);
        }

        // With no width clear of the protected text anywhere, the panel covers
        // as little of it as it can rather than sitting on its preferred side.
        phase a_protected_panel_without_clear_area_covers_the_least;
        {
            let viewport = Rect::new(0.0, 0.0, 800.0, 600.0);
            let block = Rect::new(0.0, 0.0, 700.0, 600.0);
            let theme = Theme::dark();
            let mut panel = Popover::new()
                .with_items(["Message", "Queue task", "Steer current task"])
                .anchored(block)
                .side(PopoverSide::Below)
                .fallback_side(PopoverSide::Right)
                .with_viewport(viewport)
                .confined_to_viewport()
                .open(true);
            panel.set_avoid(Some(block));
            panel.place(&mut TextRenderer::new(), &theme);
            let rect = panel.rect();
            let covered = rect.intersect(block).area();
            assert!(covered > 0.0, "nowhere is clear: {rect:?}");
            assert!(
                covered < rect.area(),
                "the panel uses the free column beside the text: {rect:?}"
            );
            assert_eq!(panel.resolved_side(), PopoverSide::Right);
        }
    }
}
