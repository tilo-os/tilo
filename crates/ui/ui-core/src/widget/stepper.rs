//! `Stepper`: where a person is in a short sequence of steps (a setup
//! wizard, writing an image, an import).
//!
//! Each step is a station: a disc and its label, joined by a line. A done
//! step's disc is filled with the inverted fill and carries a check; the
//! current one is ringed in primary ink with its number and its label is
//! strong; later ones are ringed in tertiary ink. When the stations do not
//! fit the width, the stepper reads "Step 2 of 4" over the current step's
//! label instead; it never shows a bare "2/4".
//!
//! Before the first step starts (`current(None)`) every station waits. A
//! stepper with [`Stepper::on_station`] lets the person go back to a step
//! that is done: those stations take a pointer, focus and assistive
//! technology's activation.
//!
//! [`StepperFace`] paints the same geometry for immediate-mode callers, and
//! [`StepperFace::station_rects`] says where each station is.

use std::collections::HashMap;

use taffy::style_helpers::{auto, length, percent};
use taffy::{NodeId, Size, Style, TaffyTree};
use vello::kurbo::{Circle, Point, Rect, Stroke};
use vello::peniko::Fill;

use tilo_ui_base::icons::Icon;
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_controls::widget::activation::{Act, Targets};

use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::{
    component::Builders, component::Component, component::Described, component::Event,
    component::Value,
};
use tilo_ui_base::{text_render::TextRenderer, text_render::TextStyle};
use tilo_ui_base::{widget::TaffyTreeExt, widget::Widget};

/// The resolved geometry of a stepper in `theme`.
#[derive(Clone, Debug)]
struct StepMetrics {
    label: TextStyle,
    current: TextStyle,
    number: TextStyle,
    position: TextStyle,
    disc: f64,
    gap: f64,
    min_gap: f64,
    rule: f64,
    /// The compact form's progress track: its segments' height and the
    /// space between segments and above the track.
    track: f64,
    track_gap: f64,
}

impl StepMetrics {
    fn new(theme: &Theme) -> Self {
        let spacing = &theme.tokens.spacing;
        Self {
            label: theme.text(TextRole::Label),
            current: theme.text(TextRole::Label).strong(),
            number: theme.text(TextRole::Caption).numeric().strong(),
            position: theme.text(TextRole::Caption),
            disc: f64::from(theme.tokens.metrics.icon_lg),
            gap: f64::from(spacing.s2),
            min_gap: f64::from(spacing.s6),
            rule: f64::from(theme.tokens.metrics.chrome_rule_px),
            track: f64::from(spacing.s1),
            track_gap: f64::from(spacing.s1),
        }
    }

    fn line(text: &mut TextRenderer, style: &TextStyle) -> f64 {
        f64::from(text.measure_style("Ag", None, style).1)
    }
}

/// Immediate-mode stepper.
#[derive(Clone, Copy, Debug)]
pub struct StepperFace<'a> {
    steps: &'a [&'a str],
    /// `None` before the first step starts.
    current: Option<usize>,
    /// The station under the pointer, for a stepper that can go back.
    hovered: Option<usize>,
    /// The station with keyboard focus.
    focused: Option<usize>,
}

impl<'a> StepperFace<'a> {
    /// `current` is the index of the step in progress; steps before it are
    /// done. `current == steps.len()` means every step is done, `None` that
    /// none has started.
    #[must_use]
    pub fn new(steps: &'a [&'a str], current: impl Into<Option<usize>>) -> Self {
        Self {
            steps,
            current: current.into().map(|current| current.min(steps.len())),
            hovered: None,
            focused: None,
        }
    }

    #[must_use]
    pub fn hovered(mut self, station: Option<usize>) -> Self {
        self.hovered = station;
        self
    }

    /// The station with keyboard focus.
    #[must_use]
    pub fn focused(mut self, station: Option<usize>) -> Self {
        self.focused = station;
        self
    }

    fn is_done(&self, index: usize) -> bool {
        self.current.is_some_and(|current| index < current)
    }

    fn is_current(&self, index: usize) -> bool {
        self.current == Some(index)
    }

    /// Where each station (its disc and its label) is in `rect`; empty in
    /// the compact form, where no station shows.
    pub fn station_rects(&self, text: &mut TextRenderer, theme: &Theme, rect: Rect) -> Vec<Rect> {
        if self.steps.is_empty() || self.is_compact(text, theme, rect.width()) {
            return Vec::new();
        }
        let m = StepMetrics::new(theme);
        let (widths, join) = self.stations(text, &m, rect.width());
        let height = m.disc.max(StepMetrics::line(text, &m.current));
        let mut x = rect.x0;
        widths
            .iter()
            .map(|width| {
                let station = Rect::new(x, rect.y0, x + width, rect.y0 + height);
                x += width + join;
                station
            })
            .collect()
    }

    /// Each station's width and the join between stations at `width`.
    fn stations(&self, text: &mut TextRenderer, m: &StepMetrics, width: f64) -> (Vec<f64>, f64) {
        let widths: Vec<f64> = self
            .steps
            .iter()
            .map(|label| m.disc + m.gap + f64::from(text.measure_style(label, None, &m.current).0))
            .collect();
        let total: f64 = widths.iter().sum();
        let joins = tilo_ui_base::num::f64_of_usize(self.steps.len().saturating_sub(1));
        let join = if joins > 0.0 {
            ((width - total) / joins).max(m.min_gap)
        } else {
            0.0
        };
        (widths, join)
    }

    /// Whether the stations fit `width`, or the stepper shows its compact
    /// "Step n of m" form.
    pub fn is_compact(&self, text: &mut TextRenderer, theme: &Theme, width: f64) -> bool {
        let m = StepMetrics::new(theme);
        let needed: f64 = self
            .steps
            .iter()
            .map(|label| m.disc + m.gap + f64::from(text.measure_style(label, None, &m.current).0))
            .sum::<f64>()
            + tilo_ui_base::num::f64_of_usize(self.steps.len().saturating_sub(1)) * m.min_gap;
        needed > width
    }

    pub fn height(&self, text: &mut TextRenderer, theme: &Theme, width: f64) -> f64 {
        let m = StepMetrics::new(theme);
        if self.is_compact(text, theme, width) {
            StepMetrics::line(text, &m.position)
                + StepMetrics::line(text, &m.current)
                + m.track_gap * 2.0
                + m.track
        } else {
            m.disc.max(StepMetrics::line(text, &m.current))
        }
    }

    /// The "Step n of m" line of the compact form ("4 steps" before the
    /// first one starts).
    #[must_use]
    pub fn position_text(&self) -> String {
        match self.current {
            Some(current) => {
                let n = current.min(self.steps.len().saturating_sub(1)) + 1;
                tilo_ui_base::i18n::widget_format(
                    "widget-step-of",
                    &[("step", n.into()), ("total", self.steps.len().into())],
                )
            }
            None => tilo_ui_base::i18n::widget_format(
                "widget-steps-count",
                &[("count", self.steps.len().into())],
            ),
        }
    }

    /// The compact form's progress: one segment per step across `track`,
    /// in the stations' inks, so where the person is reads at a glance
    /// even when the stations do not fit. Done steps take the done disc's
    /// fill, the current one primary ink, later ones the ground's edge.
    fn paint_track(&self, ctx: &mut PaintCtx<'_>, track: Rect, m: &StepMetrics) {
        let colors = &ctx.theme.tokens.colors;
        let count = tilo_ui_base::num::f64_of_usize(self.steps.len());
        let segment = ((track.width() - m.track_gap * (count - 1.0)) / count).max(0.0);
        let mut x = track.x0;
        for index in 0..self.steps.len() {
            let ink = if self.is_done(index) {
                colors.intent.value_fill
            } else if self.is_current(index) {
                ctx.theme.text_primary
            } else {
                tilo_ui_base::surface::edge_on(colors.surfaces.content)
            };
            let piece = Rect::new(x, track.y0, x + segment, track.y1);
            ctx.fill_round(piece, track.height() / 2.0, ink);
            x += segment + m.track_gap;
        }
    }

    pub fn paint(&self, ctx: &mut PaintCtx<'_>, rect: Rect) {
        if self.steps.is_empty() || rect.width() <= 0.0 {
            return;
        }
        let theme = ctx.theme;
        let m = StepMetrics::new(theme);
        if self.is_compact(ctx.text, theme, rect.width()) {
            let position = self.position_text();
            ctx.text(&position, &m.position, theme.text_dim, rect.origin(), None);
            let label = self
                .steps
                .get(self.current.unwrap_or(0).min(self.steps.len() - 1))
                .copied()
                .unwrap_or_default();
            let label = ctx.text.elide_to_width_style(
                label,
                tilo_ui_base::num::f32_of_f64(rect.width()),
                &m.current,
            );
            let y = rect.y0 + StepMetrics::line(ctx.text, &m.position);
            ctx.text(
                &label,
                &m.current,
                theme.text_primary,
                Point::new(rect.x0, y),
                None,
            );
            let y = y + StepMetrics::line(ctx.text, &m.current) + m.track_gap * 2.0;
            self.paint_track(ctx, Rect::new(rect.x0, y, rect.x1, y + m.track), &m);
            return;
        }

        let colors = &theme.tokens.colors;
        let (widths, join) = self.stations(ctx.text, &m, rect.width());
        let cy = rect.y0 + m.disc.max(StepMetrics::line(ctx.text, &m.current)) / 2.0;
        let station_h = m.disc.max(StepMetrics::line(ctx.text, &m.current));
        let mut x = rect.x0;
        for (index, (label, width)) in self.steps.iter().zip(&widths).enumerate() {
            let centre = Point::new(x + m.disc / 2.0, cy);
            let radius = m.disc / 2.0;
            let done = self.is_done(index);
            let current = self.is_current(index);
            let station = Rect::new(x, rect.y0, x + width, rect.y0 + station_h)
                .inflate(m.gap / 2.0, m.gap / 2.0);
            if self.hovered == Some(index) {
                let radius = f64::from(theme.tokens.radii.detail);
                ctx.fill_round(
                    station,
                    radius,
                    colors.lift_on(colors.surfaces.content, 0.5),
                );
            }
            if self.focused == Some(index) {
                tilo_ui_controls::widget::paint_focus_ring(
                    ctx.scene,
                    ctx.transform,
                    station,
                    f64::from(theme.tokens.radii.detail),
                    theme,
                );
            }
            if done {
                ctx.scene.fill(
                    Fill::NonZero,
                    ctx.transform,
                    colors.intent.value_fill,
                    None,
                    &Circle::new(centre, radius),
                );
                let glyph = Rect::from_center_size(centre, (radius, radius));
                Icon::Check.draw(ctx.scene, ctx.transform, glyph, colors.surfaces.content);
            } else {
                let (ring, ink) = if current {
                    (theme.text_primary, theme.text_primary)
                } else {
                    (theme.text_tertiary, theme.text_tertiary)
                };
                ctx.scene.stroke(
                    &Stroke::new(m.rule * 1.5),
                    ctx.transform,
                    ring,
                    None,
                    &Circle::new(centre, radius - m.rule),
                );
                let number = (index + 1).to_string();
                let (w, h) = ctx.text.measure_style(&number, None, &m.number);
                ctx.text(
                    &number,
                    &m.number,
                    ink,
                    Point::new(centre.x - f64::from(w) / 2.0, centre.y - f64::from(h) / 2.0),
                    None,
                );
            }
            let style = if current { &m.current } else { &m.label };
            let ink = if current || done {
                theme.text_primary
            } else {
                theme.text_dim
            };
            let line = StepMetrics::line(ctx.text, style);
            ctx.text(
                label,
                style,
                ink,
                Point::new(x + m.disc + m.gap, cy - line / 2.0),
                None,
            );
            x += width;
            if index + 1 < self.steps.len() {
                let rule = Rect::new(
                    x + m.gap,
                    cy - m.rule / 2.0,
                    x + join - m.gap,
                    cy + m.rule / 2.0,
                );
                let ink = if done {
                    theme.text_dim
                } else {
                    tilo_ui_base::surface::edge_on(colors.surfaces.content)
                };
                ctx.scene
                    .fill(Fill::NonZero, ctx.transform, ink, None, &rule);
                x += join;
            }
        }
    }
}

/// A retained stepper. See the module docs.
pub struct Stepper {
    props: StepperProps,
    theme: Option<Theme>,
    rect: Rect,
    dirty: bool,
    id: String,
    on_station: Option<Box<dyn FnMut(usize)>>,
    /// Where each station was painted, for the pointer.
    stations: Vec<Rect>,
    pointer: Targets<usize>,
    focused: bool,
    focused_station: Option<usize>,
    /// What inputs the host has, from the frame: a station is a finger's target on touch.
    interaction: tilo_ui_base::interaction::InteractionEnvironment,
}

impl Stepper {
    pub fn new(steps: Vec<String>) -> Self {
        Self {
            props: StepperProps {
                steps,
                current: Some(0),
                station: tilo_ui_base::component::Event::None,
            },
            theme: None,
            rect: Rect::ZERO,
            dirty: true,
            id: "stepper".to_owned(),
            on_station: None,
            stations: Vec::new(),
            pointer: Targets::default(),
            focused: false,
            focused_station: None,
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
        }
    }

    /// See [`StepperFace::new`]: an index, or `None` before the first step.
    #[must_use]
    pub fn current(mut self, index: impl Into<Option<usize>>) -> Self {
        self.props.current = index
            .into()
            .map(|index| i64::try_from(index).unwrap_or(i64::MAX));
        self
    }

    pub fn set_current(&mut self, index: impl Into<Option<usize>>) {
        let index = index.into();
        if self.current_index() != index {
            self.props.current = index.map(|index| i64::try_from(index).unwrap_or(i64::MAX));
            self.dirty = true;
        }
    }

    /// The current station, as an index into the steps.
    fn current_index(&self) -> Option<usize> {
        self.props
            .current
            .and_then(|index| usize::try_from(index).ok())
    }

    /// Name the stepper; its stations are `<id>.station.<n>`.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Let the person go back to a step that is done: `f` gets the
    /// station's index, from a press, a key or a screen reader alike. Going
    /// back is where the window is, never an edit.
    #[must_use]
    pub fn on_station(mut self, f: impl FnMut(usize) + 'static) -> Self {
        self.on_station = Some(Box::new(f));
        self
    }

    /// How many steps it shows.
    #[must_use]
    pub fn count(&self) -> usize {
        self.props.steps.len()
    }

    /// Where each station is (empty in the compact form or before layout).
    pub fn station_rects(&self) -> &[Rect] {
        &self.stations
    }

    /// Whether the person can go to `index`: a step that is done, when the
    /// stepper has [`Self::on_station`].
    pub fn is_station_enabled(&self, index: usize) -> bool {
        self.on_station.is_some() && self.current_index().is_some_and(|current| index < current)
    }

    fn station_id(&self, index: usize) -> String {
        format!("{}.station.{index}", self.id)
    }

    fn enabled_stations(&self) -> Vec<usize> {
        (0..self.props.steps.len())
            .filter(|&index| self.is_station_enabled(index))
            .collect()
    }

    fn go_to(&mut self, index: usize) -> bool {
        if !self.is_station_enabled(index) {
            return false;
        }
        self.apply_station(index);
        true
    }

    /// Take the person to `index`: the press, the key and a screen reader's
    /// press all arrive here.
    fn apply_station(&mut self, index: usize) {
        if let Some(f) = &mut self.on_station {
            f(index);
        }
    }

    fn station_at(&self, point: Point) -> Option<usize> {
        self.targets()
            .into_iter()
            .find_map(|(index, rect)| rect.contains(point).then_some(index))
    }

    /// The stations a pointer can go to, and where each takes a press.
    fn targets(&self) -> Vec<(usize, Rect)> {
        (0..self.stations.len())
            .filter(|&index| self.is_station_enabled(index))
            .filter_map(|index| Some((index, self.station_target(index)?)))
            .collect()
    }

    /// Where a station may be pressed: its face grown to the host's minimum target about its
    /// centre, so a finger lands on it however short the label row.
    fn station_target(&self, index: usize) -> Option<Rect> {
        self.stations
            .get(index)
            .map(|rect| self.interaction.minimum_target_rect(*rect))
    }

    fn with_face<R>(&self, f: impl FnOnce(&StepperFace<'_>) -> R) -> R {
        let steps: Vec<&str> = self.props.steps.iter().map(String::as_str).collect();
        f(&StepperFace::new(&steps, self.current_index())
            .hovered(self.pointer.hovered())
            .focused(self.focused.then_some(self.focused_station).flatten()))
    }
}

impl Widget for Stepper {
    tilo_ui_base::described!();

    tilo_ui_base::provides!(dyn tilo_ui_base::widget::controls::ActionControls);

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.theme = Some(theme.clone());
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
        text_renderer: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let Some(theme) = self.theme.clone() else {
            return taffy::Size::ZERO;
        };
        let width = known.width.unwrap_or(match available.width {
            taffy::AvailableSpace::Definite(w) => w,
            _ => 0.0,
        });
        let height = self.with_face(|face| face.height(text_renderer, &theme, f64::from(width)));
        taffy::Size {
            width,
            height: tilo_ui_base::num::f32_of_f64(height),
        }
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        if rect != self.rect {
            self.dirty = true;
        }
        self.rect = rect;
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        if env.should_cull(self.rect) {
            return;
        }
        let rect = self.rect;
        let stations = self.with_face(|face| {
            let mut ctx = PaintCtx::new(scene, transform, text_renderer, theme);
            face.paint(&mut ctx, rect);
            face.station_rects(ctx.text, theme, rect)
        });
        // A station's bounds are what paint measured, and the nodes assistive technology reads
        // carry them. A stepper drawn for the first time — scrolled into view, or drawn as a
        // page's picture after the frame's tree was built — gains stations where a walk found
        // none, so the tree must be walked again rather than kept.
        if stations != self.stations {
            tilo_ui_base::widget::note_resource_presentation_changed();
        }
        self.stations = stations;
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        use winit::event::{ElementState, WindowEvent};
        if self.on_station.is_none() {
            return;
        }
        let targets = self.targets();
        match self.pointer.handle(event, ctx, &self.id, &targets) {
            Some(Act::Click(index)) => {
                self.go_to(index);
                self.dirty = true;
            }
            Some(_) => self.dirty = true,
            None => {}
        }
        match event {
            WindowEvent::KeyboardInput { event, .. }
                if self.focused && event.state == ElementState::Pressed =>
            {
                use winit::keyboard::{Key, NamedKey};
                let enabled = self.enabled_stations();
                let at = self
                    .focused_station
                    .and_then(|s| enabled.iter().position(|&e| e == s));
                match &event.logical_key {
                    Key::Named(NamedKey::ArrowRight) => {
                        self.focused_station = at
                            .map_or(enabled.first(), |i| enabled.get(i + 1).or(enabled.get(i)))
                            .copied();
                        self.dirty = true;
                        *ctx.handled = true;
                    }
                    Key::Named(NamedKey::ArrowLeft) => {
                        self.focused_station = at
                            .map_or(enabled.first(), |i| enabled.get(i.saturating_sub(1)))
                            .copied();
                        self.dirty = true;
                        *ctx.handled = true;
                    }
                    Key::Named(NamedKey::Enter | NamedKey::Space) => {
                        if let Some(index) = self.focused_station
                            && self.go_to(index)
                        {
                            *ctx.handled = true;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.station_at(point)
            .map(|_| winit::window::CursorIcon::Pointer)
    }

    fn is_focusable(&self) -> bool {
        !self.enabled_stations().is_empty()
    }

    fn set_focus(&mut self, focused: bool) {
        if focused != self.focused {
            self.focused = focused;
            if focused && self.focused_station.is_none() {
                self.focused_station = self.enabled_stations().last().copied();
            }
            self.dirty = true;
        }
    }

    fn is_focused(&self) -> bool {
        self.focused
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        if !matches!(action, tilo_ui_base::a11y::Action::Activate) {
            return false;
        }
        let Some(index) = (0..self.props.steps.len()).find(|&i| self.station_id(i) == target)
        else {
            return false;
        };
        self.go_to(index)
    }

    fn synthetic_accessibility_rect(&self, path: &[usize]) -> Option<Rect> {
        match path {
            [index] => self.station_target(*index),
            _ => None,
        }
    }

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.interaction = environment;
    }

    tilo_ui_base::redraw_flag!();

    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
    }

    fn name(&self) -> &'static str {
        "Stepper"
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn test_id(&self) -> Option<&str> {
        self.on_station.as_ref().map(|_| self.id.as_str())
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let label = self
            .props
            .steps
            .get(
                self.current_index()
                    .unwrap_or(0)
                    .min(self.props.steps.len().saturating_sub(1)),
            )
            .cloned()
            .unwrap_or_default();
        let position = self.with_face(|face| face.position_text());
        let mut node = AccessNode::new(Role::ProgressBar)
            .with_name(label)
            .with_value(position);
        if self.on_station.is_some() {
            node = node.with_children(
                self.enabled_stations()
                    .into_iter()
                    .map(|index| {
                        let mut station = AccessNode::new(Role::Button)
                            .with_name(self.props.steps.get(index).cloned().unwrap_or_default())
                            .with_state(
                                AccessState::new()
                                    .focusable(true)
                                    .focused(self.focused && self.focused_station == Some(index)),
                            )
                            .with_action_target(self.station_id(index));
                        if let Some(target) = self.station_target(index) {
                            station = station.with_bounds(target);
                        }
                        station
                    })
                    .collect(),
            );
        }
        Some(node)
    }
}

impl tilo_ui_base::widget::controls::ActionControls for Stepper {
    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        self.enabled_stations()
            .into_iter()
            .map(|index| {
                tilo_ui_base::widget::ControlBindingMetadata::semantic(self.station_id(index))
            })
            .collect()
    }
}

/// Where a person is in a short sequence: a setup wizard's steps, an import's. Each step is a
/// station with a disc and its name; a done one carries a check and may be gone back to. Too
/// narrow for its stations, it reads "Step 2 of 4" over the current step.
#[derive(Component, Default, Builders)]
#[component(name = "Stepper", role = "Group")]
#[builders(widget = Stepper, touch = "self.dirty = true")]
pub struct StepperProps {
    /// The steps, in order.
    #[component(required)]
    pub steps: Vec<String>,
    /// Which step is current, counted from 0. None before the first step starts: every station
    /// waits.
    #[builders(keep)]
    pub current: Option<i64>,
    /// The step gone back to: carries its index. Without it, no station takes the pointer.
    #[component(event(value = i64))]
    pub station: Event,
}

impl Described for Stepper {
    type Props = StepperProps;

    fn from_props(key: &str, props: StepperProps) -> Self {
        let StepperProps {
            steps,
            current,
            station,
        } = props;
        let mut stepper = Self::new(steps)
            .with_id(key)
            .current(current.and_then(|index| usize::try_from(index).ok()));
        if !station.is_none() {
            stepper = stepper.on_station(move |index| {
                station.fire(Some(Value::Int(i64::try_from(index).unwrap_or(i64::MAX))));
            });
        }
        stepper
    }

    /// The current step changes in place; other steps are built again.
    fn set_props(&mut self, props: StepperProps) -> bool {
        if props.steps.len() != self.count() {
            return false;
        }
        let current = props.current.and_then(|index| usize::try_from(index).ok());
        if props.steps != self.props.steps || current != self.current_index() {
            // A station pressed before the steps moved on leads elsewhere now: that press goes
            // nowhere.
            self.pointer.cancel();
            self.pointer.rehover(&[]);
            self.props.steps = props.steps;
            self.dirty = true;
        }
        self.set_current(current);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vello::Scene;
    use vello::kurbo::Affine;

    const STEPS: [&str; 4] = ["Choose image", "Choose drive", "Write", "Verify"];

    tilo_test_env::scenario! {
        /// A stepper's steps.
        /// Each phase was a test of its own and builds its own fixture.
        fn steps_are_named_filled_and_checked;

        phase narrow_steppers_name_the_step_never_a_bare_number;
        {
            let theme = Theme::dark();
            let mut text = TextRenderer::new();
            let face = StepperFace::new(&STEPS, 1);
            assert!(!face.is_compact(&mut text, &theme, 900.0));
            assert!(face.is_compact(&mut text, &theme, 260.0));
            assert_eq!(face.position_text(), "Step 2 of 4");
            assert!(
                face.height(&mut text, &theme, 260.0) > face.height(&mut text, &theme, 900.0),
                "the compact form stacks its two lines"
            );
            let lines = StepMetrics::line(&mut text, &StepMetrics::new(&theme).position)
                + StepMetrics::line(&mut text, &StepMetrics::new(&theme).current);
            assert!(
                face.height(&mut text, &theme, 260.0) > lines,
                "the compact form shows its progress under the two lines"
            );
            assert!(face.is_compact(&mut text, &Theme::dark().with_text_scale(2.0), 600.0));
            let done = StepperFace::new(&STEPS, 9);
            assert_eq!(done.position_text(), "Step 4 of 4");
        }

        phase done_steps_are_filled_and_checked;
        {
            let theme = Theme::dark();
            let mut text = TextRenderer::new();
            let paint = |current: usize, text: &mut TextRenderer| {
                let mut scene = Scene::new();
                StepperFace::new(&STEPS, current).paint(
                    &mut PaintCtx::new(&mut scene, Affine::IDENTITY, text, &theme),
                    Rect::new(0.0, 0.0, 900.0, 40.0),
                );
                scene.encoding().resources.glyph_runs.len()
            };
            // A done step shows a check, not its number: two fewer number runs.
            assert_eq!(paint(0, &mut text), paint(2, &mut text) + 2);
            let stepper = Stepper::new(STEPS.iter().map(|s| (*s).to_owned()).collect()).current(2);
            let node = Widget::accessibility(&stepper).unwrap();
            assert_eq!(node.name.as_deref(), Some("Write"));
            assert_eq!(node.value.as_deref(), Some("Step 3 of 4"));
        }
    }
}
