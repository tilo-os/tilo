//! The one modal: a sheet over a scrim that covers the whole window.
//!
//! [`ModalDialog`] is the retained widget: a title, any content widget, and up to
//! three footer actions, always presented in the window's top layer
//! ([`Widget::draw_overlay`]) after the app and the window's chrome, so its scrim
//! covers all of them. Escape or a click on the scrim dismisses; Enter fires the
//! default action unless the content consumes it (the primary action, except in a
//! destructive confirmation, which takes the safe answer, as on macOS). Content
//! taller than the window scrolls inside the body.
//!
//! A painted host that asks a question without a retained tree uses [`ModalSheet`],
//! which paints the sheet, keeps its layout for hit-testing and turns input into a
//! [`SheetResponse`]. Hosts that need only the chrome (the identity ceremonies, shell
//! sheets) use [`layout`], [`paint_backdrop`] and [`paint_actions`]:
//!
//! ```ignore
//! let layout = modal_dialog::layout(window, &spec, text_renderer, theme);
//! modal_dialog::paint_backdrop(scene, transform, text_renderer, theme, &layout, &spec);
//! // ... caller draws its own content inside `layout.body` ...
//! modal_dialog::paint_actions(scene, transform, text_renderer, theme, &layout, &spec);
//! ```
//!
//! On a wide viewport the sheet is a floating Panel ([`super::floating_surface`]);
//! on a compact one an opaque full-window page. Dismissal ([`ModalDialog::on_dismiss`])
//! is the dialog's close control. The close control and the secondary answer (Cancel, Keep)
//! grant nothing, so they are published where agents and scripts press them as a person does;
//! the primary and tertiary answers grant or confirm (Allow, Delete, Send, Don't save), so a
//! screen reader presses them but they are never published to an agent: that consent stays
//! with the person.

use automerge::ObjId;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use taffy::{NodeId, Size, Style, TaffyTree};
use tilo_sort::CompactSort as _;
use tilo_ui_base::i18n::widget_text;
use tilo_ui_base::motion::Pose;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::{widget::AppModel, widget::ModelPath};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, RoundedRect, Vec2};
use vello::peniko::{BlendMode, Color, Fill};
use winit::event::{ElementState, KeyEvent, Modifiers, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use tilo_ui_base::icons::Icon;
use tilo_ui_base::interaction::InteractionEnvironment;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{platform::DialogActionOrder, platform::PlatformConventions};
use tilo_ui_controls::widget::control_size::ControlSize;
use tilo_ui_controls::widget::floating_surface;
use tilo_ui_controls::{
    widget::button::Button, widget::button::ButtonFace, widget::button::ButtonRole,
};

pub const MODAL_MAX_WIDTH: f64 = 520.0;
/// Narrowest a modal sheet is drawn, in design pixels, before it elides.
pub const MODAL_MIN_WIDTH: f64 = 320.0;
/// Contrast a modal's own ink must clear against the sheet before it is
/// used as-is. WCAG 2.1 AA for body text.
pub const MODAL_MIN_INK_CONTRAST: f64 = 4.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalEmphasis {
    Primary,
    Secondary,
    /// A primary action that destroys something. Enter never fires it: in
    /// a sheet with a way out, Enter is that way out (Cancel).
    Danger,
    /// A third answer that is neither the default nor the way out ("Don't save"), at the
    /// footer's leading edge; Enter never fires it.
    Alternate,
    /// An [`Self::Alternate`] answer that discards something: danger ink on
    /// a neutral control, never filled, never what Enter fires.
    AlternateDanger,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent interaction-state flags, not related toggles"
)]
#[derive(Clone, Copy, Debug)]
pub struct ModalAction<'a> {
    pub label: &'a str,
    pub emphasis: ModalEmphasis,
    pub enabled: bool,
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    /// A way out that steps back behind answers the sheet's body offers: a secondary or
    /// alternate action drawn plain, never filled or outlined.
    pub quiet: bool,
}

impl<'a> ModalAction<'a> {
    pub fn primary(label: &'a str) -> Self {
        Self::of(label, ModalEmphasis::Primary)
    }
    pub fn secondary(label: &'a str) -> Self {
        Self::of(label, ModalEmphasis::Secondary)
    }
    pub fn danger(label: &'a str) -> Self {
        Self::of(label, ModalEmphasis::Danger)
    }
    pub fn alternate(label: &'a str) -> Self {
        Self::of(label, ModalEmphasis::Alternate)
    }
    pub fn alternate_danger(label: &'a str) -> Self {
        Self::of(label, ModalEmphasis::AlternateDanger)
    }
    fn of(label: &'a str, emphasis: ModalEmphasis) -> Self {
        Self {
            label,
            emphasis,
            enabled: true,
            hovered: false,
            pressed: false,
            focused: false,
            quiet: false,
        }
    }
    #[must_use]
    pub fn quiet(mut self, v: bool) -> Self {
        self.quiet = v;
        self
    }
    #[must_use]
    pub fn enabled(mut self, v: bool) -> Self {
        self.enabled = v;
        self
    }
    #[must_use]
    pub fn hovered(mut self, v: bool) -> Self {
        self.hovered = v;
        self
    }
    #[must_use]
    pub fn pressed(mut self, v: bool) -> Self {
        self.pressed = v;
        self
    }
    #[must_use]
    pub fn focused(mut self, v: bool) -> Self {
        self.focused = v;
        self
    }

    fn is_default(&self) -> bool {
        matches!(
            self.emphasis,
            ModalEmphasis::Primary | ModalEmphasis::Danger
        )
    }

    fn is_alternate(&self) -> bool {
        matches!(
            self.emphasis,
            ModalEmphasis::Alternate | ModalEmphasis::AlternateDanger
        )
    }
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent spec flags set by unrelated callers, not related toggles"
)]
#[derive(Clone, Debug)]
pub struct ModalSpec<'a> {
    pub title: &'a str,
    pub icon: Option<Icon>,
    pub closable: bool,
    pub actions: &'a [ModalAction<'a>],
    pub platform: PlatformConventions,
    pub body_height: f64,
    pub header_height: f64,
    pub max_width: f64,
    pub close_hovered: bool,
    pub close_focused: bool,
    pub dismiss_on_scrim: bool,
    pub anchor: Option<Rect>,
}

impl Default for ModalSpec<'_> {
    fn default() -> Self {
        Self {
            title: "",
            icon: None,
            closable: true,
            actions: &[],
            platform: PlatformConventions::default(),
            body_height: 0.0,
            header_height: 0.0,
            max_width: MODAL_MAX_WIDTH,
            close_hovered: false,
            close_focused: false,
            dismiss_on_scrim: true,
            anchor: None,
        }
    }
}

impl<'a> ModalSpec<'a> {
    pub fn new(title: &'a str) -> Self {
        Self {
            title,
            ..Self::default()
        }
    }
    #[must_use]
    pub fn actions(mut self, actions: &'a [ModalAction<'a>]) -> Self {
        self.actions = actions;
        self
    }
    #[must_use]
    pub fn icon(mut self, icon: Option<Icon>) -> Self {
        self.icon = icon;
        self
    }
    #[must_use]
    pub fn platform_conventions(mut self, platform: PlatformConventions) -> Self {
        self.platform = platform;
        self
    }
    #[must_use]
    pub fn body_height(mut self, h: f64) -> Self {
        self.body_height = h;
        self
    }
    #[must_use]
    pub fn header_height(mut self, h: f64) -> Self {
        self.header_height = h;
        self
    }
    #[must_use]
    pub fn max_width(mut self, w: f64) -> Self {
        self.max_width = w;
        self
    }
    #[must_use]
    pub fn closable(mut self, v: bool) -> Self {
        self.closable = v;
        self
    }
    #[must_use]
    pub fn dismiss_on_scrim(mut self, v: bool) -> Self {
        self.dismiss_on_scrim = v;
        self
    }
    #[must_use]
    pub fn close_hovered(mut self, v: bool) -> Self {
        self.close_hovered = v;
        self
    }
    #[must_use]
    pub fn close_focused(mut self, v: bool) -> Self {
        self.close_focused = v;
        self
    }
    #[must_use]
    pub fn anchor(mut self, anchor: Option<Rect>) -> Self {
        self.anchor = anchor;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModalLayout {
    pub scrim: Rect,
    pub card: Rect,
    pub title: Rect,
    pub close: Option<Rect>,
    pub header: Option<Rect>,
    pub body: Rect,
    pub actions: Vec<Rect>,
    pub body_overflows: bool,
    pub primary: Option<usize>,
    pub dismiss_on_scrim: bool,
    pub anchored: bool,
    pub foot: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalHit {
    Close,
    Action(usize),
    Card,
    /// The scrim. Dismiss when [`ModalLayout::dismiss_on_scrim`], otherwise
    /// swallow.
    Scrim,
}

pub fn ink(theme: &Theme) -> (Color, Color) {
    let ground = tilo_ui_base::chrome::panel_ground(theme);
    if tilo_ui_base::a11y::contrast_ratio(theme.text_primary, ground) >= MODAL_MIN_INK_CONTRAST {
        (theme.text_primary, theme.text_dim)
    } else {
        let on = theme.on_content();
        (on.ink, on.ink_dim)
    }
}

fn pad(theme: &Theme) -> f64 {
    f64::from(theme.tokens.spacing.s6)
}

pub fn uses_full_window(window: Rect, theme: &Theme) -> bool {
    window.width().min(window.height()) < f64::from(theme.tokens.metrics.panel_width_sheet)
}

/// Width of the sheet for `max_width` (design pixels) inside `window`, knowable before any body row
/// is measured: widths grow with the text scale, since what fills a sheet is text.
pub fn card_width(window: Rect, max_width: f64, theme: &Theme) -> f64 {
    if uses_full_window(window, theme) {
        return window.width().max(0.0);
    }
    let scale = f64::from(theme.text_scale);
    let avail = (window.width() - pad(theme) * 2.0).max(0.0);
    (max_width * scale)
        .min(avail)
        .max((MODAL_MIN_WIDTH * scale).min(avail))
}

/// Width the caller's body is laid into: the sheet minus its padding.
/// Equal to `layout(..).body.width()` for the same inputs.
pub fn body_width(window: Rect, max_width: f64, theme: &Theme) -> f64 {
    (card_width(window, max_width, theme) - pad(theme) * 2.0).max(0.0)
}

pub fn action_height(theme: &Theme) -> f64 {
    ControlSize::Regular.height(theme)
}

fn title_row_height(theme: &Theme) -> f64 {
    let line = f64::from(theme.text(TextRole::Title).line_height_px());
    line.max(f64::from(theme.tokens.metrics.min_pointer_target))
}

fn title_icon_side(theme: &Theme) -> f64 {
    f64::from(theme.tokens.metrics.icon_lg)
}

/// Where a title icon is drawn: before the title, centred on its first row.
pub fn title_icon_rect(layout: &ModalLayout, theme: &Theme) -> Rect {
    let side = title_icon_side(theme);
    let x1 = layout.title.x0 - f64::from(theme.tokens.spacing.s3);
    let mid = layout.title.y0 + title_row_height(theme).min(layout.title.height()) / 2.0;
    Rect::new(x1 - side, mid - side / 2.0, x1, mid + side / 2.0)
}

fn title_lines(
    text_renderer: &mut TextRenderer,
    title: &str,
    width: f64,
    theme: &Theme,
) -> Vec<String> {
    if title.is_empty() {
        return Vec::new();
    }
    let style = theme.text(TextRole::Title);
    text_renderer.clamp_to_lines(title, &style, tilo_ui_base::num::f32_of_f64(width), 2)
}

/// Paint the scrim, the sheet, the title and the close control. Call
/// before drawing the body.
pub fn paint_backdrop(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    layout: &ModalLayout,
    spec: &ModalSpec<'_>,
) {
    paint_scrim(scene, transform, theme, layout, layout.card);
    paint_sheet(scene, transform, text_renderer, theme, layout, spec);
}

pub fn paint_scrim(
    scene: &mut Scene,
    transform: Affine,
    theme: &Theme,
    layout: &ModalLayout,
    drawn_card: Rect,
) {
    if layout.card == layout.scrim || layout.anchored {
        return;
    }
    let scale = if layout.card.width() > 0.0 {
        drawn_card.width() / layout.card.width()
    } else {
        1.0
    };
    tilo_ui_base::overlay::scrim::behind_panel(
        scene,
        transform,
        layout.scrim,
        RoundedRect::from_rect(drawn_card, floating_surface::radius(theme) * scale),
        theme,
    );
}

pub fn paint_sheet(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    layout: &ModalLayout,
    spec: &ModalSpec<'_>,
) {
    if layout.foot {
    } else if layout.card == layout.scrim {
        tilo_ui_base::part_paint::material::paint_material(
            scene,
            transform,
            &layout.card,
            tilo_ui_base::part_paint::material::Material::Opaque,
            theme,
        );
    } else {
        floating_surface::paint(scene, transform, layout.card, theme);
    }

    if let Some(icon) = spec.icon.filter(|_| layout.title.height() > 0.0) {
        let (ink, _) = ink(theme);
        let rect = title_icon_rect(layout, theme);
        tilo_ui_base::icons::draw_icon(
            scene,
            transform,
            rect,
            icon,
            ink,
            tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
        );
    }
    if !spec.title.is_empty() {
        let (ink, _) = ink(theme);
        let style = theme.text(TextRole::Title);
        let lines = title_lines(text_renderer, spec.title, layout.title.width(), theme);
        let line_h = f64::from(style.line_height_px());
        let mut y = if lines.len() > 1 {
            layout.title.y0
        } else {
            tilo_ui_base::text_metrics::centered_text_top(
                layout.title.y0,
                title_row_height(theme).min(layout.title.height()),
                line_h,
            )
        };
        for line in &lines {
            text_renderer.draw_style(
                scene,
                line,
                ink,
                transform.pre_translate(Vec2::new(layout.title.x0, y)),
                None,
                &style,
            );
            y += line_h;
        }
    }

    if let Some(c) = layout.close {
        let name = tilo_ui_base::i18n::widget_format("widget-dialog-close", &[]);
        let face = ButtonFace::icon_only(c, Icon::X, &name)
            .hovered(spec.close_hovered)
            .focused(spec.close_focused);
        Button::paint(scene, transform, text_renderer, &on_sheet(theme), &face);
    }
}

fn on_sheet(theme: &Theme) -> Theme {
    theme.on_ground(tilo_ui_base::chrome::panel_ground(theme))
}

/// Paint the footer actions. Call after drawing the body.
pub fn paint_actions(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    layout: &ModalLayout,
    spec: &ModalSpec<'_>,
) {
    let theme = &on_sheet(theme);
    for (i, a) in spec.actions.iter().enumerate() {
        let Some(rect) = layout.actions.get(i).copied() else {
            continue;
        };
        let face = ButtonFace::new(rect, a.label);
        let face = match a.emphasis {
            ModalEmphasis::Primary => face.role(ButtonRole::Primary),
            ModalEmphasis::Secondary | ModalEmphasis::Alternate
                if a.quiet || (layout.foot && rect.y1 <= layout.body.y0) =>
            {
                face.role(ButtonRole::Plain)
            }
            ModalEmphasis::Secondary | ModalEmphasis::Alternate => face.role(ButtonRole::Secondary),
            ModalEmphasis::Danger => face.role(ButtonRole::Destructive).confirming(),
            ModalEmphasis::AlternateDanger => face.role(ButtonRole::Destructive),
        }
        .control_size(ControlSize::Regular)
        .hovered(a.hovered && a.enabled)
        .pressed(a.pressed && a.enabled)
        .focused(a.focused && a.enabled)
        .disabled(!a.enabled);
        Button::paint(scene, transform, text_renderer, theme, &face);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetResponse {
    Action(usize),
    Dismiss,
}

/// The immediate-mode sheet for a painted host that keeps its own state (a question
/// with three answers, a confirmation over a canvas): it lays the sheet out, paints it
/// with hover, press and keyboard focus on its actions, keeps that layout for
/// hit-testing and turns input into a [`SheetResponse`]; the host paints only its body.
///
/// ```ignore
/// // draw_overlay:
/// let window = presence.viewport.get().unwrap_or(self.rect);
/// let spec = ModalSpec::new("Save changes to notes.md?").actions(&[
///     ModalAction::primary("Save"),
///     ModalAction::alternate_danger("Don't save"),
///     ModalAction::secondary("Cancel"),
/// ]);
/// self.sheet.paint_message(scene, transform, text, theme, window, &spec, "Your changes will be lost.");
/// // handle_event:
/// match self.sheet.handle(event, ctx.scale_factor) {
///     Some(SheetResponse::Action(0)) => self.save(),
///     Some(SheetResponse::Action(1)) => self.discard(),
///     Some(SheetResponse::Action(_) | SheetResponse::Dismiss) => self.cancel(),
///     None => {}
/// }
/// *ctx.handled = true;
/// ```
#[derive(Clone, Debug, Default)]
pub struct ModalSheet {
    layout: Option<ModalLayout>,
    cursor: Option<Point>,
    pressed: Option<usize>,
    focus: Option<usize>,
    enabled: Vec<bool>,
    visual: Vec<usize>,
    appear: tilo_ui_base::motion::Appearing,
    drawn: Pose,
}

impl ModalSheet {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[must_use]
    pub fn layout(&self) -> Option<&ModalLayout> {
        self.layout.as_ref()
    }

    #[must_use]
    pub fn hit(&self, point: Point) -> Option<ModalHit> {
        self.layout.as_ref()?.hit_drawn(self.drawn, point)
    }

    pub fn message_height(
        text_renderer: &mut TextRenderer,
        theme: &Theme,
        window: Rect,
        max_width: f64,
        message: &str,
    ) -> f64 {
        if message.is_empty() {
            return 0.0;
        }
        let width = tilo_ui_base::num::f32_of_f64(body_width(window, max_width, theme));
        let (_, h) = text_renderer.measure_style(message, Some(width), &theme.text(TextRole::Body));
        f64::from(h)
    }

    pub fn paint_message(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
        window: Rect,
        spec: &ModalSpec<'_>,
        message: &str,
    ) {
        let height = Self::message_height(text_renderer, theme, window, spec.max_width, message);
        let spec = spec.clone().body_height(height);
        self.paint(
            scene,
            transform,
            text_renderer,
            theme,
            window,
            &spec,
            |scene, transform, text_renderer, theme, body| {
                let (_, dim) = ink(theme);
                text_renderer.draw_style(
                    scene,
                    message,
                    dim,
                    transform.pre_translate(Vec2::new(body.x0, body.y0)),
                    Some(tilo_ui_base::num::f32_of_f64(body.width())),
                    &theme.text(TextRole::Body),
                );
            },
        );
    }

    pub fn paint(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
        window: Rect,
        spec: &ModalSpec<'_>,
        body: impl FnOnce(&mut Scene, Affine, &mut TextRenderer, &Theme, Rect),
    ) {
        let layout = layout(window, spec, text_renderer, theme);
        self.enabled = spec.actions.iter().map(|a| a.enabled).collect();
        let mut visual: Vec<usize> = (0..spec.actions.len()).collect();
        visual.compact_sort_by(|&a, &b| {
            let x = |i: usize| layout.actions.get(i).map_or(0.0, |r| r.x0);
            x(a).total_cmp(&x(b))
        });
        self.visual = visual;
        if self
            .focus
            .is_some_and(|i| !self.enabled.get(i).copied().unwrap_or(false))
        {
            self.focus = None;
        }
        // It arrives from its centre over a fading scrim. A full-window
        // page only fades.
        self.appear.follow(true, theme.motion());
        let pose = layout.over_scrim(
            scene,
            transform,
            theme,
            &tilo_ui_base::motion::Appearance::Owned(self.appear),
            0.0,
        );
        self.drawn = pose;
        let cursor = self.cursor.map(|p| pose.to_local(p));
        let actions: Vec<ModalAction<'_>> = spec
            .actions
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let over = cursor
                    .zip(layout.actions.get(i))
                    .is_some_and(|(p, r)| r.contains(p));
                a.hovered(a.hovered || over)
                    .pressed(a.pressed || (over && self.pressed == Some(i)))
                    .focused(a.focused || self.focus == Some(i))
            })
            .collect();
        let close_hovered = cursor.zip(layout.close).is_some_and(|(p, r)| r.contains(p));
        let spec = spec
            .clone()
            .actions(&actions)
            .close_hovered(spec.close_hovered || close_hovered);
        let Some(transform) = pose.begin(scene, transform, layout.scrim) else {
            self.layout = Some(layout);
            return;
        };
        paint_sheet(scene, transform, text_renderer, theme, &layout, &spec);
        let on_panel = on_sheet(theme);
        if layout.body_overflows {
            scene.push_layer(
                Fill::NonZero,
                BlendMode::default(),
                1.0,
                transform,
                &layout.body,
            );
        }
        body(scene, transform, text_renderer, &on_panel, layout.body);
        if layout.body_overflows {
            scene.pop_layer();
        }
        paint_actions(scene, transform, text_renderer, theme, &layout, &spec);
        pose.end(scene);
        self.layout = Some(layout);
    }

    pub fn handle(&mut self, event: &WindowEvent, scale_factor: f64) -> Option<SheetResponse> {
        let layout = self.layout.as_ref()?;
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(Point::new(
                    position.x / scale_factor,
                    position.y / scale_factor,
                ));
                None
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = None;
                self.pressed = None;
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let p = self.cursor?;
                match layout.hit_drawn(self.drawn, p) {
                    Some(ModalHit::Action(i)) => {
                        self.pressed = self.enabled.get(i).copied().unwrap_or(false).then_some(i);
                        None
                    }
                    Some(ModalHit::Close) => Some(SheetResponse::Dismiss),
                    Some(ModalHit::Scrim) if layout.dismiss_on_scrim => {
                        Some(SheetResponse::Dismiss)
                    }
                    _ => None,
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let pressed = self.pressed.take()?;
                let p = self.cursor?;
                (layout.hit_drawn(self.drawn, p) == Some(ModalHit::Action(pressed)))
                    .then_some(SheetResponse::Action(pressed))
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(key),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => match key {
                NamedKey::Escape => Some(SheetResponse::Dismiss),
                NamedKey::Enter => self.focus.or(layout.primary).map(SheetResponse::Action),
                NamedKey::Space => self.focus.map(SheetResponse::Action),
                NamedKey::Tab | NamedKey::ArrowLeft | NamedKey::ArrowRight => {
                    let back = matches!(key, NamedKey::ArrowLeft);
                    self.move_focus(back);
                    None
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn move_focus(&mut self, back: bool) {
        let order: Vec<usize> = self
            .visual
            .iter()
            .copied()
            .filter(|&i| self.enabled.get(i).copied().unwrap_or(false))
            .collect();
        if order.is_empty() {
            self.focus = None;
            return;
        }
        let at = self.focus.and_then(|f| order.iter().position(|&i| i == f));
        let next = match (at, back) {
            (None, false) => 0,
            (None | Some(0), true) => order.len() - 1,
            (Some(i), true) => i - 1,
            (Some(i), false) => (i + 1) % order.len(),
        };
        self.focus = order.get(next).copied();
    }

    #[must_use]
    pub fn focused_action(&self) -> Option<usize> {
        self.focus
    }
}

pub struct DialogAction {
    pub label: String,
    on_click: Rc<RefCell<dyn FnMut()>>,
}

impl DialogAction {
    pub fn new(label: impl Into<String>, on_click: impl FnMut() + 'static) -> Self {
        Self {
            label: label.into(),
            on_click: Rc::new(RefCell::new(on_click)),
        }
    }

    fn run(&self) {
        (self.on_click.borrow_mut())();
    }
}

impl std::fmt::Debug for DialogAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DialogAction")
            .field("label", &self.label)
            .field("on_click", &"<callback>")
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Secondary,
    Tertiary,
    Primary,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LayoutKey {
    window: Rect,
    text_scale: f32,
    ui_scale: f32,
    platform: PlatformConventions,
    content_h: f64,
    header_h: f64,
    min_target: f64,
}

/// A declared dialog may drop its entire body in the update that closes
/// it. Keep only the paint, never live controls, for the departing frame.
struct SheetPicture {
    foreground: Scene,
    layout: ModalLayout,
    offset: f64,
    progress: f64,
}

impl SheetPicture {
    fn leave(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        appear: &tilo_ui_base::motion::Appearance,
    ) {
        let layout = &self.layout;
        // Continue from the height actually held under the finger, even
        // for a swipe that interrupted the entrance.
        let travel = if layout.foot && !theme.motion().reduced() && self.progress > 0.0 {
            (layout.card.height() - self.offset)
                * (1.0 - (appear.progress() / self.progress).clamp(0.0, 1.0))
        } else {
            0.0
        };
        let pose = layout.over_scrim(scene, transform, theme, appear, self.offset + travel);
        if let Some(at) = pose.begin(scene, transform, layout.scrim) {
            scene.append(
                &self.foreground,
                Some(at * Affine::translate((0.0, travel))),
            );
            pose.end(scene);
        }
    }
}

impl ModalLayout {
    // The scrim stays in window coordinates while the card moves.
    fn hit_drawn(&self, pose: Pose, point: Point) -> Option<ModalHit> {
        if !self.scrim.contains(point) || !pose.is_visible() {
            return None;
        }
        self.hit(pose.to_local(point)).or(Some(ModalHit::Scrim))
    }

    // Scale a floating panel about its centre. A page fades in place and
    // a bottom sheet travels vertically over the dimmed page.
    fn over_scrim(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        appear: &tilo_ui_base::motion::Appearance,
        offset: f64,
    ) -> tilo_ui_base::motion::Pose {
        let mut pose = appear.pose(self.card, self.card.center());
        if self.foot {
            // One spring drives both travel and opacity in either direction.
            // Reversing midway must keep the same colour over the page.
            pose.opacity = tilo_ui_base::motion::unit_opacity(appear.progress());
        }
        if self.card == self.scrim || self.foot {
            pose.transform = Affine::IDENTITY;
        }
        // The hand can take over from the opening spring. Dim in proportion
        // to the height still visible through a pull, a snap back or a close.
        // With travel disabled the appearance fade still drives the scrim.
        let opacity = if self.foot && !theme.motion().reduced() && self.card.height() > 0.0 {
            tilo_ui_base::motion::unit_opacity(1.0 - offset / self.card.height())
        } else {
            pose.opacity
        };
        // Soft light needs the actual page as its backdrop. An isolated
        // opacity layer darkens the page just as the sheet starts to leave.
        if self.card != self.scrim && !self.anchored {
            tilo_ui_base::overlay::scrim::modal(scene, transform, self.scrim, opacity, theme);
        }
        pose
    }
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent open, presentation, hosting and invalidation flags"
)]
#[tilo_ui_base::component::not_a_component(
    part,
    "the dialog `ui.ModalDialog` is built from, around the view's content"
)]
pub struct ModalDialog<C: Widget + ?Sized> {
    action_identity: uuid::Uuid,
    test_id: Option<String>,
    title: String,
    icon: Option<Icon>,
    description: Option<String>,
    pub primary_action: Option<DialogAction>,
    secondary_action: Option<DialogAction>,
    tertiary_action: Option<DialogAction>,
    tertiary_destructive: bool,
    quiet_footer: bool,
    primary_enabled: bool,
    disabled_enter: Option<Box<dyn FnMut()>>,
    primary_check: Option<Box<dyn Fn(&dyn Widget) -> bool>>,
    dismiss: Option<tilo_ui_controls::widget::dismissal::Dismissal>,
    destructive: bool,
    max_width: f64,
    window: Rect,
    presented: bool,
    window_node: Option<NodeId>,
    layout: Option<ModalLayout>,
    laid_out_for: Option<LayoutKey>,
    slots: Vec<Slot>,
    keys: Vec<FooterKey>,
    // Keep the last painted pose. Events can arrive between animation
    // frames, when sampling the spring again would target a future frame.
    drawn: Pose,
    last_cursor: Point,
    forwarded_cursor: Option<Point>,
    /// Whether `last_cursor` is current: cleared by `CursorLeft` and on open,
    /// so a hover face never outlives the pointer that caused it.
    pointer_inside: bool,
    dismiss_on_scrim: bool,
    detached: Option<floating_surface::DetachedContent>,
    host_content: Option<NodeId>,
    header: Option<Box<dyn Widget>>,
    header_node: Option<NodeId>,
    header_size: (f64, f64),
    header_origin: Point,
    header_detached: Option<floating_surface::DetachedContent>,
    pub content_size: (f64, f64),
    /// The room the sheet has for its body, given to a body that scrolls: what a long page is
    /// measured inside rather than growing the sheet past its answers.
    body_cap: f64,
    content_laid_out_in: f64,
    content_origin: Point,
    scroll: f64,
    /// Where the body's scroll is kept across the trees an app builds for the same sheet
    /// ([`Self::keeping_scroll`]).
    kept_scroll: Option<Rc<std::cell::Cell<f64>>>,
    /// The kept scroll a newly built dialog takes once its content is measured: before then any
    /// offset clamps to the top.
    restore_scroll: Option<f64>,
    trim: f64,
    /// The host must place the content again (scroll, window, trim).
    pub stale: bool,
    /// The host must measure the content again (width, content change).
    pub remeasure: bool,
    structure_dirty: bool,
    platform: PlatformConventions,
    layout_theme: Theme,
    pub appear: tilo_ui_base::motion::Appearance,
    anchor: Option<Rect>,
    foot: Option<super::BottomSheet>,
    picture: Option<Box<SheetPicture>>,
    environment: InteractionEnvironment,
    pub content: C,
}

impl<C: Widget + 'static> ModalDialog<C> {
    pub fn new(title: impl Into<String>, content: C) -> Self {
        Self {
            action_identity: uuid::Uuid::new_v4(),
            test_id: None,
            title: title.into(),
            icon: None,
            description: None,
            environment: InteractionEnvironment::default(),
            content,
            primary_action: None,
            secondary_action: None,
            tertiary_action: None,
            tertiary_destructive: false,
            quiet_footer: false,
            primary_enabled: true,
            disabled_enter: None,
            primary_check: None,
            dismiss: None,
            destructive: false,
            max_width: MODAL_MAX_WIDTH,
            window: Rect::ZERO,
            presented: false,
            window_node: None,
            layout: None,
            laid_out_for: None,
            slots: Vec::new(),
            keys: Vec::new(),
            drawn: Pose::REST,
            last_cursor: Point::ZERO,
            forwarded_cursor: None,
            pointer_inside: false,
            dismiss_on_scrim: true,
            detached: None,
            host_content: None,
            header: None,
            header_node: None,
            header_size: (0.0, 0.0),
            header_origin: Point::ZERO,
            header_detached: None,
            content_size: (0.0, 0.0),
            body_cap: 0.0,
            content_laid_out_in: 0.0,
            content_origin: Point::ZERO,
            scroll: 0.0,
            kept_scroll: None,
            restore_scroll: None,
            trim: 0.0,
            stale: false,
            remeasure: false,
            structure_dirty: false,
            platform: PlatformConventions::default(),
            layout_theme: Theme::dark(),
            appear: tilo_ui_base::motion::Appearance::default(),
            anchor: None,
            foot: None,
            picture: None,
        }
    }

    pub fn set_anchor(&mut self, anchor: Option<Rect>) {
        if self.anchor != anchor {
            self.anchor = anchor;
            self.invalidate_layout();
        }
    }

    #[must_use]
    pub fn with_foot_sheet(mut self) -> Self {
        self.foot = Some(super::BottomSheet::modal());
        self
    }

    #[must_use]
    pub fn with_icon(mut self, icon: Icon) -> Self {
        self.set_icon(Some(icon));
        self
    }

    /// [`Self::with_icon`] after construction; `None` takes it away.
    pub fn set_icon(&mut self, icon: Option<Icon>) {
        if self.icon != icon {
            self.icon = icon;
            self.invalidate_layout();
        }
    }

    #[must_use]
    pub fn with_header(mut self, header: impl Widget + 'static) -> Self {
        self.set_header(Some(Box::new(header)));
        self
    }

    /// [`Self::with_header`] after construction; `None` removes it.
    pub fn set_header(&mut self, header: Option<Box<dyn Widget>>) {
        if header.is_none() {
            self.header_detached = None;
            self.header_size = (0.0, 0.0);
        }
        self.header = header;
        self.invalidate_layout();
    }

    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.set_description(Some(description.into()));
        self
    }

    /// [`Self::with_description`] after construction; `None` takes it away.
    pub fn set_description(&mut self, description: Option<String>) {
        if self.description != description {
            self.description = description;
            self.invalidate_layout();
        }
    }

    pub fn set_title(&mut self, title: impl Into<String>) {
        let title = title.into();
        if self.title != title {
            self.title = title;
            self.invalidate_layout();
        }
    }

    #[must_use]
    pub fn with_test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }

    #[must_use]
    pub fn open(mut self, open: bool) -> Self {
        self.set_open(open);
        // Built open: shown at rest from its first paint, so a host that rebuilds its tree never
        // replays the entrance.
        if self.appear.is_owned() {
            self.appear.snap(open);
        }
        self
    }

    #[must_use]
    pub fn appearing(mut self, appearance: tilo_ui_base::motion::Appearance) -> Self {
        self.appear = appearance;
        self
    }

    /// Keep the body's scroll in `kept`, and start where it stands: an app that builds a new
    /// tree whenever its state changes (a choice made far down a long sheet) shows the sheet
    /// where the person was, never back at its top.
    #[must_use]
    pub fn keeping_scroll(mut self, kept: Rc<std::cell::Cell<f64>>) -> Self {
        self.restore_scroll = Some(kept.get()).filter(|at| *at > 0.0);
        self.kept_scroll = Some(kept);
        self
    }

    /// Show or hide after construction, which also toggles whether the dialog [traps
    /// focus](Widget::traps_focus); opening scrolls the body to its top and lets the host focus its
    /// first control.
    pub fn set_open(&mut self, open: bool) {
        if !open {
            self.shut(tilo_ui_base::motion::input_source());
            return;
        }
        if !self.up() {
            // A live update can reapply open between motion and button down.
            // Only a new presentation invalidates the last pointer position.
            self.pointer_inside = false;
            self.forwarded_cursor = None;
            self.drawn = Pose::REST;
            self.picture = None;
            if let Some(sheet) = &mut self.foot {
                *sheet = super::BottomSheet::modal();
            }
            self.scroll = 0.0;
            self.stale = true;
            self.remeasure = true;
        }
        self.appear.follow(true, self.layout_theme.motion());
    }

    /// The main action, the inverted button. Enter fires it unless it is
    /// [destructive](Self::with_destructive), when Enter is Cancel.
    #[must_use]
    pub fn primary_action(
        mut self,
        label: impl Into<String>,
        on_click: impl FnMut() + 'static,
    ) -> Self {
        self.set_primary_action(Some(DialogAction::new(label, on_click)));
        self
    }

    /// [`Self::primary_action`] after construction; `None` takes it away.
    pub fn set_primary_action(&mut self, action: Option<DialogAction>) {
        self.primary_action = action;
        self.as_dyn_mut().footer_changed();
    }

    #[must_use]
    pub fn secondary_action(
        mut self,
        label: impl Into<String>,
        on_click: impl FnMut() + 'static,
    ) -> Self {
        self.set_secondary_action(Some(DialogAction::new(label, on_click)));
        self
    }

    /// [`Self::secondary_action`] after construction; `None` takes it away.
    pub fn set_secondary_action(&mut self, action: Option<DialogAction>) {
        self.secondary_action = action;
        self.as_dyn_mut().footer_changed();
    }

    /// A third answer for a three-way question (Save / Don't save / Cancel), apart from
    /// the other two; Enter never fires it.
    #[must_use]
    pub fn tertiary_action(
        mut self,
        label: impl Into<String>,
        on_click: impl FnMut() + 'static,
    ) -> Self {
        self.set_tertiary_action(Some(DialogAction::new(label, on_click)));
        self
    }

    /// [`Self::tertiary_action`] after construction; `None` takes it away.
    pub fn set_tertiary_action(&mut self, action: Option<DialogAction>) {
        self.tertiary_action = action;
        self.as_dyn_mut().footer_changed();
    }

    #[must_use]
    pub fn dismiss_on_scrim(mut self, dismisses: bool) -> Self {
        self.dismiss_on_scrim = dismisses;
        self
    }

    /// For a sheet whose answers are in its body (an agent's own choices): the footer's ways out
    /// step back, drawn plain, so the body's answers lead.
    #[must_use]
    pub fn with_quiet_footer(mut self) -> Self {
        self.quiet_footer = true;
        self
    }

    #[must_use]
    pub fn with_destructive_tertiary(mut self, on: bool) -> Self {
        self.tertiary_destructive = on;
        self
    }

    #[must_use]
    pub fn with_destructive(mut self, on: bool) -> Self {
        self.set_destructive(on);
        self
    }

    /// [`Self::with_destructive`] after construction.
    pub fn set_destructive(&mut self, on: bool) {
        self.destructive = on;
    }

    pub fn set_primary_enabled(&mut self, enabled: bool) {
        self.primary_enabled = enabled;
    }

    #[must_use]
    pub fn with_primary_enabled(mut self, enabled: bool) -> Self {
        self.primary_enabled = enabled;
        self
    }

    pub fn set_primary_check(&mut self, check: Option<Box<dyn Fn(&C) -> bool + 'static>>) {
        self.primary_check = check.map(|check| {
            let check: Box<dyn Fn(&dyn Widget) -> bool> = Box::new(move |content: &dyn Widget| {
                // SAFETY: the check is only ever called with this dialog's content
                // (`primary_enabled_now`), and the content of a `ModalDialog<C>` is a `C`.
                check(unsafe { &*std::ptr::from_ref(content).cast::<C>() })
            });
            check
        });
    }

    /// Enable the primary action only while `check` holds, read every time the sheet is painted,
    /// announced or fired: a confirmation waiting for a typed phrase, a form waiting for a valid
    /// value.
    #[must_use]
    pub fn primary_enabled_if(mut self, check: impl Fn(&C) -> bool + 'static) -> Self {
        self.primary_check = Some(Box::new(move |content: &dyn Widget| {
            // SAFETY: the check is only ever called with this dialog's content
            // (`primary_enabled_now`), and the content of a `ModalDialog<C>` is
            // a `C`: erasing its type to `dyn Widget` keeps the data pointer.
            check(unsafe { &*std::ptr::from_ref(content).cast::<C>() })
        }));
        self
    }

    /// Observe an unhandled Enter while the default action awaits validation.
    /// The disabled action itself never runs. Destructive dialogs default to Cancel.
    #[must_use]
    pub fn on_disabled_enter(mut self, notify: impl FnMut() + 'static) -> Self {
        self.disabled_enter = Some(Box::new(notify));
        self
    }

    pub fn set_primary_label(&mut self, label: impl Into<String>) {
        let label = label.into();
        if let Some(action) = &mut self.primary_action
            && action.label != label
        {
            action.label = label;
            self.laid_out_for = None;
            self.stale = true;
        }
    }

    #[must_use]
    pub fn with_max_width(mut self, max_width: f64) -> Self {
        self.set_max_width(max_width);
        self
    }

    /// [`Self::with_max_width`] after construction.
    pub fn set_max_width(&mut self, max_width: f64) {
        self.max_width = max_width.max(1.0);
        self.invalidate_layout();
    }

    pub fn content(&self) -> &C {
        &self.content
    }

    pub fn content_mut(&mut self) -> &mut C {
        &mut self.content
    }

    pub fn primary_enabled(&self) -> bool {
        self.as_dyn().primary_enabled_now()
    }

    fn as_dyn(&self) -> &ModalDialog<dyn Widget> {
        self
    }

    fn as_dyn_mut(&mut self) -> &mut ModalDialog<dyn Widget> {
        self
    }
}

impl<C: Widget + ?Sized> ModalDialog<C> {
    /// Tell the kept scroll ([`Self::keeping_scroll`]) where the body stands now, once a kept
    /// offset has been taken back.
    fn keep_scroll(&self) {
        if self.restore_scroll.is_none()
            && let Some(kept) = &self.kept_scroll
        {
            kept.set(self.scroll);
        }
    }

    fn shut(&mut self, source: tilo_ui_base::tokens::MotionSource) -> bool {
        if !self.up() {
            return false;
        }
        self.appear
            .follow_from(false, self.layout_theme.motion(), source);
        self.pointer_inside = false;
        true
    }

    fn up(&self) -> bool {
        self.appear.is_open()
    }

    /// Measure and place the content again: call after a change that alters its size without
    /// changing its structure.
    pub fn invalidate_layout(&mut self) {
        self.laid_out_for = None;
        self.stale = true;
        self.remeasure = true;
    }

    pub fn dialog_rect(&self) -> Rect {
        self.layout.as_ref().map_or(Rect::ZERO, |l| l.card)
    }
    pub fn primary_rect(&self) -> Rect {
        self.slot_rect(Slot::Primary)
    }
    pub fn secondary_rect(&self) -> Rect {
        self.slot_rect(Slot::Secondary)
    }
    pub fn tertiary_rect(&self) -> Rect {
        self.slot_rect(Slot::Tertiary)
    }
    pub fn close_rect(&self) -> Option<Rect> {
        self.layout.as_ref().and_then(|l| l.close)
    }
    pub fn body_rect(&self) -> Rect {
        self.layout.as_ref().map_or(Rect::ZERO, |l| l.body)
    }
    pub fn header_rect(&self) -> Option<Rect> {
        self.layout.as_ref().and_then(|l| l.header)
    }
    pub fn scroll_offset(&self) -> f64 {
        self.scroll
    }
    pub fn is_open(&self) -> bool {
        self.up()
    }

    #[must_use]
    pub fn is_drawn(&self) -> bool {
        self.appear.is_drawn()
    }

    #[must_use]
    pub fn appear_progress(&self) -> f64 {
        self.appear.progress()
    }

    fn slot_rect(&self, slot: Slot) -> Rect {
        let Some(layout) = &self.layout else {
            return Rect::ZERO;
        };
        self.slots
            .iter()
            .position(|s| *s == slot)
            .and_then(|i| layout.actions.get(i).copied())
            .unwrap_or(Rect::ZERO)
    }

    fn footer_changed(&mut self) {
        self.laid_out_for = None;
        self.structure_dirty = true;
    }
}

impl ModalDialog<dyn Widget> {
    fn primary_enabled_now(&self) -> bool {
        self.primary_enabled && self.primary_check.as_ref().is_none_or(|g| g(&self.content))
    }

    fn closable(&self) -> bool {
        self.dismiss.is_some() && self.secondary_action.is_none()
    }

    fn close_target(&self) -> String {
        format!("dialog:{}:close", self.action_identity)
    }

    fn hovered(&self, rect: Rect) -> bool {
        self.pointer_inside && rect.contains(self.drawn.to_local(self.last_cursor))
    }

    fn slot_action(&self, slot: Slot) -> Option<&DialogAction> {
        match slot {
            Slot::Primary => self.primary_action.as_ref(),
            Slot::Secondary => self.secondary_action.as_ref(),
            Slot::Tertiary => self.tertiary_action.as_ref(),
        }
    }

    fn slot_target(&self, slot: Slot) -> String {
        let name = match slot {
            Slot::Primary => "primary",
            Slot::Secondary => "secondary",
            Slot::Tertiary => "tertiary",
        };
        format!("dialog:{}:{name}", self.action_identity)
    }

    fn slot_enabled(&self, slot: Slot) -> bool {
        match slot {
            Slot::Primary => self.primary_enabled_now(),
            Slot::Secondary | Slot::Tertiary => true,
        }
    }

    fn actions(&self) -> (Vec<ModalAction<'_>>, Vec<Slot>) {
        let mut actions = Vec::new();
        let mut slots = Vec::new();
        if let Some(a) = &self.secondary_action {
            actions.push(ModalAction::secondary(&a.label).quiet(self.quiet_footer));
            slots.push(Slot::Secondary);
        }
        if let Some(a) = &self.tertiary_action {
            actions.push(
                if self.tertiary_destructive {
                    ModalAction::alternate_danger(&a.label)
                } else {
                    ModalAction::alternate(&a.label)
                }
                .quiet(self.quiet_footer),
            );
            slots.push(Slot::Tertiary);
        }
        if let Some(a) = &self.primary_action {
            actions.push(
                if self.destructive {
                    ModalAction::danger(&a.label)
                } else {
                    ModalAction::primary(&a.label)
                }
                .enabled(self.primary_enabled_now()),
            );
            slots.push(Slot::Primary);
        }
        (actions, slots)
    }

    /// The footer's slots in Tab order: as they stand, except that the alternate answer comes last
    /// and a destructive confirmation starts on Cancel, never on the answer that destroys
    /// something.
    fn slots_in_focus_order(&self) -> Vec<Slot> {
        let has = |slot: Slot| match slot {
            Slot::Primary => self.primary_action.is_some(),
            Slot::Secondary => self.secondary_action.is_some(),
            Slot::Tertiary => self.tertiary_action.is_some(),
        };
        let order = match self.platform.dialog_action_order() {
            DialogActionOrder::PrimaryFirst if !self.destructive => {
                [Slot::Primary, Slot::Secondary, Slot::Tertiary]
            }
            _ => [Slot::Secondary, Slot::Primary, Slot::Tertiary],
        };
        order.into_iter().filter(|&s| has(s)).collect()
    }

    fn key(&self, theme: &Theme) -> LayoutKey {
        LayoutKey {
            window: self.window,
            text_scale: theme.text_scale,
            ui_scale: theme.ui_scale,
            platform: self.platform,
            content_h: self.content_size.1,
            header_h: self.header_size.1,
            min_target: target(theme, self.environment),
        }
    }

    fn resolve(&mut self, theme: &Theme, text_renderer: &mut TextRenderer) {
        let (actions, slots) = self.actions();
        let spec = ModalSpec::new(&self.title)
            .icon(self.icon)
            .actions(&actions)
            .platform_conventions(self.platform)
            .body_height(self.content_size.1)
            .header_height(self.header_size.1)
            .max_width(self.max_width)
            .closable(self.closable())
            .dismiss_on_scrim(self.dismiss_on_scrim)
            .anchor(self.anchor);
        let mut layout = layout_for(self.window, &spec, text_renderer, theme, self.environment);
        if self.foot.is_some()
            && self.dismiss_on_scrim
            && (self.dismiss.is_some() || self.secondary_action.is_some())
        {
            geometry::raise_sheet(
                &mut layout,
                &spec,
                target(theme, self.environment),
                text_renderer,
                theme,
            );
        }
        drop(actions);
        if layout.body_overflows && self.trim > 0.0 {
            shorten(&mut layout, self.trim);
        }
        onto_device_pixels(&mut layout);
        let max_scroll = (self.content_size.1 - layout.body.height()).max(0.0);
        if self.content_size.1 > 0.0
            && let Some(at) = self.restore_scroll.take()
        {
            self.scroll = at;
            self.stale = true;
        }
        self.scroll = self.scroll.clamp(0.0, max_scroll);
        self.keep_scroll();
        self.slots = slots;
        let primary_enabled = self.primary_enabled_now();
        let actions: Vec<_> = self
            .keys
            .iter()
            .map(|key| {
                self.slot_action(key.slot)
                    .map(|a| (a.label.clone(), Rc::clone(&a.on_click)))
            })
            .collect();
        for (key, action) in self.keys.iter_mut().zip(actions) {
            key.label = action.as_ref().map(|a| a.0.clone()).unwrap_or_default();
            key.run = action.map(|a| a.1);
            key.enabled = key.slot != Slot::Primary || primary_enabled;
            key.rect = self
                .slots
                .iter()
                .position(|s| *s == key.slot)
                .and_then(|i| layout.actions.get(i).copied())
                .unwrap_or(Rect::ZERO);
        }
        if let Some(sheet) = &mut self.foot {
            if layout.foot {
                if self
                    .picture
                    .as_ref()
                    .is_none_or(|frame| frame.layout.card != layout.card)
                {
                    sheet.place(
                        foot_frame(&layout, target(theme, self.environment)),
                        1.0,
                        true,
                    );
                }
            } else {
                *sheet = super::BottomSheet::modal();
            }
        }
        self.layout = Some(layout);
        self.laid_out_for = Some(self.key(theme));
    }

    fn content_target(&self) -> Point {
        let body = self.body_rect();
        Point::new(body.x0, body.y0 - self.scroll)
    }

    /// After the content is placed at the top of an overflowing body, end it on the last whole row,
    /// so the sheet never cuts a row through the middle.
    fn trim_to_content_boundary(&mut self) {
        let Some(layout) = self.layout.as_mut() else {
            return;
        };
        if !layout.body_overflows || self.scroll > 0.0 {
            return;
        }
        let body = layout.body;
        let Some(boundary) = whole_row_top(&self.content, body) else {
            return;
        };
        let trim = body.y1 - boundary;
        shorten(layout, trim);
        self.trim += trim;
        let max_scroll = (self.content_size.1 - layout.body.height()).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_scroll);
        self.keep_scroll();
        for key in &mut self.keys {
            key.rect = key.rect - Vec2::new(0.0, trim);
        }
    }

    fn relayout_detached(&mut self, theme: &Theme, text_renderer: &mut TextRenderer) {
        if self.window.width() <= 0.0 || self.window.height() <= 0.0 {
            return;
        }
        let body_w = body_width(self.window, self.max_width, theme);
        let available = Size {
            width: taffy::AvailableSpace::Definite(tilo_ui_base::num::f32_of_f64(body_w)),
            height: taffy::AvailableSpace::MaxContent,
        };
        let content = within_dialog_body(|| {
            floating_surface::DetachedContent::lay_out(
                &mut self.content,
                theme,
                available,
                text_renderer,
            )
        });
        self.content_size = content.size();
        self.header_size = (0.0, 0.0);
        if let Some(header) = self.header.as_mut() {
            let laid_out = floating_surface::DetachedContent::lay_out_across(
                header.as_mut(),
                theme,
                body_w,
                text_renderer,
            );
            self.header_size = laid_out.size();
            self.header_detached = Some(laid_out);
        }
        self.trim = 0.0;
        self.resolve(theme, text_renderer);
        self.detached = Some(content);
        self.place_detached();
        self.trim_to_content_boundary();
        self.place_detached();
        self.stale = false;
        self.remeasure = false;
        self.laid_out_for = Some(self.key(theme));
    }

    fn place_detached(&mut self) {
        let target = self.content_target();
        if let Some(content) = &self.detached {
            self.content
                .apply_layout(&content.taffy, content.node, target);
            self.content_origin = target;
        }
        self.place_header_detached();
    }

    fn place_header_detached(&mut self) {
        let Some(rect) = self.layout.as_ref().and_then(|l| l.header) else {
            return;
        };
        let target = Point::new(rect.x0, rect.y0);
        if let (Some(header), Some(detached)) = (self.header.as_mut(), &self.header_detached) {
            header.apply_layout(&detached.taffy, detached.node, target);
            self.header_origin = target;
        }
    }

    fn forward_to_header(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        let Some(header) = self.header.as_mut() else {
            return false;
        };
        floating_surface::DetachedContent::forward(
            header.as_mut(),
            self.header_node,
            self.header_detached.as_ref(),
            event,
            ctx,
        )
    }

    fn over_header(&self, p: Point) -> bool {
        self.header_rect().is_some_and(|header| header.contains(p))
    }

    fn place_header_hosted(&mut self, taffy: &TaffyTree<()>) {
        let (Some(rect), Some(header_node)) = (self.header_rect(), self.header_node) else {
            return;
        };
        let cl = taffy.layout(header_node).copied().unwrap_or_default();
        let Some(header) = self.header.as_mut() else {
            return;
        };
        let target = Point::new(rect.x0, rect.y0);
        header.as_mut().apply_layout(
            taffy,
            header_node,
            Point::new(
                target.x - f64::from(cl.location.x),
                target.y - f64::from(cl.location.y),
            ),
        );
        self.header_origin = target;
    }

    fn forward_to_content(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        floating_surface::DetachedContent::forward(
            &mut self.content,
            self.host_content,
            self.detached.as_ref(),
            event,
            ctx,
        )
    }

    fn grip(&self) -> Option<&super::BottomSheet> {
        self.foot
            .as_ref()
            .filter(|_| self.up() && self.layout.as_ref().is_some_and(|l| l.foot))
    }

    fn forward_cursor(
        &mut self,
        device_id: winit::event::DeviceId,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        let local = self.drawn.to_local(self.last_cursor);
        self.forwarded_cursor = Some(local);
        let moved = WindowEvent::CursorMoved {
            device_id,
            position: winit::dpi::PhysicalPosition::new(
                local.x * ctx.scale_factor,
                local.y * ctx.scale_factor,
            ),
        };
        self.forward_to_header(&moved, ctx);
        self.forward_to_content(&moved, ctx);
    }

    fn drag_sheet(
        &mut self,
        event: &WindowEvent,
        ctx: &tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        let Some(grip) = self.grip() else {
            return false;
        };
        if !grip.is_dragging() && self.content_overlay_open() {
            return false;
        }
        let motion = self.layout_theme.motion();
        let Some(sheet) = &mut self.foot else {
            return false;
        };
        if matches!(event, WindowEvent::Focused(false)) && sheet.is_dragging() {
            sheet.cancel_drag(motion);
            return false;
        }
        if !sheet.handle_event(event, ctx, motion).taken() {
            // During a drag only the finger holding the grip can act.
            return matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                }
            ) && sheet.is_dragging();
        }
        if sheet.detent() != super::SheetDetent::Full {
            // The owner decides whether to close. If it keeps the dialog
            // open (for example to confirm a discard), return to full height.
            sheet.set_detent(
                super::SheetDetent::Full,
                tilo_ui_base::tokens::MotionSource::Gesture,
                motion,
            );
            self.dismiss();
        }
        true
    }

    /// Whether the dialog had a way out to take.
    fn dismiss(&mut self) -> bool {
        if let Some(dismiss) = self.dismiss.as_mut() {
            dismiss.emit();
        } else if let Some(cancel) = self.secondary_action.as_mut() {
            cancel.run();
        } else {
            return false;
        }
        true
    }

    fn activate(&mut self, slot: Slot) {
        if !self.slot_enabled(slot) {
            return;
        }
        let action = match slot {
            Slot::Primary => self.primary_action.as_mut(),
            Slot::Secondary => self.secondary_action.as_mut(),
            Slot::Tertiary => self.tertiary_action.as_mut(),
        };
        if let Some(action) = action {
            action.run();
        }
    }

    fn default_slot(&self) -> Option<Slot> {
        if self.destructive {
            self.secondary_action.is_some().then_some(Slot::Secondary)
        } else {
            Some(Slot::Primary)
        }
    }

    fn focused_slot(&self) -> Option<Slot> {
        self.keys.iter().find(|k| k.focused).map(|k| k.slot)
    }

    fn scroll_by(&mut self, dy: f64) -> bool {
        let Some(layout) = &self.layout else {
            return false;
        };
        if !layout.body_overflows {
            return false;
        }
        let max_scroll = (self.content_size.1 - layout.body.height()).max(0.0);
        let next = (self.scroll + dy).clamp(0.0, max_scroll);
        if (next - self.scroll).abs() < 0.01 {
            return false;
        }
        self.scroll = next;
        self.keep_scroll();
        if self.host_content.is_some() {
            self.stale = true;
        } else {
            self.place_detached();
        }
        true
    }

    fn paint_scroll_edges(&self, scene: &mut Scene, transform: Affine, theme: &Theme) {
        let Some(layout) = &self.layout else { return };
        if !layout.body_overflows {
            return;
        }
        let body = layout.body;
        let card = layout.card;
        let rule = f64::from(theme.tokens.metrics.chrome_rule_px).max(1.0);
        let hairline = tilo_ui_base::chrome::chrome_hairline(theme);
        let max_scroll = (self.content_size.1 - body.height()).max(0.0);
        if self.scroll > 0.5 {
            scene.fill(
                Fill::NonZero,
                transform,
                hairline,
                None,
                &Rect::new(card.x0, body.y0 - rule, card.x1, body.y0),
            );
        }
        if self.scroll < max_scroll - 0.5 {
            scene.fill(
                Fill::NonZero,
                transform,
                hairline,
                None,
                &Rect::new(card.x0, body.y1, card.x1, body.y1 + rule),
            );
        }
        let gutter = f64::from(theme.tokens.metrics.scrollbar_gutter);
        let track = Rect::new(card.x1 - gutter, body.y0, card.x1, body.y1);
        tilo_ui_base::scroll::scrollbar::Scrollbar::vertical().draw(
            scene,
            transform,
            track,
            tilo_ui_base::widget::ScrollMetrics::new(
                self.content_size.1,
                body.height(),
                self.scroll,
            ),
            theme,
            false,
        );
    }

    fn content_overlay_open(&self) -> bool {
        self.content.wants_pointer_capture() || self.content.modal_capture().is_some()
    }
}

impl<C: Widget + 'static> ModalDialog<C> {
    pub fn handle_detached(
        &mut self,
        event: &WindowEvent,
        scale_factor: f64,
        modifiers: Modifiers,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ObjId,
    ) -> bool {
        if !self.up() {
            return false;
        }
        let mut taffy = TaffyTree::new();
        let Ok(node) = taffy.new_leaf(Style::default()) else {
            return true;
        };
        let mut handled = false;
        let mut focus_target = None;
        self.handle_event(
            event,
            &mut tilo_ui_base::widget::EventCtx {
                scale_factor,
                modifiers: &modifiers,
                state: state.reborrow(),
                path,
                handled: &mut handled,
                focus_target: &mut focus_target,
                node_id: node,
                taffy: &taffy,
            },
        );
        handled
    }
}

impl Widget for ModalDialog<dyn Widget> {
    fn set_interaction_environment(&mut self, environment: InteractionEnvironment) {
        if self.environment != environment {
            self.environment = environment;
            self.laid_out_for = None;
        }
        for child in self.children_mut() {
            child.set_interaction_environment(environment);
        }
    }

    fn set_platform_conventions(&mut self, conventions: PlatformConventions) {
        let reorders = self.platform.dialog_action_order() != conventions.dialog_action_order();
        self.platform = conventions;
        self.content.set_platform_conventions(conventions);
        if let Some(header) = self.header.as_deref_mut() {
            header.set_platform_conventions(conventions);
        }
        if reorders && self.host_content.is_some() {
            self.structure_dirty = true;
        }
        self.laid_out_for = None;
        let theme = self.layout_theme.clone();
        tilo_ui_base::text_render::with_layout_renderer(&theme, |tr| {
            if self.host_content.is_some() {
                self.resolve(&theme, tr);
            } else {
                self.relayout_detached(&theme, tr);
            }
        });
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        self.content.sync(state, path);
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        if self.up() && (self.stale || self.remeasure) {
            tilo_ui_base::widget::note_layout_moved();
        }
        tilo_ui_base::widget::defaults::update(self.children_mut(), state, path)
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.layout_theme = theme.clone();
        self.structure_dirty = false;
        self.detached = None;
        let content_node = within_dialog_body(|| self.content.build_layout(taffy, theme, node_map));
        // The body is measured as wide as the sheet holds, not as wide as the window: what it
        // wraps or scrolls is laid out at the width it stands in, and a piece of its own that
        // asks for a smaller width still keeps the smaller one.
        if let Ok(mut style) = taffy.style(content_node).cloned() {
            style.size.width = taffy::Dimension::percent(1.0);
            let widest = f64::from(theme.tokens.metrics.panel_width_sheet);
            let held = body_width(
                Rect::new(0.0, 0.0, widest * 4.0, widest * 4.0),
                self.max_width,
                theme,
            );
            style.max_size.width = taffy::Dimension::length(tilo_ui_base::num::f32_of_f64(held));
            let _ = taffy.set_style(content_node, style);
        }
        self.host_content = Some(content_node);
        self.header_detached = None;
        let header_node = self
            .header
            .as_mut()
            .map(|header| header.as_mut().build_layout(taffy, theme, node_map));
        self.header_node = header_node;
        let dialog = self.test_id.clone();
        let leads = self.default_slot();
        self.keys = self
            .slots_in_focus_order()
            .into_iter()
            .map(|slot| FooterKey {
                leads: Some(slot) == leads,
                ..FooterKey::new(
                    slot,
                    self.slot_action(slot),
                    dialog.as_deref(),
                    self.slot_target(slot),
                )
            })
            .collect();

        let mut children = vec![content_node];
        children.extend(header_node);
        for key in &mut self.keys {
            children.push(key.build_layout(taffy, theme, node_map));
        }
        let inset = tilo_ui_base::num::f32_of_f64(pad(theme));
        let node = taffy.parent_node(
            Style {
                display: taffy::Display::Block,
                position: taffy::Position::Absolute,
                inset: taffy::Rect {
                    left: taffy::LengthPercentageAuto::length(0.0),
                    top: taffy::LengthPercentageAuto::length(0.0),
                    right: taffy::LengthPercentageAuto::auto(),
                    bottom: taffy::LengthPercentageAuto::auto(),
                },
                padding: taffy::Rect {
                    left: taffy::LengthPercentage::length(inset),
                    right: taffy::LengthPercentage::length(inset),
                    top: taffy::LengthPercentage::length(0.0),
                    bottom: taffy::LengthPercentage::length(0.0),
                },
                size: Size::from_percent(1.0, 1.0),
                ..Default::default()
            },
            &children,
        );
        self.remeasure = true;
        node
    }

    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut TextRenderer,
    ) -> bool {
        let Ok(l) = taffy.layout(node).copied() else {
            return false;
        };
        let node_w = f64::from(l.size.width);
        // Compact presentation depends on both viewport axes. A synthetic
        // one-pixel height would classify every shell sheet as a page and
        // measure its body at the wrong width, leaving it perpetually dirty.
        // A presented dialog's last painted viewport can precede a resize.
        // Measure against the current host tree before the next paint, so
        // its body and wrapped text use the width they will actually occupy.
        let window = self
            .window_node
            .and_then(|window| window_node_rect(taffy, node, window))
            .or_else(|| tree_window(taffy, node))
            .unwrap_or_else(|| {
                if self.presented {
                    self.window
                } else {
                    Rect::new(0.0, 0.0, node_w, f64::from(l.size.height))
                }
            });
        let body_w = body_width(window, self.max_width, &self.layout_theme);
        let side = tilo_ui_base::num::f32_of_f64(((node_w - body_w) / 2.0).max(0.0));
        let Ok(mut style) = taffy.style(node).cloned() else {
            return false;
        };
        let wanted = taffy::LengthPercentage::length(side.floor());
        if style.padding.left == wanted && style.padding.right == wanted {
            return false;
        }
        style.padding.left = wanted;
        style.padding.right = wanted;
        taffy.set_style(node, style).is_ok()
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let host_window = current_window();
        self.window_node = host_window.map(|(window, _)| window);
        if !self.presented {
            self.window = host_window.map(|(_, rect)| rect).unwrap_or_else(|| {
                tree_window(taffy, node)
                    .unwrap_or_else(|| tilo_ui_base::widget::layout_rect(taffy, node, origin))
            });
        }
        let Some(content_node) = taffy
            .children(node)
            .ok()
            .and_then(|c| c.first().copied())
            .filter(|&c| Some(c) == self.host_content)
        else {
            return;
        };
        let cl = taffy.layout(content_node).copied().unwrap_or_default();
        let size = (f64::from(cl.size.width), f64::from(cl.size.height));
        if (size.1 - self.content_size.1).abs() > 0.5 {
            self.trim = 0.0;
        }
        self.content_size = size;
        self.header_size = self
            .header_node
            .and_then(|header| taffy.layout(header).ok())
            .map_or((0.0, 0.0), |l| {
                (f64::from(l.size.width), f64::from(l.size.height))
            });
        let theme = self.layout_theme.clone();
        tilo_ui_base::text_render::with_layout_renderer(&theme, |tr| self.resolve(&theme, tr));
        self.content_laid_out_in = self.body_rect().width();
        let place = |dialog: &mut Self| {
            let target = dialog.content_target();
            dialog.content.apply_layout(
                taffy,
                content_node,
                Point::new(
                    target.x - f64::from(cl.location.x),
                    target.y - f64::from(cl.location.y),
                ),
            );
            dialog.content_origin = target;
        };
        place(self);
        self.place_header_hosted(taffy);
        if self.scroll <= 0.0 && self.trim == 0.0 {
            self.trim_to_content_boundary();
        }
        self.stale = false;
        self.remeasure = false;
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        if !self.appear.is_drawn() {
            self.picture = None;
            return;
        }
        if !self.up()
            && let Some(picture) = &self.picture
        {
            picture.leave(scene, transform, theme, &self.appear);
            return;
        }
        // Each change starts on the motion the person allows, which only the theme says.
        self.appear.follow(self.up(), theme.motion());
        if let Some(window) = env.viewport {
            self.window = window;
            self.presented = true;
        }
        if self.up() && self.host_content.is_some() {
            if self.laid_out_for != Some(self.key(theme)) {
                self.resolve(theme, text_renderer);
                self.stale = true;
            }
            let body_w = self.body_rect().width();
            if (self.content_laid_out_in - body_w).abs() > 1.0 {
                self.remeasure = true;
                self.stale = true;
            }
        } else if self.up()
            && (self.laid_out_for != Some(self.key(theme)) || self.detached.is_none())
        {
            self.relayout_detached(theme, text_renderer);
        }
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let primary_enabled = self.primary_enabled_now();
        for key in &mut self.keys {
            key.enabled = key.slot != Slot::Primary || primary_enabled;
        }
        let mut offset = 0.0;
        if let Some(sheet) = self.foot.as_mut().filter(|_| layout.foot) {
            sheet.advance(tilo_ui_base::motion::frame_now());
            let reveal = if theme.motion().reduced() || sheet.is_moving() {
                1.0
            } else {
                self.appear.progress()
            };
            let placed = sheet.place(
                foot_frame(&layout, target(theme, self.environment)),
                reveal,
                true,
            );
            offset = layout.card.height() - placed.panel.height();
        }
        let mut picture = self.picture.take();
        if self.foot.is_some() && self.up() {
            let frame = picture.get_or_insert_with(|| {
                Box::new(SheetPicture {
                    foreground: Scene::new(),
                    layout: layout.clone(),
                    offset,
                    progress: self.appear.progress(),
                })
            });
            frame.foreground.reset();
            frame.layout.clone_from(&layout);
            frame.offset = offset;
            frame.progress = self.appear.progress();
        } else {
            picture = None;
        }
        let pose = layout.over_scrim(scene, transform, theme, &self.appear, offset);
        self.drawn = Pose {
            transform: pose.applied_to(Affine::translate((0.0, offset))),
            ..pose
        };
        let focused = self.focused_slot();
        let (mut actions, slots) = self.actions();
        for ((action, rect), slot) in actions.iter_mut().zip(&layout.actions).zip(&slots) {
            *action = action
                .hovered(self.hovered(*rect))
                .focused(focused == Some(*slot));
        }
        let close_hovered = layout.close.is_some_and(|c| self.hovered(c));
        let spec = ModalSpec::new(&self.title)
            .icon(self.icon)
            .actions(&actions)
            .platform_conventions(self.platform)
            .closable(layout.close.is_some())
            .close_hovered(close_hovered);
        let Some(transform) = pose.begin(scene, transform, layout.scrim) else {
            return;
        };
        let output = scene;
        let placement = transform;
        let (scene, transform) = if let Some(frame) = &mut picture {
            tilo_ui_base::part_paint::backdrop::nest_scene(&frame.foreground);
            (&mut frame.foreground, Affine::IDENTITY)
        } else {
            (&mut *output, placement)
        };
        if let Some(sheet) = self.foot.as_ref().filter(|_| layout.foot) {
            sheet.paint_in(scene, transform, theme, layout.scrim);
        }
        let transform = transform * Affine::translate((0.0, offset));
        paint_sheet(scene, transform, text_renderer, theme, &layout, &spec);
        paint_actions(scene, transform, text_renderer, theme, &layout, &spec);
        drop(actions);

        // The header stands on the sheet above the body, which scrolls
        // under it: it is drawn where it is, never moved by the scroll.
        let on_panel = on_sheet(theme);
        if let (Some(header), Some(rect)) = (self.header.as_mut(), layout.header) {
            let shift = Point::new(rect.x0, rect.y0) - self.header_origin;
            header.draw_child(
                scene,
                transform * Affine::translate(shift),
                text_renderer,
                &on_panel,
                &env,
            );
        }
        if layout.body_overflows {
            scene.push_layer(
                Fill::NonZero,
                BlendMode::default(),
                1.0,
                transform,
                &layout.body,
            );
        }
        let shift = self.content_target() - self.content_origin;
        let content_transform = transform * Affine::translate(shift);
        self.content
            .draw_child(scene, content_transform, text_renderer, &on_panel, &env);
        if layout.body_overflows {
            scene.pop_layer();
        }
        self.paint_scroll_edges(scene, transform, theme);
        self.content
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ));
        if let Some(frame) = picture {
            tilo_ui_base::part_paint::backdrop::append_nested(output, &frame.foreground, placement);
            self.picture = Some(frame);
        }
        pose.end(output);
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if !self.up() {
            return;
        }
        if let WindowEvent::CursorMoved { position, .. } = event {
            self.last_cursor = ctx.logical(position);
            self.pointer_inside = true;
        }
        if self.drag_sheet(event, ctx) {
            *ctx.handled = true;
            return;
        }
        let local = self.drawn.to_local(self.last_cursor);
        match event {
            WindowEvent::CursorMoved { device_id, .. } => self.forward_cursor(*device_id, ctx),
            // A stationary pointer can be over a different control by the
            // time the button goes down. Refresh the child's hover first.
            WindowEvent::MouseInput { device_id, .. }
            | WindowEvent::MouseWheel { device_id, .. }
                if self.pointer_inside && self.forwarded_cursor != Some(local) =>
            {
                self.forward_cursor(*device_id, ctx);
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer_inside = false;
                self.forwarded_cursor = None;
                self.forward_to_header(event, ctx);
                self.forward_to_content(event, ctx);
            }
            _ => {}
        }
        match event {
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(NamedKey::Escape),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                if !(self.content_overlay_open() && self.forward_to_content(event, ctx)) {
                    self.dismiss();
                }
                *ctx.handled = true;
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(key @ (NamedKey::Enter | NamedKey::Space)),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                if let Some(slot) = self.focused_slot() {
                    self.activate(slot);
                } else {
                    let enter = *key == NamedKey::Enter;
                    let content_handled = self.forward_to_header(event, ctx)
                        || self.forward_to_content(event, ctx)
                        || tilo_ui_base::widget::activate_focused(
                            &mut self.content,
                            &mut ctx.state,
                            ctx.path,
                            enter,
                        );
                    if !content_handled
                        && enter
                        && let Some(slot) = self.default_slot()
                    {
                        if slot == Slot::Primary
                            && self.primary_action.is_some()
                            && !self.primary_enabled_now()
                            && let Some(notify) = &mut self.disabled_enter
                        {
                            notify();
                        } else {
                            self.activate(slot);
                        }
                    }
                }
                *ctx.handled = true;
            }
            // Text arrives from an input method, not only as key presses.
            WindowEvent::KeyboardInput { .. } | WindowEvent::Ime(_) => {
                self.forward_to_header(event, ctx);
                self.forward_to_content(event, ctx);
                *ctx.handled = true;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let over_body = self.body_rect().contains(local) || self.over_header(local);
                let consumed = (over_body || self.content_overlay_open())
                    && self.forward_to_content(event, ctx);
                if !consumed && over_body {
                    let dy = match delta {
                        winit::event::MouseScrollDelta::LineDelta(_, y) => {
                            -f64::from(*y) * f64::from(theme_line(&self.layout_theme))
                        }
                        winit::event::MouseScrollDelta::PixelDelta(p) => -p.y / ctx.scale_factor,
                    };
                    self.scroll_by(dy);
                }
                *ctx.handled = true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if self.content_overlay_open() && self.forward_to_content(event, ctx) {
                    *ctx.handled = true;
                    return;
                }
                let p = local;
                // A dialog opened before its first placement has no card to hit yet: the press
                // lands on the scrim, which dismisses when it may.
                let hit = self
                    .pointer_inside
                    .then(|| match self.layout.as_ref() {
                        Some(layout) => layout.hit_drawn(self.drawn, self.last_cursor),
                        None if self.dismiss_on_scrim => Some(ModalHit::Scrim),
                        None => None,
                    })
                    .flatten();
                match hit {
                    Some(ModalHit::Close) => {
                        self.dismiss();
                    }
                    Some(ModalHit::Scrim) if self.dismiss_on_scrim => {
                        self.dismiss();
                    }
                    Some(ModalHit::Action(i)) => {
                        if let Some(slot) = self.slots.get(i).copied() {
                            self.activate(slot);
                        }
                    }
                    Some(ModalHit::Card) => {
                        if self.over_header(p) {
                            self.forward_to_header(event, ctx);
                        } else if self.body_rect().contains(p) {
                            self.forward_to_content(event, ctx);
                        }
                    }
                    Some(ModalHit::Scrim) | None => {}
                }
                *ctx.handled = true;
            }
            WindowEvent::MouseInput { .. } => {
                if self.over_header(local) {
                    self.forward_to_header(event, ctx);
                } else if self.dialog_rect().contains(local) || self.content_overlay_open() {
                    self.forward_to_content(event, ctx);
                }
                *ctx.handled = true;
            }
            _ => {}
        }
    }

    fn name(&self) -> &'static str {
        "ModalDialog"
    }

    fn test_id(&self) -> Option<&str> {
        self.test_id.as_deref()
    }

    fn claims_raw_touch(&self, point: Point) -> bool {
        self.grip().is_some_and(|sheet| sheet.claims_touch(point))
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.grip()?.cursor_shape(point)
    }

    fn modal_capture(&self) -> Option<Rect> {
        self.up().then(|| {
            self.drawn
                .drawn_rect(self.dialog_rect())
                .intersect(self.window)
        })
    }

    fn dismiss_presented_modal(&mut self) -> bool {
        self.shut(tilo_ui_base::tokens::MotionSource::Pointer)
    }

    /// A press off the card goes as one on the scrim: only when the dialog dismisses there, and
    /// through its own dismissal, which the view that opened it hears.
    fn dismiss_by_press_off(&mut self) -> bool {
        self.up() && self.dismiss_on_scrim && self.dismiss()
    }

    fn presents_modal(&self) -> bool {
        self.is_drawn()
    }

    fn children(&self) -> Vec<&dyn Widget> {
        if !self.is_drawn() {
            return Vec::new();
        }
        let mut children: Vec<&dyn Widget> = Vec::new();
        children.extend(self.header.as_deref().map(|h| h as &dyn Widget));
        children.push(&self.content);
        children.extend(self.keys.iter().map(|k| k as &dyn Widget));
        children
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        if self.is_drawn() {
            if let Some(header) = self.header.as_deref() {
                visitor(header);
            }
            visitor(&self.content);
            for key in &self.keys {
                visitor(key);
            }
        }
    }

    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        if let Some(header) = self.header.as_deref() {
            visitor(header);
        }
        visitor(&self.content);
        for key in &self.keys {
            visitor(key);
        }
        true
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        if !self.is_drawn() {
            return Vec::new();
        }
        let mut children: Vec<&mut (dyn Widget + '_)> = Vec::new();
        if let Some(header) = self.header.as_deref_mut() {
            children.push(header as &mut dyn Widget);
        }
        children.push(&mut self.content);
        children.extend(self.keys.iter_mut().map(|k| k as &mut (dyn Widget + '_)));
        children
    }

    fn take_structure_dirty(&mut self) -> bool {
        let own = std::mem::take(&mut self.structure_dirty);
        let drawn = self.is_drawn();
        let content = drawn && self.content.take_structure_dirty();
        let header = drawn
            && self
                .header
                .as_deref_mut()
                .is_some_and(Widget::take_structure_dirty);
        if content || header {
            self.invalidate_layout();
        }
        if self.host_content.is_some() {
            own || content || header
        } else {
            false
        }
    }

    fn is_layout_dirty(&self) -> bool {
        self.stale
            || self.remeasure
            || (self.is_drawn()
                && (self.content.is_layout_dirty()
                    || self.header.as_deref().is_some_and(Widget::is_layout_dirty)))
    }

    fn layout_needs_measure(&self) -> bool {
        self.remeasure
            || (self.is_drawn()
                && (self.content.layout_needs_measure()
                    || self
                        .header
                        .as_deref()
                        .is_some_and(Widget::layout_needs_measure)))
    }

    fn needs_redraw(&self) -> bool {
        // Opening, closing and every move are marked stale; an open sheet
        // otherwise changes only through its content or an event.
        self.stale
            || self.appear.is_moving()
            || self.grip().is_some_and(super::BottomSheet::is_moving)
            || (self.is_drawn()
                && (self.content.needs_redraw()
                    || self.content.needs_animation_frame()
                    || self
                        .header
                        .as_deref()
                        .is_some_and(|h| h.needs_redraw() || h.needs_animation_frame())))
    }

    fn needs_animation_frame(&self) -> bool {
        self.appear.is_moving()
            || self.grip().is_some_and(super::BottomSheet::is_moving)
            || (self.is_drawn()
                && (self.stale
                    || self.content.needs_animation_frame()
                    || self
                        .header
                        .as_deref()
                        .is_some_and(Widget::needs_animation_frame)))
    }

    fn get_rect(&self) -> Rect {
        self.dialog_rect()
    }

    fn traps_focus(&self) -> bool {
        self.up()
    }

    fn accessibility_hidden(&self) -> bool {
        // Only the picture leaves. The dialog no longer takes input.
        !self.up()
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let title = widget_text(&self.title);
        let name = (!title.is_empty()).then_some(title);
        let mut node = AccessNode::new(Role::Dialog)
            .with_optional_name(name)
            .with_state(AccessState {
                modal: true,
                hidden: self.accessibility_hidden(),
                ..Default::default()
            });
        node.description.clone_from(&self.description);
        if self.up() && self.keys.is_empty() {
            for (key, index, action, bounds, enabled) in [
                (
                    "primary",
                    1,
                    &self.primary_action,
                    self.primary_rect(),
                    self.primary_enabled_now(),
                ),
                (
                    "secondary",
                    2,
                    &self.secondary_action,
                    self.secondary_rect(),
                    true,
                ),
                (
                    "tertiary",
                    4,
                    &self.tertiary_action,
                    self.tertiary_rect(),
                    true,
                ),
            ] {
                if let Some(action) = action {
                    let mut state = AccessState::new()
                        .focusable(enabled)
                        .consent(key != "secondary");
                    state.disabled = !enabled;
                    node.children.push(
                        AccessNode::new(Role::Button)
                            .with_name(widget_text(&action.label))
                            .with_key(index)
                            .with_state(state)
                            .with_bounds(self.environment.minimum_target_rect(bounds))
                            .with_action_target(format!("dialog:{}:{key}", self.action_identity)),
                    );
                }
            }
        }
        if self.up() && self.closable() {
            node.children.push(
                AccessNode::new(Role::Button)
                    .with_name(tilo_ui_base::i18n::widget_format(
                        "widget-dialog-close",
                        &[],
                    ))
                    .with_key(3)
                    .with_state(AccessState::new().focusable(true))
                    .with_bounds(
                        self.environment
                            .minimum_target_rect(self.close_rect().unwrap_or(Rect::ZERO)),
                    )
                    .with_action_target(self.close_target()),
            );
        }
        // Keyed by its name, so its close and its Cancel keep one place across frames and are
        // published where an agent reaches them.
        Some(
            node.with_semantic_key(
                self.test_id
                    .clone()
                    .unwrap_or_else(|| format!("dialog:{}", self.action_identity)),
            ),
        )
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        _: &mut tilo_ui_base::widget::Edits<'_>,
        _: &ModelPath,
    ) -> bool {
        if !self.up() || !matches!(action, tilo_ui_base::a11y::Action::Activate) {
            return false;
        }
        let id = self.action_identity;
        let is = |name: &str| {
            target == format!("modal.{name}") || target == format!("dialog:{id}:{name}")
        };
        if is("primary") && self.primary_action.is_some() && self.primary_enabled_now() {
            self.activate(Slot::Primary);
            true
        } else if is("secondary") && self.secondary_action.is_some() {
            self.activate(Slot::Secondary);
            true
        } else if is("tertiary") && self.tertiary_action.is_some() {
            self.activate(Slot::Tertiary);
            true
        } else if is("close") && self.closable() {
            self.dismiss();
            true
        } else {
            false
        }
    }

    fn synthetic_accessibility_rect(&self, path: &[usize]) -> Option<Rect> {
        let [index] = path else { return None };
        self.accessibility()?
            .children
            .get(*index)?
            .bounds
            .map(tilo_ui_base::a11y::AccessBounds::to_rect)
    }
}

impl<C: Widget + 'static> Widget for ModalDialog<C> {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    tilo_ui_base::provides!(dyn tilo_ui_base::widget::controls::ActionControls,);

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn set_interaction_environment(&mut self, environment: InteractionEnvironment) {
        self.as_dyn_mut().set_interaction_environment(environment);
    }

    fn set_platform_conventions(&mut self, conventions: PlatformConventions) {
        self.as_dyn_mut().set_platform_conventions(conventions);
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        self.as_dyn_mut().sync(state, path);
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        self.as_dyn_mut().update(state, path)
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let node = self.as_dyn_mut().build_layout(taffy, theme, node_map);
        node_map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        node
    }

    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) -> bool {
        let mut changed = self.as_dyn_mut().adjust_layout_style(taffy, node, text);
        // A body that scrolls in the sheet takes the room the sheet has for it, so a long page
        // never reaches past the answers under it; any other content scrolls by the sheet itself.
        if !self
            .content
            .as_any_mut()
            .is_some_and(|any| any.is::<crate::widget::Scrollable>())
        {
            return changed;
        }
        // The frame the window gave the dialog, once it has been placed: the tree's root includes
        // the window's own bar, which is no part of the room the sheet has.
        let window = if self.window.height() > 0.0 {
            self.window
        } else {
            self.window_node
                .and_then(|window| window_node_rect(taffy, node, window))
                .or_else(|| tree_window(taffy, node))
                .unwrap_or(self.window)
        };
        if window.height() <= 0.0 {
            return changed;
        }
        let labels: Vec<(String, ModalEmphasis)> = self
            .keys
            .iter()
            .map(|key| {
                let emphasis = match key.slot {
                    Slot::Primary if self.destructive => ModalEmphasis::Danger,
                    Slot::Primary => ModalEmphasis::Primary,
                    Slot::Secondary => ModalEmphasis::Secondary,
                    Slot::Tertiary if self.tertiary_destructive => ModalEmphasis::AlternateDanger,
                    Slot::Tertiary => ModalEmphasis::Alternate,
                };
                (key.label.clone(), emphasis)
            })
            .collect();
        let actions: Vec<ModalAction<'_>> = labels
            .iter()
            .map(|(label, emphasis)| match emphasis {
                ModalEmphasis::Primary => ModalAction::primary(label),
                ModalEmphasis::Secondary => ModalAction::secondary(label),
                ModalEmphasis::Danger => ModalAction::danger(label),
                ModalEmphasis::AlternateDanger => ModalAction::alternate_danger(label),
                ModalEmphasis::Alternate => ModalAction::alternate(label),
            })
            .collect();
        let closable = self.as_dyn_mut().closable();
        // A step can add a heading in this very solve. The size from
        // apply_layout still belongs to the previous step. Using it would
        // give the body a second scroll range under the footer.
        let header_height = self
            .header_node
            .and_then(|header| taffy.layout(header).ok())
            .map_or(self.header_size.1, |layout| f64::from(layout.size.height));
        let spec = ModalSpec::new(&self.title)
            .icon(self.icon)
            .actions(&actions)
            .body_height(window.height())
            .header_height(header_height)
            .max_width(self.max_width)
            .closable(closable)
            .dismiss_on_scrim(self.dismiss_on_scrim)
            .anchor(self.anchor);
        let layout = layout_for(window, &spec, text, &self.layout_theme, self.environment);
        // The room the sheet has for its body, taken from the window it stands in now: a sheet
        // first built before it was placed measured its body inside the column its view drew it
        // in, and that smaller body must not keep the sheet short once the window is known.
        let body = layout.body.height();
        // On a page the answers stand over the body's foot: what a body that scrolls keeps is
        // the room above them, so its last lines are never under a button.
        let foot = layout
            .actions
            .iter()
            .map(|action| action.y0)
            .fold(f64::INFINITY, f64::min);
        let cap = if foot.is_finite() {
            (body - (layout.body.y1 - foot).max(0.0)).max(0.0)
        } else {
            body
        };
        // No room to hold a body at all (a window shorter than the sheet's own chrome): an
        // estimate, not a measurement, so it takes nothing from the body. Clamping to zero here
        // would measure the body as nothing on every later pass and leave the sheet empty.
        if cap <= 0.5 {
            return changed;
        }
        // A body of its own that scrolls takes the room above the answers: the sheet's own
        // scroll carries any other content.
        if (cap - self.body_cap).abs() > 0.5
            && let Some(scroll) = self
                .content
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<crate::widget::Scrollable>())
        {
            self.body_cap = cap;
            if let Some(content) = self.host_content
                && let Ok(mut style) = taffy.style(content).cloned()
            {
                // Keep the content height the scroll view asked for. The available room
                // is a ceiling, including on the first frame before the retained tree
                // takes its limit from the scroll view itself.
                style.max_size.height =
                    taffy::Dimension::length(tilo_ui_base::num::f32_of_f64(cap));
                let _ = taffy.set_style(content, style);
            }
            scroll.set_max_height(tilo_ui_base::num::f32_of_f64(cap));
            changed = true;
        }
        changed
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.as_dyn_mut().apply_layout(taffy, node, origin);
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        self.as_dyn_mut()
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ));
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        self.as_dyn_mut().handle_event(event, ctx);
    }

    fn name(&self) -> &'static str {
        "ModalDialog"
    }

    fn test_id(&self) -> Option<&str> {
        self.as_dyn().test_id()
    }

    fn claims_raw_touch(&self, point: Point) -> bool {
        self.as_dyn().claims_raw_touch(point)
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.as_dyn().cursor_shape(point)
    }

    fn modal_capture(&self) -> Option<Rect> {
        self.as_dyn().modal_capture()
    }

    fn dismiss_presented_modal(&mut self) -> bool {
        self.as_dyn_mut().dismiss_presented_modal()
    }

    fn dismiss_by_press_off(&mut self) -> bool {
        self.as_dyn_mut().dismiss_by_press_off()
    }

    fn presents_modal(&self) -> bool {
        self.as_dyn().presents_modal()
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.as_dyn().children()
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        self.as_dyn().for_each_child(visitor);
    }

    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        self.as_dyn().for_each_layout_child(visitor)
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.as_dyn_mut().children_mut()
    }

    fn take_structure_dirty(&mut self) -> bool {
        self.as_dyn_mut().take_structure_dirty()
    }

    fn is_layout_dirty(&self) -> bool {
        self.as_dyn().is_layout_dirty()
    }

    fn layout_needs_measure(&self) -> bool {
        self.as_dyn().layout_needs_measure()
    }

    fn needs_redraw(&self) -> bool {
        self.as_dyn().needs_redraw() || tilo_ui_base::widget::Widget::needs_animation_frame(self)
    }

    fn needs_animation_frame(&self) -> bool {
        self.as_dyn().needs_animation_frame()
    }

    fn get_rect(&self) -> Rect {
        self.as_dyn().get_rect()
    }

    fn traps_focus(&self) -> bool {
        self.as_dyn().traps_focus()
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.as_dyn().accessibility()
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        arg2: &mut tilo_ui_base::widget::Edits<'_>,
        arg3: &ModelPath,
    ) -> bool {
        self.as_dyn_mut()
            .perform_semantic_action(target, action, arg2, arg3)
    }

    fn synthetic_accessibility_rect(&self, path: &[usize]) -> Option<Rect> {
        self.as_dyn().synthetic_accessibility_rect(path)
    }
}

thread_local! {
    static DIALOG_BODY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While building a dialog, shortcut hints are a reference to read in
/// full. A strip beside a control elsewhere can still omit trailing hints.
pub(super) fn in_dialog_body() -> bool {
    DIALOG_BODY.get()
}

fn within_dialog_body<R>(build: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            DIALOG_BODY.set(self.0);
        }
    }
    let _restore = Restore(DIALOG_BODY.replace(true));
    build()
}

thread_local! {
    static LAYOUT_WINDOW: std::cell::Cell<Option<(NodeId, Rect)>> =
        const { std::cell::Cell::new(None) };
}

/// Place a window's content (`place` runs its `apply_layout`) knowing which window it is: a host
/// laying several windows out in one tree (the shell's strip) calls this so a dialog centres on
/// its own window rather than the shared tree's root.
pub fn within_window<R>(window: NodeId, rect: Rect, place: impl FnOnce() -> R) -> R {
    struct Restore(Option<(NodeId, Rect)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            LAYOUT_WINDOW.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(LAYOUT_WINDOW.with(|cell| cell.replace(Some((window, rect)))));
    place()
}

fn current_window() -> Option<(NodeId, Rect)> {
    LAYOUT_WINDOW.with(std::cell::Cell::get)
}

fn window_node_rect(taffy: &TaffyTree<()>, node: NodeId, window: NodeId) -> Option<Rect> {
    let mut at = node;
    while at != window {
        at = taffy.parent(at)?;
    }
    let l = taffy.layout(window).ok()?;
    let rect = Rect::new(0.0, 0.0, f64::from(l.size.width), f64::from(l.size.height));
    (rect.width() > 0.0 && rect.height() > 0.0).then_some(rect)
}

fn tree_window(taffy: &TaffyTree<()>, node: NodeId) -> Option<Rect> {
    let mut root = node;
    while let Some(parent) = taffy.parent(root) {
        root = parent;
    }
    let l = taffy.layout(root).ok()?;
    let window = Rect::from_origin_size(
        (f64::from(l.location.x), f64::from(l.location.y)),
        (f64::from(l.size.width), f64::from(l.size.height)),
    );
    (window.width() > 0.0 && window.height() > 0.0).then_some(window)
}

fn foot_frame(layout: &ModalLayout, grip: f64) -> super::SheetFrame {
    super::SheetFrame {
        area: layout.card,
        peek: 0.0,
        grip,
        least_half: 0.0,
    }
}

fn theme_line(theme: &Theme) -> f32 {
    theme.text(TextRole::Body).line_height_px() * 3.0
}
mod body;
mod close_control;
mod footer_key;
mod geometry;
use body::{shorten, whole_row_top};
use footer_key::FooterKey;
pub use geometry::{layout, layout_for, rise_from_foot};
use geometry::{onto_device_pixels, target};

/// What a sheet's tests read of it from outside the module.
#[cfg(feature = "test-support")]
impl<C: Widget + ?Sized> ModalDialog<C> {
    /// Where the sheet laid itself out at the last solve.
    #[must_use]
    pub fn test_layout(&self) -> Option<&ModalLayout> {
        self.layout.as_ref()
    }

    /// The footer's actions in the order Tab walks them, and which stands focused.
    #[must_use]
    pub fn test_keys(&self) -> Vec<(Slot, bool)> {
        self.keys
            .iter()
            .map(|key| (key.slot, key.focused))
            .collect()
    }
}
