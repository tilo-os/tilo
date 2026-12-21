//! `Section`: a titled group of content on the ground, separated from the next group by space,
//! never boxed.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use tilo_ui_base::widget::DrawChild;

use taffy::style_helpers::{auto, length, percent};
use taffy::{NodeId, Size, Style, TaffyTree};
use vello::kurbo::{Affine, Circle, Point, Rect};
use vello::peniko::Fill;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use tilo_ui_base::icons::Icon;
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::widget::composition_parts::Parts;
use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
use tilo_ui_base::{
    chrome::RowJoin, chrome::SelectionState, chrome::paint_row_selection, chrome::row_bleed,
};
use tilo_ui_controls::{pointer_replay::PressAt, pointer_replay::Release};

use crate::widget::list_row::RowStatus;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::{text_render::TextRenderer, text_render::TextStyle};
use tilo_ui_base::{
    widget::AvatarFace, widget::Element, widget::TaffyTreeExt, widget::Tone, widget::Widget,
};
use tilo_ui_controls::{
    widget::Button, widget::ButtonFace, widget::ButtonRole, widget::ControlSize,
    widget::Interaction, widget::Text,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Level {
    /// A section of a page: `Heading`.
    #[default]
    Section,
    /// A group inside a section or a list section header: `Subheading`.
    Group,
}

impl Level {
    fn role(self) -> TextRole {
        match self {
            Self::Section => TextRole::Heading,
            Self::Group => TextRole::Subheading,
        }
    }

    fn heading_level(self) -> u8 {
        match self {
            Self::Section => 2,
            Self::Group => 3,
        }
    }
}

/// The geometry a section header has in one theme, shared by the retained
/// header and [`SectionHeaderFace`].
#[derive(Clone, Debug)]
struct HeaderMetrics {
    /// A small control's height: the header is at least this tall, with or
    /// without an action.
    control: f64,
    gap: f64,
    count: TextStyle,
    count_pad: f64,
    action_pad: f64,
}

/// How far below the top of `rect` the header's box stands: the margin it keeps past the
/// header's height is the finger's, and stands over the header's line, never between it and
/// what it heads.
fn foot(rect: Rect, header_h: f64) -> f64 {
    (rect.height() - header_h).max(0.0)
}

impl HeaderMetrics {
    fn new(theme: &Theme) -> Self {
        Self {
            control: ControlSize::Small.height(theme),
            gap: f64::from(theme.tokens.spacing.rhythm.related),
            count: theme.text(TextRole::Caption).numeric(),
            count_pad: f64::from(theme.tokens.spacing.s2),
            action_pad: row_bleed(theme),
        }
    }

    /// The header's height around a title line `line` tall: a small
    /// control's height, grown so the title stands a whole number of pixels
    /// below the top (it centres on the header's line), or the line itself
    /// once it is taller.
    fn height(&self, line: f64) -> f64 {
        if line >= self.control {
            line
        } else {
            line + 2.0 * ((self.control - line) / 2.0).ceil()
        }
    }

    fn count_size(&self, text: &mut TextRenderer, label: &str) -> (f64, f64) {
        let (w, h) = text.measure_style(label, None, &self.count);
        (
            f64::from(w) + 2.0 * self.count_pad,
            f64::from(h) + self.count_pad / 2.0,
        )
    }
}

/// Paint a count pill in `rect`: `Caption` in tabular figures on the raised
/// tier.
fn paint_count(ctx: &mut PaintCtx<'_>, rect: Rect, label: &str) {
    let theme = ctx.theme;
    tilo_ui_base::surface::card(
        ctx.scene,
        ctx.transform,
        rect,
        rect.height() / 2.0,
        theme.tokens.colors.surfaces.raised,
    );
    let style = theme.text(TextRole::Caption).numeric();
    let (w, h) = ctx.text.measure_style(label, None, &style);
    ctx.text(
        label,
        &style,
        theme.text_dim,
        Point::new(
            rect.center().x - f64::from(w) / 2.0,
            rect.center().y - f64::from(h) / 2.0,
        ),
        None,
    );
}

pub struct SectionHeader {
    leading: Option<Element>,
    title: String,
    level: Level,
    count: Option<usize>,
    trailing: Option<Element>,
    action: Option<Button>,
    /// How many lines the title may take before it elides: one for a page's heading, which is one
    /// band, and two for a card's or a list group's, whose names are often longer than their width.
    lines: u32,
}

impl SectionHeader {
    /// A section of a page, titled in `Heading`.
    pub fn heading(title: impl Into<String>) -> Self {
        Self {
            leading: None,
            title: title.into(),
            level: Level::Section,
            count: None,
            trailing: None,
            action: None,
            lines: 1,
        }
    }

    /// A group inside a section (or a list's section header), titled in
    /// `Subheading`.
    pub fn group(title: impl Into<String>) -> Self {
        Self {
            level: Level::Group,
            lines: 2,
            ..Self::heading(title)
        }
    }

    #[must_use]
    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    /// How many it says the section holds ([`Self::count`]).
    #[must_use]
    pub fn stated_count(&self) -> Option<usize> {
        self.count
    }

    #[must_use]
    pub fn action(mut self, button: Button) -> Self {
        self.action = Some(button);
        self
    }

    /// One element on the trailing edge that speaks for the whole group:
    /// the switch that turns it on or off, or its status as a badge. It
    /// stands before the [`Self::action`] when there is one.
    #[must_use]
    pub fn trailing(mut self, element: Element) -> Self {
        self.trailing = Some(element);
        self
    }

    /// A non-interactive identity element immediately before the title.
    /// It participates in layout, drawing and the accessibility tree.
    #[must_use]
    pub fn leading(mut self, element: Element) -> Self {
        self.leading = Some(element);
        self
    }

    /// The header as a widget of its own: the head of a card or a panel that is not a
    /// [`Section`].
    #[must_use]
    pub fn into_element(self) -> Element {
        Box::new(self.into_widget(None))
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    fn into_widget(self, disclosure: Option<Disclosure>) -> HeaderRow {
        let has_leading = self.leading.is_some();
        let mut children: Vec<Element> = self.leading.into_iter().collect();
        children.push(Box::new(
            Text::new(&self.title)
                .with_role(self.level.role())
                .with_heading_level(self.level.heading_level())
                // A title says less with an ellipsis rather than breaking a word inside it; a
                // card's or a group's name may take the two lines its box has for it.
                .with_lines(Some(self.lines))
                .with_truncate(true),
        ));
        if let Some(count) = self.count {
            children.push(Box::new(CountPill {
                label: count.to_string(),
                rect: Rect::ZERO,
                metrics: None,
            }));
        }
        let has_trailing = self.trailing.is_some();
        if let Some(trailing) = self.trailing {
            children.push(trailing);
        }
        let has_action = self.action.is_some();
        if let Some(action) = self.action {
            children.push(Box::new(
                action
                    .role(ButtonRole::Plain)
                    .control_size(ControlSize::Small),
            ));
        }
        let has_chevron = disclosure.is_some();
        if let Some(disclosure) = &disclosure {
            children.push(Box::new(Chevron::new(Rc::clone(&disclosure.expanded))));
        }
        HeaderRow {
            parts: Parts::new(children),
            has_leading,
            title: self.title,
            level: self.level,
            has_trailing,
            has_action,
            has_chevron,
            disclosure,
            painted: None,
            presented: None,
            minimum_target: 0.0,
        }
    }
}

/// The band a group's heading takes over the rows it holds: one small control's height around
/// the heading's line.
#[must_use]
pub fn band_height(theme: &Theme) -> f64 {
    let m = HeaderMetrics::new(theme);
    let line = f64::from(theme.text(Level::Group.role()).line_height_px());
    m.height(line)
}

/// The number a heading shows beside its words, when the number is worth reading: a heading of
/// one row saying "1" restates the row under it, so it draws no count; two or more say
/// how many, and a run the surface cut short says how many it left out even when that is one.
#[must_use]
pub fn heading_count(shown: usize, total: Option<usize>) -> Option<usize> {
    let total = total.unwrap_or(shown);
    (total > 1 || total > shown).then_some(total)
}

/// An immediate-mode section header for a painted host, with the retained
/// [`SectionHeader`]'s geometry: the title on the content edge, the count
/// after it, the action's label on the trailing edge, one fixed height.
#[derive(Clone, Debug)]
pub struct SectionHeaderFace<'a> {
    title: &'a str,
    level: Level,
    count: Option<usize>,
    /// How many items the header stands over, on the trailing edge, where the rows' facts
    /// end: the quiet number a group's heading carries in a list.
    trailing_count: Option<usize>,
    action: Option<&'a str>,
    /// Whether the header shows a chevron, and which way it points: a header a person presses
    /// to fold what stands under it.
    disclosure: Option<bool>,
    /// How a group's heading and its count read, when it reads in a tone: a day gone by is
    /// overdue in the danger tone. The neutral tone is the quiet heading every group has.
    tone: Option<Tone>,
    /// The heading reads in the theme's accent: the thing the view leads with, a day a person is
    /// on, as the timeline marks today.
    accent: bool,
}

impl<'a> SectionHeaderFace<'a> {
    /// A section of a page, titled in `Heading`.
    pub fn heading(title: &'a str) -> Self {
        Self {
            title,
            level: Level::Section,
            count: None,
            trailing_count: None,
            action: None,
            disclosure: None,
            tone: None,
            accent: false,
        }
    }

    /// The heading reads in the theme's accent: what the view leads with, the day a person is on.
    #[must_use]
    pub fn accent(mut self, accent: bool) -> Self {
        self.accent = accent;
        self
    }

    /// A group inside a section, titled in `Subheading`.
    pub fn group(title: &'a str) -> Self {
        Self {
            level: Level::Group,
            ..Self::heading(title)
        }
    }

    #[must_use]
    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    /// How many items the header stands over, as a quiet number on the trailing edge, in the
    /// column the rows' facts end on: a group's heading in a list says its count there, where
    /// the count says something the rows do not ([`heading_count`]).
    #[must_use]
    pub fn trailing_count(mut self, count: Option<usize>) -> Self {
        self.trailing_count = count;
        self
    }

    /// The label of the one action on the section; hit-test it with
    /// [`Self::action_rect`].
    #[must_use]
    pub fn action(mut self, label: &'a str) -> Self {
        self.action = Some(label);
        self
    }

    /// A chevron saying what the header folds: `open` while its content shows, closed while it
    /// is folded away.
    #[must_use]
    pub fn disclosure(mut self, open: bool) -> Self {
        self.disclosure = Some(open);
        self
    }

    /// A fixed-height list band cannot grow to accommodate another line.
    /// Keep the full heading in the accessibility tree and fit the painted
    /// text between the disclosure and the trailing count.
    pub(super) fn paint_band(
        &self,
        ctx: &mut PaintCtx<'_>,
        rect: Rect,
        action: Interaction,
        turn: f64,
    ) {
        self.paint_header(ctx, rect, action, Some(turn));
    }

    /// The tone a group's heading and its count read in ([`Tone::Danger`] for what is
    /// overdue). The neutral tone is the quiet heading a group has by default.
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = (!matches!(tone, Tone::Neutral)).then_some(tone);
        self
    }

    pub fn height(&self, text: &mut TextRenderer, theme: &Theme, width: f64) -> f64 {
        let m = HeaderMetrics::new(theme);
        let style = theme.text(self.level.role());
        let spare = (width - self.trailing_width(text, theme, &m)).max(1.0);
        let title_h = f64::from(
            text.measure_style(
                self.title,
                Some(tilo_ui_base::num::f32_of_f64(spare)),
                &style,
            )
            .1,
        );
        let line = f64::from(style.line_height_px());
        title_h.max(m.height(line))
    }

    fn action_width(&self, text: &mut TextRenderer, theme: &Theme) -> f64 {
        self.action.map_or(0.0, |label| {
            ButtonFace::new(Rect::ZERO, label)
                .role(ButtonRole::Plain)
                .control_size(ControlSize::Small)
                .intrinsic_width(text, theme)
        })
    }

    fn trailing_width(&self, text: &mut TextRenderer, theme: &Theme, m: &HeaderMetrics) -> f64 {
        let count = self.count.map_or(0.0, |count| {
            m.count_size(text, &count.to_string()).0 + m.gap
        });
        let trailing_count = self.trailing_count.map_or(0.0, |count| {
            f64::from(text.measure_style(&count.to_string(), None, &m.count).0) + m.gap
        });
        let action = self.action_width(text, theme);
        count
            + trailing_count
            + if action > 0.0 {
                action - m.action_pad + m.gap
            } else {
                0.0
            }
    }

    /// Where the action's button sits in `rect`: its label ends on the
    /// trailing edge, the button's inset past it.
    pub fn action_rect(&self, rect: Rect, text: &mut TextRenderer, theme: &Theme) -> Option<Rect> {
        let m = HeaderMetrics::new(theme);
        self.action?;
        let width = self.action_width(text, theme);
        let line = f64::from(theme.text(self.level.role()).line_height_px());
        let height = m.height(line);
        let cy = rect.y0 + foot(rect, height) + height / 2.0;
        Some(Rect::new(
            rect.x1 + m.action_pad - width,
            cy - m.control / 2.0,
            rect.x1 + m.action_pad,
            cy + m.control / 2.0,
        ))
    }

    /// Paint the header into `rect`, the column's content box at the
    /// header's height. `action` is the action's pointer state.
    pub fn paint(&self, ctx: &mut PaintCtx<'_>, rect: Rect, action: Interaction) {
        self.paint_header(ctx, rect, action, None);
    }

    fn paint_header(
        &self,
        ctx: &mut PaintCtx<'_>,
        rect: Rect,
        action: Interaction,
        band: Option<f64>,
    ) {
        let theme = ctx.theme;
        let m = HeaderMetrics::new(theme);
        let style = theme.text(self.level.role());
        let reserved = self.trailing_width(ctx.text, theme, &m);
        // A tiny pane still needs to identify the group. Keep its count
        // in the accessibility tree when a badge would crowd out the title.
        let show_count = band.is_none() || rect.width() >= reserved + m.control;
        let spare = (rect.width() - if show_count { reserved } else { 0.0 }).max(1.0);
        let width = tilo_ui_base::num::f32_of_f64(spare);
        let wrap = band.is_none().then_some(width);
        let mut title = std::borrow::Cow::Borrowed(self.title);
        if band.is_some() && title.contains(['\n', '\r']) {
            title = std::borrow::Cow::Owned(title.replace(['\n', '\r'], " "));
        }
        let (title_w, title_h) = ctx.text.measure_style(&title, wrap, &style);
        if band.is_some() && title_w > width {
            title = std::borrow::Cow::Owned(ctx.text.elide_to_width_style(&title, width, &style));
        }
        let first_line = f64::from(style.line_height_px());
        let header_h = m.height(first_line);
        let own = header_h.max(f64::from(title_h));
        let down = foot(rect, own);
        let cy = rect.y0 + down + header_h / 2.0;
        let top = if f64::from(title_h) > header_h {
            rect.y0 + down
        } else {
            cy - f64::from(title_h) / 2.0
        };
        if let Some(turn) = band.or_else(|| self.disclosure.map(f64::from)) {
            // The chevron hangs in the gutter left of the content column, as a row's does:
            // folding never pushes the heading off the column its rows stand in.
            let side = f64::from(theme.tokens.metrics.icon_sm);
            let gutter = side + if band.is_some() { m.gap * 0.5 } else { m.gap };
            let chevron = Rect::new(
                rect.x0 - gutter,
                cy - side / 2.0,
                rect.x0 - gutter + side,
                cy + side / 2.0,
            );
            #[allow(
                clippy::arithmetic_side_effects,
                reason = "compose the chevron's local turn with the frame transform"
            )]
            let transform = ctx.transform
                * Affine::rotate_about(
                    std::f64::consts::FRAC_PI_2 * turn.clamp(0.0, 1.0),
                    chevron.center(),
                );
            Icon::ChevronRight.draw(
                ctx.scene,
                transform,
                chevron,
                self.tone.map_or(theme.text_dim, |tone| tone.colour(theme)),
            );
        }
        let ink = if self.accent {
            theme.tokens.colors.intent.accent
        } else {
            match (self.level, self.tone) {
                (_, Some(tone)) => tone.colour(theme),
                (Level::Group, None) => theme.text_dim,
                (Level::Section, None) => theme.text_primary,
            }
        };
        ctx.text(&title, &style, ink, Point::new(rect.x0, top), wrap);
        if let Some(count) = self.count.filter(|_| show_count) {
            let label = count.to_string();
            let (w, h) = m.count_size(ctx.text, &label);
            let x = rect.x0 + f64::from(title_w).min(spare) + m.gap;
            paint_count(ctx, Rect::new(x, cy - h / 2.0, x + w, cy + h / 2.0), &label);
        }
        if let Some(count) = self.trailing_count.filter(|_| show_count) {
            let label = count.to_string();
            let (w, h) = ctx.text.measure_style(&label, None, &m.count);
            let x = rect.x1 - f64::from(w);
            ctx.text(
                &label,
                &m.count,
                if self.accent {
                    theme.tokens.colors.intent.accent
                } else {
                    self.tone.map_or(theme.text_dim, |tone| tone.colour(theme))
                },
                Point::new(x, cy - f64::from(h) / 2.0),
                None,
            );
        }
        if let (Some(label), Some(target)) = (self.action, self.action_rect(rect, ctx.text, theme))
        {
            let face = ButtonFace::new(target, label)
                .role(ButtonRole::Plain)
                .control_size(ControlSize::Small)
                .hovered(action.hovered)
                .pressed(action.pressed)
                .focused(action.focused)
                .disabled(action.disabled);
            Button::paint(ctx.scene, ctx.transform, ctx.text, theme, &face);
        }
    }

    pub fn accessibility(&self, rect: Rect) -> AccessNode {
        let mut node = AccessNode::new(Role::Label)
            .with_name(self.title)
            .with_level(usize::from(self.level.heading_level()))
            .with_bounds(rect);
        if let Some(count) = self.count.or(self.trailing_count) {
            node = node.with_value(count.to_string());
        }
        node
    }
}

/// A count in a quiet pill: `Caption` in tabular figures.
struct CountPill {
    label: String,
    rect: Rect,
    metrics: Option<HeaderMetrics>,
}

impl Widget for CountPill {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.metrics = Some(HeaderMetrics::new(theme));
        let style = Style {
            flex_shrink: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        _known: taffy::Size<Option<f32>>,
        _available: taffy::Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let Some(metrics) = &self.metrics else {
            return taffy::Size::ZERO;
        };
        let (w, h) = metrics.count_size(text, &self.label);
        taffy::Size {
            width: tilo_ui_base::num::f32_of_f64(w),
            height: tilo_ui_base::num::f32_of_f64(h),
        }
    }

    tilo_ui_base::rect_geometry!();

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        if self.rect.height() <= 0.0 {
            return;
        }
        paint_count(
            &mut PaintCtx::new(scene, transform, text, theme),
            self.rect,
            &self.label,
        );
    }

    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
    }

    fn name(&self) -> &'static str {
        "SectionCount"
    }

    fn accessibility(&self) -> Option<AccessNode> {
        Some(AccessNode::new(Role::StaticText).with_value(self.label.clone()))
    }
}

struct Chevron {
    expanded: Rc<Cell<bool>>,
    rect: Rect,
    /// Which way the chevron last painted, and which way the last presented
    /// frame showed it: it repaints only when the section opens or closes.
    painted: Option<bool>,
    presented: Option<bool>,
}

impl Chevron {
    fn new(expanded: Rc<Cell<bool>>) -> Self {
        Self {
            expanded,
            rect: Rect::ZERO,
            painted: None,
            presented: None,
        }
    }
}

impl Widget for Chevron {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let side = theme.tokens.metrics.icon_sm;
        let style = Style {
            flex_shrink: 0.0,
            size: Size::from_lengths(side, side),
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    tilo_ui_base::rect_geometry!();

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, _text, theme, mut env) = ctx.parts();
        let expanded = self.expanded.get();
        let icon = if expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        icon.draw(scene, transform, self.rect, theme.text_dim);
        self.painted = Some(expanded);
    }

    fn needs_redraw(&self) -> bool {
        self.presented != Some(self.expanded.get())
    }

    /// A chevron the frame left out (scrolled out of its view) shows nothing that could be stale:
    /// it rests as it stands, and is drawn whole once it comes back into view.
    fn mark_drawn(&mut self) {
        self.presented = Some(self.painted.take().unwrap_or_else(|| self.expanded.get()));
    }

    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
    }

    fn name(&self) -> &'static str {
        "SectionDisclosure"
    }
}

struct Disclosure {
    /// What the header is addressed by. It only shows what the page holds,
    /// so its binding is semantic, never an action on the app's resources.
    id: String,
    expanded: Rc<Cell<bool>>,
    on_toggle: Option<Box<dyn FnMut(bool)>>,
    interaction: Interaction,
    /// The press on the header; `interaction.pressed` mirrors it.
    press: tilo_ui_controls::pointer_replay::HeldPress,
    cursor: Point,
    toggled: bool,
}

impl Disclosure {
    fn set(&mut self, expanded: bool) -> bool {
        if self.expanded.get() == expanded {
            return false;
        }
        self.expanded.set(expanded);
        self.toggled = true;
        if let Some(on_toggle) = &mut self.on_toggle {
            on_toggle(expanded);
        }
        true
    }
}

struct HeaderRow {
    parts: Parts,
    has_leading: bool,
    title: String,
    level: Level,
    /// A trailing element ([`SectionHeader::trailing`]) before the action.
    has_trailing: bool,
    has_action: bool,
    has_chevron: bool,
    disclosure: Option<Disclosure>,
    /// The hover, press and focus the header painted under its row, and
    /// where, this frame and as the last presented frame showed them: the
    /// row repaints its box only when they change.
    painted: Option<(Interaction, Rect)>,
    presented: Option<(Interaction, Rect)>,
    /// How large a control must be for the input the header is used with
    /// (`InteractionEnvironment::minimum_target`): the disclosure's target is at least this, so a
    /// finger on a one-line band still presses it.
    minimum_target: f64,
}

impl HeaderRow {
    fn own_paint_changed(&self) -> bool {
        self.disclosure.as_ref().map(|d| d.interaction) != self.presented.map(|(state, _)| state)
    }

    fn action_rect(&self) -> Option<Rect> {
        if !self.has_action {
            return None;
        }
        let index = self.parts.children.len() - 1 - usize::from(self.has_chevron);
        self.parts.children.get(index).map(|child| child.get_rect())
    }
}

impl Widget for HeaderRow {
    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let mut changed = false;
        for child in &mut self.parts.children {
            changed |= child.update(state, path);
        }
        changed
    }

    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        for child in &mut self.parts.children {
            child.sync(state, path);
        }
    }

    fn mark_drawn(&mut self) {
        self.presented = self.painted;
        for child in &mut self.parts.children {
            child.mark_drawn();
        }
    }

    fn needs_redraw(&self) -> bool {
        self.own_paint_changed()
            || self
                .parts
                .children
                .iter()
                .any(|child| child.needs_redraw() || child.needs_animation_frame())
    }

    /// Where its hover, press or focus changed, and what its parts changed:
    /// a header the pointer is not on repaints nothing.
    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        if self.painted != self.presented {
            regions.extend(
                [self.painted, self.presented]
                    .into_iter()
                    .flatten()
                    .map(|(_, rect)| rect),
            );
        }
        for child in &self.parts.children {
            child.collect_damage(regions);
        }
    }

    fn wants_pointer_capture(&self) -> bool {
        self.parts
            .children
            .iter()
            .any(|child| child.wants_pointer_capture())
    }

    fn get_rect(&self) -> Rect {
        self.parts.rect
    }

    fn name(&self) -> &'static str {
        "SectionHeader"
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.parts.apply_layout(taffy, node, origin);
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.parts
            .children
            .iter()
            .map(|child| child.as_ref())
            .collect()
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        for child in &self.parts.children {
            visitor(child.as_ref());
        }
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.parts
            .children
            .iter_mut()
            .map(|child| child.as_mut() as &mut (dyn Widget + '_))
            .collect()
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let m = HeaderMetrics::new(theme);
        let node = self.parts.build(
            Style {
                display: taffy::Display::Flex,
                flex_direction: taffy::FlexDirection::Row,
                align_items: Some(taffy::AlignItems::Center),
                gap: Size {
                    width: length(theme.tokens.spacing.rhythm.related),
                    height: length(0.0_f32),
                },
                size: Size {
                    width: percent(1.0_f32),
                    height: auto(),
                },
                min_size: Size {
                    width: auto(),
                    height: length(tilo_ui_base::num::f32_of_f64(
                        m.height(f64::from(theme.text(self.level.role()).line_height_px())),
                    )),
                },
                flex_shrink: 0.0,
                ..Default::default()
            },
            taffy,
            theme,
            map,
        );
        if self.has_leading
            && let Some(&leading) = self.parts.nodes.first()
            && let Ok(style) = taffy.style(leading)
        {
            let mut style = style.clone();
            style.flex_shrink = 0.0;
            let _ = taffy.set_style(leading, style);
        }
        if let Some(&title) = self.parts.nodes.get(usize::from(self.has_leading))
            && let Ok(style) = taffy.style(title)
        {
            let mut style = style.clone();
            style.flex_shrink = 1.0;
            style.min_size.width = length(0.0_f32);
            let _ = taffy.set_style(title, style);
        }
        if self.has_trailing
            && let Some(index) = self
                .parts
                .nodes
                .len()
                .checked_sub(1 + usize::from(self.has_action) + usize::from(self.has_chevron))
            && let Some(&trailing) = self.parts.nodes.get(index)
            && let Ok(style) = taffy.style(trailing)
        {
            let mut style = style.clone();
            style.margin.left = auto();
            style.flex_shrink = 0.0;
            let _ = taffy.set_style(trailing, style);
        }
        let trailing_index = if self.has_action {
            self.parts
                .nodes
                .len()
                .checked_sub(1 + usize::from(self.has_chevron))
        } else if self.has_chevron {
            self.parts.nodes.len().checked_sub(1)
        } else {
            None
        };
        if let Some(index) = trailing_index
            && let Some(&trailing) = self.parts.nodes.get(index)
            && let Ok(style) = taffy.style(trailing)
        {
            let mut style = style.clone();
            if !self.has_trailing {
                style.margin.left = auto();
            }
            let _ = taffy.set_style(trailing, style);
        }
        map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        node
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let held = self
            .parts
            .children
            .iter()
            .any(|child| tilo_ui_base::widget::holds_pointer(child.as_ref()));
        tilo_ui_base::widget::route_to_children(
            &mut self.parts.children,
            &self.parts.nodes,
            event,
            ctx,
        );
        if *ctx.handled || held {
            return;
        }
        let rect = self.parts.rect;
        let action = self.action_rect();
        let title = self.title.as_str();
        let Some(disclosure) = &mut self.disclosure else {
            return;
        };
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                disclosure.cursor = ctx.logical(position);
                disclosure.interaction.hovered = rect.contains(disclosure.cursor)
                    && !action.is_some_and(|r| r.contains(disclosure.cursor));
            }
            WindowEvent::CursorLeft { .. } => disclosure.interaction.hovered = false,
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed if disclosure.interaction.hovered => {
                    disclosure.press.press(PressAt::one(title, rect));
                    disclosure.interaction.pressed = true;
                    *ctx.focus_target = Some(ctx.node_id);
                    *ctx.handled = true;
                }
                ElementState::Released => {
                    let over = disclosure.interaction.hovered;
                    let release = disclosure
                        .press
                        .release(over.then_some(PressAt::one(title, rect)));
                    disclosure.interaction.pressed = false;
                    *ctx.handled |= release.ended();
                    if release == Release::Click(()) {
                        let open = !disclosure.expanded.get();
                        disclosure.set(open);
                    }
                }
                ElementState::Pressed => {}
            },
            WindowEvent::KeyboardInput { event, .. }
                if disclosure.interaction.focused && event.state == ElementState::Pressed =>
            {
                let handled = match &event.logical_key {
                    Key::Named(NamedKey::ArrowRight) => {
                        disclosure.set(true);
                        true
                    }
                    Key::Named(NamedKey::ArrowLeft) => {
                        disclosure.set(false);
                        true
                    }
                    _ => false,
                };
                *ctx.handled |= handled;
            }
            _ => {}
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.painted = None;
        if let Some(disclosure) = &self.disclosure {
            let state = disclosure.interaction;
            let row = self.parts.rect.inflate(row_bleed(theme), 0.0);
            self.painted = Some((state, row));
            paint_row_selection(
                scene,
                transform,
                row,
                SelectionState::new(state.pressed, state.hovered, false),
                theme.tokens.colors.surfaces.content,
                theme,
            );
            if state.focused {
                tilo_ui_controls::widget::paint_focus_ring(
                    scene,
                    transform,
                    self.parts.rect.inflate(row_bleed(theme) - 2.0, -2.0),
                    f64::from(theme.tokens.radii.item) - 2.0,
                    theme,
                );
            }
        }
        self.parts.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            text,
            theme,
            env.clone(),
        ));
    }

    fn is_focusable(&self) -> bool {
        self.disclosure.is_some()
    }

    fn set_focus(&mut self, focused: bool) {
        if let Some(disclosure) = &mut self.disclosure {
            disclosure.interaction.focused = focused;
        }
    }

    fn is_focused(&self) -> bool {
        self.disclosure
            .as_ref()
            .is_some_and(|d| d.interaction.focused)
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        (self.disclosure.is_some() && self.parts.rect.contains(point))
            .then_some(winit::window::CursorIcon::Pointer)
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _root: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        use tilo_ui_base::a11y::Action;
        let Some(disclosure) = &mut self.disclosure else {
            return false;
        };
        match action {
            Action::Activate => {
                let open = !disclosure.expanded.get();
                disclosure.set(open)
            }
            Action::Expand => disclosure.set(true),
            Action::Collapse => disclosure.set(false),
            _ => false,
        }
    }

    fn take_structure_dirty(&mut self) -> bool {
        let mut dirty = self
            .disclosure
            .as_mut()
            .is_some_and(|d| std::mem::take(&mut d.toggled));
        for child in &mut self.parts.children {
            dirty |= child.take_structure_dirty();
        }
        dirty
    }

    /// The header's parts take the input the section is used with, and the disclosure's target
    /// grows to it: a one-line band is still a target for a finger.
    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.minimum_target = f64::from(environment.minimum_target());
        for child in &mut self.parts.children {
            child.set_interaction_environment(environment);
        }
    }

    fn accessibility(&self) -> Option<AccessNode> {
        let disclosure = self.disclosure.as_ref()?;
        let side = self.minimum_target;
        let band = self.parts.rect;
        let target = Rect::from_center_size(
            band.center(),
            (band.width().max(side), band.height().max(side)),
        );
        Some(
            AccessNode::new(Role::Button)
                .with_name(self.title.clone())
                .with_action_target(disclosure.id.clone())
                .with_bounds(target)
                .with_state(
                    AccessState::new()
                        .focusable(true)
                        .focused(disclosure.interaction.focused)
                        .expanded(disclosure.expanded.get()),
                ),
        )
    }
}

pub struct Section {
    pub parts: Parts,
    has_header: bool,
    /// The header's title and level, kept so a later `collapsible` can
    /// rebuild the header around them.
    header: Option<String>,
    expanded: Option<Rc<Cell<bool>>>,
    labels: crate::widget::property_list::PropertyColumn,
    choosers: crate::widget::dropdown::ChooserColumn,
    /// The space laid out above each item: where a band on its way stands,
    /// and how far what follows it moves (`widget::Disclosing`).
    gaps: Vec<f64>,
    ghosts: tilo_ui_base::widget::Ghosts,
    motion: tilo_ui_base::tokens::EffectiveMotion,
    feel: tilo_ui_base::motion::Feel,
    pointer: Option<Rc<Cell<bool>>>,
    structure: tilo_ui_base::widget::StructureChange,
    /// What the section is called where a scroll is asked to show it (`Scrollable::keep_in_view`):
    /// a place of the window that is a section of its page.
    named: Option<String>,
}

impl Section {
    /// Stack `items` `rhythm.sibling` apart.
    pub fn new(items: Vec<Element>) -> Self {
        Self {
            parts: Parts::new(items),
            has_header: false,
            header: None,
            expanded: None,
            labels: crate::widget::property_list::PropertyColumn::new(),
            choosers: crate::widget::dropdown::ChooserColumn::default(),
            gaps: Vec::new(),
            ghosts: tilo_ui_base::widget::Ghosts::default(),
            motion: tilo_ui_base::tokens::EffectiveMotion::default(),
            feel: tilo_ui_base::motion::Feel::Standard,
            pointer: None,
            structure: tilo_ui_base::widget::StructureChange::None,
            named: None,
        }
    }

    /// Whether a heading stands over what it holds: what a place inside it is shown with.
    pub(crate) fn is_titled(&self) -> bool {
        self.has_header
    }

    /// Call the section `name`, which a scroll holding it is asked to show it by.
    pub fn set_named(&mut self, name: Option<String>) {
        self.named = name;
    }

    /// Play its content arriving and leaving at `feel` rather than the theme's pace.
    #[must_use]
    pub fn with_feel(mut self, feel: tilo_ui_base::motion::Feel) -> Self {
        self.feel = feel;
        self
    }

    /// [`Self::with_feel`] on a section already built.
    pub fn set_feel(&mut self, feel: tilo_ui_base::motion::Feel) {
        self.feel = feel;
    }

    /// Keep `over` saying whether the pointer is over the section: a host
    /// that reorders the section's rows holds them still while it is, so no
    /// row moves under the pointer.
    #[must_use]
    pub fn pointer_over(mut self, over: Rc<Cell<bool>>) -> Self {
        self.pointer = Some(over);
        self
    }

    /// While a band moves in the section, how far below its laid-out place
    /// each shown item is drawn, then how much taller the section is drawn.
    fn follower_shifts(&self) -> Option<Vec<f64>> {
        let gaps = &self.gaps;
        let shown = self.shown();
        let shifts = tilo_ui_base::widget::follower_shifts(
            self.parts.children.iter().take(shown).map(|child| &**child),
            |index| gaps.get(index).copied().unwrap_or(0.0),
        );
        self.ghosts
            .shift(shifts, shown.min(self.parts.children.len()))
    }

    pub fn titled(title: impl Into<String>, items: Vec<Element>) -> Self {
        Self::new(items).with_header(SectionHeader::heading(title))
    }

    #[must_use]
    pub fn with_header(mut self, header: SectionHeader) -> Self {
        self.header = Some(header.title.clone());
        let disclosure = self.expanded.as_ref().map(|expanded| Disclosure {
            id: format!("disclosure:{}", header.title),
            expanded: Rc::clone(expanded),
            on_toggle: None,
            interaction: Interaction::default(),
            press: tilo_ui_controls::pointer_replay::HeldPress::default(),
            cursor: Point::ZERO,
            toggled: false,
        });
        self.set_header_row(header.into_widget(disclosure));
        self
    }

    fn set_header_row(&mut self, row: HeaderRow) {
        let row: Element = Box::new(row);
        if self.has_header
            && let Some(slot) = self.parts.children.first_mut()
        {
            *slot = row;
        } else {
            self.parts.children.insert(0, row);
            self.has_header = true;
        }
    }

    /// Make the section a disclosure: its header shows a chevron and toggles the items with a
    /// pointer, the keyboard (Enter, Space, the arrow keys) and assistive technology.
    #[must_use]
    pub fn collapsible(self) -> Self {
        self.collapsible_with(true, None)
    }

    /// [`Self::collapsible`], starting collapsed.
    #[must_use]
    pub fn collapsed(self) -> Self {
        self.collapsible_with(false, None)
    }

    /// Run `f` with the new state each time the section opens or closes:
    /// what the window shows, never an edit.
    #[must_use]
    pub fn on_expand(self, f: impl FnMut(bool) + 'static) -> Self {
        let expanded = self.expanded.as_ref().is_none_or(|e| e.get());
        self.collapsible_with(expanded, Some(Box::new(f)))
    }

    fn collapsible_with(mut self, expanded: bool, on_toggle: Option<Box<dyn FnMut(bool)>>) -> Self {
        self.make_collapsible(expanded, on_toggle);
        self
    }

    /// [`Self::collapsible_with`] on a section already built.
    fn make_collapsible(&mut self, expanded: bool, on_toggle: Option<Box<dyn FnMut(bool)>>) {
        let state = Rc::new(Cell::new(expanded));
        self.expanded = Some(Rc::clone(&state));
        let Some(title) = self.header.clone() else {
            return;
        };
        if self.has_header
            && let Some(first) = self.parts.children.first_mut()
            && let Some(row) = first
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<HeaderRow>())
        {
            let had_chevron = row.has_chevron;
            row.disclosure = Some(Disclosure {
                id: format!("disclosure:{title}"),
                expanded: Rc::clone(&state),
                on_toggle,
                interaction: Interaction::default(),
                press: tilo_ui_controls::pointer_replay::HeldPress::default(),
                cursor: Point::ZERO,
                toggled: false,
            });
            if had_chevron {
                if let Some(chevron) = row
                    .parts
                    .children
                    .last_mut()
                    .and_then(|c| c.as_any_mut().and_then(|any| any.downcast_mut::<Chevron>()))
                {
                    chevron.expanded = Rc::clone(&state);
                }
            } else {
                row.parts.children.push(Box::new(Chevron::new(state)));
                row.has_chevron = true;
            }
            row.title = title;
        }
    }

    /// Address a collapsible section's header by `id` rather than by its
    /// title, for a page holding several disclosures of the same title.
    /// Call after [`Self::collapsible`] or [`Self::collapsed`].
    #[must_use]
    pub fn disclosure_id(mut self, id: impl Into<String>) -> Self {
        if self.has_header
            && let Some(disclosure) = self
                .parts
                .children
                .first_mut()
                .and_then(|first| first.as_any_mut())
                .and_then(|any| any.downcast_mut::<HeaderRow>())
                .and_then(|row| row.disclosure.as_mut())
        {
            disclosure.id = id.into();
        }
        self
    }

    /// Open the section where it is collapsed over the place `name` names
    /// ([`Widget::kept_in_view`]), the way its header opens it: a link to a place inside it
    /// shows the place, not the closed band. Whether it opened.
    pub(crate) fn open_to(&mut self, name: &str) -> bool {
        fn holds(widget: &dyn Widget, name: &str) -> bool {
            widget.kept_in_view() == Some(name)
                || widget
                    .children()
                    .into_iter()
                    .any(|child| holds(child, name))
        }
        if self.is_expanded()
            || !self
                .parts
                .children
                .iter()
                .skip(self.shown())
                .any(|child| holds(child.as_ref(), name))
        {
            return false;
        }
        let header = self
            .has_header
            .then(|| self.parts.children.first_mut())
            .flatten()
            .and_then(|first| first.as_any_mut())
            .and_then(|any| any.downcast_mut::<HeaderRow>())
            .and_then(|row| row.disclosure.as_mut());
        if let Some(disclosure) = header {
            disclosure.set(true)
        } else {
            self.set_expanded(true);
            self.structure = tilo_ui_base::widget::StructureChange::Rebuild;
            true
        }
    }

    pub fn is_expanded(&self) -> bool {
        self.expanded.as_ref().is_none_or(|e| e.get())
    }

    pub fn set_expanded(&mut self, expanded: bool) {
        if let Some(state) = &self.expanded {
            state.set(expanded);
        }
    }

    fn shown(&self) -> usize {
        if self.is_expanded() {
            self.parts.children.len()
        } else {
            usize::from(self.has_header)
        }
    }
}

impl Widget for Section {
    fn holds_parts(&self) -> bool {
        true
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let mut changed = false;
        for child in &mut self.parts.children {
            changed |= child.update(state, path);
        }
        changed
    }

    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        for child in &mut self.parts.children {
            child.sync(state, path);
        }
    }

    /// Its choosers take the width they share, once each has offered its own.
    fn size_before_solve(
        &mut self,
        tree: &mut TaffyTree<()>,
        _node: NodeId,
        _text: &mut TextRenderer,
    ) {
        for child in &mut self.parts.children {
            self.choosers.fit(child.as_mut(), tree);
        }
    }

    fn mark_drawn(&mut self) {
        for child in &mut self.parts.children {
            child.mark_drawn();
        }
    }

    fn wants_pointer_capture(&self) -> bool {
        self.parts
            .children
            .iter()
            .any(|child| child.wants_pointer_capture())
    }

    fn get_rect(&self) -> Rect {
        self.parts.rect
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        if let Some(shifts) = self.follower_shifts() {
            let mut rect = self.parts.rect;
            rect.y1 += shifts.last().copied().unwrap_or(0.0).max(0.0);
            regions.push(rect);
            return;
        }
        for child in &self.parts.children {
            child.collect_damage(regions);
        }
    }

    fn name(&self) -> &'static str {
        "Section"
    }

    fn kept_in_view(&self) -> Option<&str> {
        self.named.as_deref()
    }

    fn take_structure_dirty(&mut self) -> bool {
        let mut dirty = std::mem::take(&mut self.structure).rebuilds();
        for child in &mut self.parts.children {
            dirty |= child.take_structure_dirty();
        }
        dirty
    }

    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        let mut change = std::mem::take(&mut self.structure);
        for child in &mut self.parts.children {
            change = change.join(child.take_structure_change());
        }
        change
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.motion = self.feel.over(theme.motion());
        self.share_trailing_column(theme);
        let rhythm = &theme.tokens.spacing.rhythm;
        let node = self.parts.build(
            Style {
                display: taffy::Display::Grid,
                grid_template_columns: vec![taffy::style_helpers::minmax(
                    length(0.0_f32),
                    taffy::style_helpers::fr(1.0_f32),
                )],
                align_content: Some(taffy::AlignContent::Start),
                size: Size {
                    width: percent(1.0_f32),
                    height: auto(),
                },
                min_size: Size {
                    width: length(0.0_f32),
                    height: auto(),
                },
                flex_shrink: 0.0,
                ..Default::default()
            },
            taffy,
            theme,
            map,
        );
        // Each item's distance from the one above: `related` under the header (it belongs to
        // its items), nothing between consecutive list rows (one list), `sibling` otherwise.
        self.choosers.reset();
        for child in &mut self.parts.children {
            if let Some(list) = child
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<crate::widget::PropertyList>())
            {
                list.join_column(&self.labels);
            } else {
                self.choosers.join(child.as_mut());
            }
        }
        let rows = self.row_flags();
        let shown = self.shown();
        self.gaps = vec![0.0; self.parts.nodes.len()];
        for (index, &node) in self.parts.nodes.iter().enumerate() {
            let Ok(style) = taffy.style(node) else {
                continue;
            };
            let mut style = style.clone();
            if index >= shown {
                style.display = taffy::Display::None;
            } else if index > 0 {
                let gap = if self.has_header && index == 1 {
                    rhythm.related
                } else if rows.get(index - 1).copied().unwrap_or(false)
                    && rows.get(index).copied().unwrap_or(false)
                {
                    0.0
                } else {
                    rhythm.sibling
                };
                style.margin.top = length(gap);
                if let Some(laid) = self.gaps.get_mut(index) {
                    *laid = f64::from(gap);
                }
            }
            let _ = taffy.set_style(node, style);
        }
        map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        node
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.parts.apply_layout(taffy, node, origin);
        let shown = self.shown();
        let gaps = &self.gaps;
        tilo_ui_base::widget::place_bands(
            self.parts.children.iter_mut().take(shown),
            self.parts.rect,
            |index| gaps.get(index).copied().unwrap_or(0.0),
        );
        let shown = shown.min(self.parts.children.len());
        self.ghosts.find(
            "Section",
            &mut self.parts.children[..shown],
            self.parts.rect,
            |index| {
                let above = if index == 0 { 1 } else { index };
                gaps.get(above).copied().unwrap_or(0.0)
            },
            self.motion,
        );
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.sync_rows(text, theme);
        let shown = self.shown();
        let shifts = self.follower_shifts();
        for (index, child) in self.parts.children.iter_mut().take(shown).enumerate() {
            let dy = shifts
                .as_deref()
                .and_then(|shifts| shifts.get(index).copied())
                .unwrap_or(0.0);
            child.draw_child(
                scene,
                transform * Affine::translate((0.0, dy)),
                text,
                theme,
                &env,
            );
        }
        self.ghosts.retain_drawn();
        self.ghosts.draw(scene, transform, shifts.as_deref());
    }

    fn needs_animation_frame(&self) -> bool {
        !self.ghosts.is_empty()
            || tilo_ui_base::widget::defaults::needs_animation_frame(&|visit| {
                self.for_each_child(visit)
            })
    }

    fn needs_redraw(&self) -> bool {
        !self.ghosts.is_empty()
            || tilo_ui_base::widget::defaults::needs_redraw(&|visit| self.for_each_child(visit))
    }

    fn disclosing(&self) -> Option<tilo_ui_base::widget::Disclosing> {
        let shifts = self.follower_shifts()?;
        let gaps = &self.gaps;
        Some(tilo_ui_base::widget::Disclosing::of_column(
            &shifts,
            self.parts
                .children
                .iter()
                .take(self.shown())
                .map(|child| &**child),
            |index| gaps.get(index).copied().unwrap_or(0.0),
        ))
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if let Some(over) = &self.pointer {
            match event {
                WindowEvent::CursorMoved { position, .. } => {
                    over.set(self.parts.rect.contains(ctx.logical(position)));
                }
                WindowEvent::CursorLeft { .. } => over.set(false),
                _ => {}
            }
        }
        let shown = self.shown();
        if let Some(shifts) = self.follower_shifts() {
            let shown = shown.min(self.parts.nodes.len());
            tilo_ui_base::widget::route_to_shifted_children(
                &mut self.parts.children[..shown],
                &self.parts.nodes[..shown],
                Some(&shifts),
                event,
                ctx,
            );
            return;
        }
        let shown = shown
            .min(self.parts.nodes.len())
            .min(self.parts.children.len());
        tilo_ui_base::widget::route_to_children(
            &mut self.parts.children[..shown],
            &self.parts.nodes[..shown],
            event,
            ctx,
        );
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.parts
            .children
            .iter()
            .take(self.shown())
            .map(|child| child.as_ref())
            .collect()
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        for child in self.parts.children.iter().take(self.shown()) {
            visitor(child.as_ref());
        }
    }

    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        for child in &self.parts.children {
            visitor(child.as_ref());
        }
        true
    }

    /// It places the children it shows: it asks layout when one of them does, and a section
    /// showing none has nothing to size.
    fn is_layout_dirty(&self) -> bool {
        self.parts
            .children
            .iter()
            .take(self.shown())
            .any(|child| child.is_layout_dirty())
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        let shown = self.shown();
        self.parts
            .children
            .iter_mut()
            .take(shown)
            .map(|child| child.as_mut() as &mut (dyn Widget + '_))
            .collect()
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

impl Section {
    fn row_mut(child: &mut Element) -> Option<&mut crate::widget::ListRow> {
        child
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<crate::widget::ListRow>())
    }

    fn row_flags(&mut self) -> Vec<bool> {
        self.parts
            .children
            .iter_mut()
            .map(|child| {
                child.as_any_mut().is_some_and(|any| {
                    any.is::<crate::widget::ListRow>() || any.is::<crate::widget::DisclosureRow>()
                })
            })
            .collect()
    }

    /// Bring the rows of the section into one list: one lift across adjacent selected rows, and
    /// one leading column — a badge, glyph, face or check, whichever each row leads with — so
    /// every title in the section starts at one edge, whichever block or line stands between two
    /// rows.
    fn sync_rows(&mut self, text: &mut TextRenderer, theme: &Theme) {
        self.sync_row_join();
        let mut widths = Vec::new();
        for child in &mut self.parts.children {
            if let Some(row) = Self::row_mut(child) {
                widths.push(row.with_face(|face| face.leading_width(text, theme)));
            }
        }
        let shared =
            (widths.len() > 1).then(|| widths.iter().copied().fold(0.0_f64, f64::max).ceil());
        for child in &mut self.parts.children {
            if let Some(row) = Self::row_mut(child) {
                row.set_shared_leading(shared);
            }
        }
    }

    /// One column of trailing controls per run of consecutive list rows:
    /// where a row's control has marks after it (a status dot, a check, a
    /// chevron), every row's control keeps that width, and a run whose
    /// controls have none keeps them on the edge.
    fn share_trailing_column(&mut self, theme: &Theme) {
        let marks: Vec<Option<f64>> = self
            .parts
            .children
            .iter_mut()
            .map(|child| Self::row_mut(child).map(|row| row.marks_after_trailing(theme)))
            .collect();
        let mut start = 0;
        while start < marks.len() {
            if marks.get(start).is_some_and(Option::is_none) {
                start += 1;
                continue;
            }
            let end = (start..marks.len())
                .find(|&i| marks.get(i).is_some_and(Option::is_none))
                .unwrap_or(marks.len());
            let widest = marks
                .get(start..end)
                .unwrap_or_default()
                .iter()
                .flatten()
                .copied()
                .fold(0.0, f64::max);
            let shared = (widest > 0.0).then_some(widest);
            for child in self.parts.children.iter_mut().take(end).skip(start) {
                if let Some(row) = Self::row_mut(child) {
                    row.set_shared_after_trailing(shared);
                }
            }
            start = end;
        }
    }

    /// A selected row's lift joins a selected neighbour: rows are one lift and one edge, with
    /// no rule between them.
    pub fn sync_row_join(&mut self) {
        // Each item's selection when it is a row of the list (a disclosure
        // row is never selected), `None` when it is not a row.
        let selected: Vec<Option<bool>> = self
            .parts
            .children
            .iter_mut()
            .map(|child| {
                child.as_any_mut().and_then(|any| {
                    if let Some(row) = any.downcast_mut::<crate::widget::ListRow>() {
                        Some(row.is_selected())
                    } else {
                        any.is::<crate::widget::DisclosureRow>().then_some(false)
                    }
                })
            })
            .collect();
        for (index, child) in self.parts.children.iter_mut().enumerate() {
            let next = selected.get(index + 1).copied().flatten();
            let previous = index
                .checked_sub(1)
                .and_then(|i| selected.get(i).copied().flatten());
            let Some(any) = child.as_any_mut() else {
                continue;
            };
            if let Some(row) = any.downcast_mut::<crate::widget::ListRow>() {
                row.set_join(RowJoin::new(
                    previous.unwrap_or(false),
                    next.unwrap_or(false),
                ));
            }
        }
    }
}

/// A non-interactive status: a [`RowStatus`] dot and a `Caption` sentence on
/// the content edge ("Engine running", "3 containers stopped"), for a list's
/// footer or a detail's state.
pub struct StatusLine {
    status: RowStatus,
    text: String,
    rect: Rect,
    style: Option<TextStyle>,
    dot: f64,
    gap: f64,

    /// Input or a new document value changed what this widget paints: it
    /// repaints once, and rests after the frame draws it.
    dirty: bool,
    layout_dirty: bool,
}

impl StatusLine {
    fn with(status: RowStatus, text: impl Into<String>) -> Self {
        Self {
            dirty: true,
            layout_dirty: true,
            status,
            text: text.into(),
            rect: Rect::ZERO,
            style: None,
            dot: 0.0,
            gap: 0.0,
        }
    }

    pub fn active(text: impl Into<String>) -> Self {
        Self::with(RowStatus::Active, text)
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self::with(RowStatus::Warning, text)
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self::with(RowStatus::Error, text)
    }

    pub fn idle(text: impl Into<String>) -> Self {
        Self::with(RowStatus::Idle, text)
    }

    pub fn presence(person: &tilo_ui_base::component::Person, text: impl Into<String>) -> Self {
        Self::with(RowStatus::Presence(person.hue), text)
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.dirty = true;
        self.layout_dirty = true;
        self.text = text.into();
    }

    /// Replace what it says and the status it says it in, where the line stands: a count that
    /// moved, a connection that went from healthy to failing.
    pub fn set_status(&mut self, status: RowStatus, text: impl Into<String>) {
        self.dirty = true;
        self.status = status;
        self.set_text(text);
    }

    fn status(&self) -> RowStatus {
        self.status
    }
}

impl Widget for StatusLine {
    tilo_ui_base::described!();

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.style = Some(theme.text(TextRole::Caption));
        self.dot = f64::from(theme.tokens.spacing.s2);
        self.gap = f64::from(theme.tokens.spacing.rhythm.related);
        let style = Style {
            size: Size {
                width: percent(1.0_f32),
                height: auto(),
            },
            min_size: Size {
                width: length(0.0_f32),
                height: auto(),
            },
            flex_shrink: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let Some(style) = &self.style else {
            return taffy::Size::ZERO;
        };
        let width = known.width.unwrap_or(match available.width {
            taffy::AvailableSpace::Definite(w) => w,
            _ => f32::INFINITY,
        });
        let spare = (f64::from(width) - self.dot - self.gap).max(1.0);
        let (w, h) = text.measure_style(
            &self.text,
            Some(tilo_ui_base::num::f32_of_f64(spare)),
            style,
        );
        taffy::Size {
            width: if width.is_finite() {
                width
            } else {
                tilo_ui_base::num::f32_of_f64(f64::from(w) + self.dot + self.gap)
            },
            height: h,
        }
    }

    tilo_ui_base::rect_geometry!(measured);

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        let style = theme.text(TextRole::Caption);
        let line = f64::from(style.line_height_px());
        let dot = f64::from(theme.tokens.spacing.s2);
        let gap = f64::from(theme.tokens.spacing.rhythm.related);
        scene.fill(
            Fill::NonZero,
            transform,
            self.status().colour(theme),
            None,
            &Circle::new(
                Point::new(self.rect.x0 + dot / 2.0, self.rect.y0 + line / 2.0),
                dot / 2.0,
            ),
        );
        let x = self.rect.x0 + dot + gap;
        PaintCtx::new(scene, transform, text, theme).text(
            &self.text,
            &style,
            theme.text_dim,
            Point::new(x, self.rect.y0),
            Some(tilo_ui_base::num::f32_of_f64((self.rect.x1 - x).max(1.0))),
        );
    }

    fn needs_redraw(&self) -> bool {
        tilo_ui_base::widget::redraw_or_children(self.dirty, self)
    }
    fn mark_drawn(&mut self) {
        self.dirty = false;
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
    }

    fn name(&self) -> &'static str {
        "StatusLine"
    }

    fn accessibility(&self) -> Option<AccessNode> {
        let value = match self.status().spoken() {
            Some(spoken) => format!("{spoken}: {}", self.text),
            None => self.text.clone(),
        };
        Some(
            AccessNode::new(Role::StaticText)
                .with_value(value)
                .with_bounds(self.rect),
        )
    }
}

/// The head of a detail view: an avatar or an icon, the object's name in
/// `Title` and one `Caption` line under it, `rhythm.tight` apart, on the
/// content edge ("Ada Lovelace / ada@example.org", a password's site).
pub struct ObjectHeader {
    title: String,
    caption: Option<String>,
    lead: Option<ObjectLead>,
    rect: Rect,
    metrics: Option<ObjectMetrics>,
    dirty: bool,
    layout_dirty: bool,
}

enum ObjectLead {
    Avatar {
        name: String,
        identity: String,
        image: Option<vello::peniko::ImageData>,
        square: bool,
    },
    Icon(Icon),
}

#[derive(Clone, Debug)]
struct ObjectMetrics {
    title: TextStyle,
    caption: TextStyle,
    tight: f64,
    gap: f64,
    lead: f64,
}

impl ObjectMetrics {
    fn new(theme: &Theme) -> Self {
        Self {
            title: theme.text(TextRole::Title),
            caption: theme.text(TextRole::Caption),
            tight: f64::from(theme.tokens.spacing.rhythm.tight),
            gap: f64::from(theme.tokens.spacing.rhythm.sibling),
            lead: tilo_ui_base::widget::AvatarSize::Large.side(theme),
        }
    }
}

impl ObjectHeader {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            caption: None,
            lead: None,
            rect: Rect::ZERO,
            metrics: None,
            dirty: true,
            layout_dirty: true,
        }
    }

    fn set_object(&mut self, title: String, caption: Option<String>, lead: Option<ObjectLead>) {
        self.dirty = true;
        self.layout_dirty = true;
        self.title = title;
        self.caption = caption;
        self.lead = lead;
    }

    #[must_use]
    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = Some(caption.into());
        self
    }

    #[must_use]
    pub fn avatar(mut self, name: impl Into<String>, identity: impl Into<String>) -> Self {
        self.lead = Some(ObjectLead::Avatar {
            name: name.into(),
            identity: identity.into(),
            image: None,
            square: false,
        });
        self
    }

    #[must_use]
    pub fn avatar_image(mut self, picture: vello::peniko::ImageData) -> Self {
        if let Some(ObjectLead::Avatar { image, .. }) = &mut self.lead {
            *image = Some(picture);
        }
        self
    }

    #[must_use]
    pub fn square(mut self) -> Self {
        if let Some(ObjectLead::Avatar { square, .. }) = &mut self.lead {
            *square = true;
        }
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: Icon) -> Self {
        self.lead = Some(ObjectLead::Icon(icon));
        self
    }

    fn text_x(&self, m: &ObjectMetrics) -> f64 {
        if self.lead.is_some() {
            m.lead + m.gap
        } else {
            0.0
        }
    }

    fn block(&self, text: &mut TextRenderer, m: &ObjectMetrics, width: f64) -> (f64, f64) {
        let spare = tilo_ui_base::num::f32_of_f64((width - self.text_x(m)).max(1.0));
        let title = f64::from(text.measure_style(&self.title, Some(spare), &m.title).1);
        let caption = self.caption.as_ref().map_or(0.0, |caption| {
            m.tight + f64::from(text.measure_style(caption, Some(spare), &m.caption).1)
        });
        (title, caption)
    }
}

impl Widget for ObjectHeader {
    tilo_ui_base::described!();

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.metrics = Some(ObjectMetrics::new(theme));
        let style = Style {
            size: Size {
                width: percent(1.0_f32),
                height: auto(),
            },
            min_size: Size {
                width: length(0.0_f32),
                height: auto(),
            },
            flex_shrink: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let Some(m) = self.metrics.clone() else {
            return taffy::Size::ZERO;
        };
        let width = known.width.unwrap_or(match available.width {
            taffy::AvailableSpace::Definite(w) => w,
            _ => 480.0,
        });
        let (title, caption) = self.block(text, &m, f64::from(width));
        let lead = if self.lead.is_some() { m.lead } else { 0.0 };
        taffy::Size {
            width,
            height: tilo_ui_base::num::f32_of_f64((title + caption).max(lead).ceil()),
        }
    }

    tilo_ui_base::rect_geometry!(measured);

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        let m = ObjectMetrics::new(theme);
        let mut ctx = PaintCtx::new(scene, transform, text, theme);
        let rect = self.rect;
        let (title_h, caption_h) = self.block(ctx.text, &m, rect.width());
        let top = rect.center().y - (title_h + caption_h) / 2.0;
        match &self.lead {
            Some(ObjectLead::Avatar {
                name,
                identity,
                image,
                square,
            }) => {
                let face = AvatarFace::new(name, identity).image(image.as_ref());
                let face = if *square { face.square() } else { face };
                face.paint(
                    &mut ctx,
                    Rect::new(
                        rect.x0,
                        rect.center().y - m.lead / 2.0,
                        rect.x0 + m.lead,
                        rect.center().y + m.lead / 2.0,
                    ),
                );
            }
            Some(ObjectLead::Icon(icon)) => {
                let side = f64::from(theme.tokens.metrics.icon_lg);
                icon.draw(
                    ctx.scene,
                    ctx.transform,
                    Rect::from_center_size(
                        Point::new(rect.x0 + m.lead / 2.0, rect.center().y),
                        (side, side),
                    ),
                    theme.text_dim,
                );
            }
            None => {}
        }
        let x = rect.x0 + self.text_x(&m);
        let spare = tilo_ui_base::num::f32_of_f64((rect.x1 - x).max(1.0));
        ctx.text(
            &self.title,
            &m.title,
            theme.text_primary,
            Point::new(x, top),
            Some(spare),
        );
        if let Some(caption) = &self.caption {
            ctx.text(
                caption,
                &m.caption,
                theme.text_dim,
                Point::new(x, top + title_h + m.tight),
                Some(spare),
            );
        }
    }

    tilo_ui_base::redraw_flag!();

    fn name(&self) -> &'static str {
        "ObjectHeader"
    }

    fn accessibility(&self) -> Option<AccessNode> {
        let mut node = AccessNode::new(Role::Label)
            .with_name(self.title.clone())
            .with_level(1)
            .with_bounds(self.rect);
        if let Some(caption) = &self.caption {
            node = node.with_value(caption.clone());
        }
        Some(node)
    }
}

mod component;
pub use component::SectionProps;

mod status_component;
pub use status_component::{ObjectHeaderProps, StatusLineProps};

/// What a section's tests read of it from outside the module.
#[cfg(feature = "test-support")]
impl Section {
    /// The row the section holds.
    #[must_use]
    pub fn test_parts(&self) -> &Parts {
        &self.parts
    }

    /// The row the section holds, to change.
    pub fn test_parts_mut(&mut self) -> &mut Parts {
        &mut self.parts
    }
}

#[cfg(test)]
#[path = "section_tests.rs"]
mod tests;
