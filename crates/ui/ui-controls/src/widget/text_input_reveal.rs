//! The show/hide control every single-line secret [`super::TextInput`] carries at its trailing
//! edge.
use std::collections::HashMap;
use tilo_ui_base::i18n::widget_text;

use taffy::{Dimension, NodeId, Position, Size, Style, TaffyTree};
use vello::kurbo::{Point, Rect, RoundedRect};
use winit::event::{ElementState, MouseButton, WindowEvent};

use tilo_ui_base::icons::Icon;
use tilo_ui_paint::color_compat::ColorCompat;

use tilo_ui_base::theme::Theme;
use tilo_ui_base::{widget::ModelPath, widget::TaffyTreeExt, widget::Widget};

const SHOW_LABEL: &str = "text-input-show-password";
const HIDE_LABEL: &str = "text-input-hide-password";

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent reveal, pointer, focus and availability flags"
)]
pub struct RevealToggle {
    revealed: bool,
    enabled: bool,
    rect: Rect,
    hovered: bool,
    pressed: crate::pointer_replay::HeldPress,
    focused: bool,
    test_id: String,

    dirty: bool,
}

impl RevealToggle {
    pub fn new() -> Self {
        Self {
            dirty: true,
            revealed: false,
            enabled: true,
            rect: Rect::ZERO,
            hovered: false,
            pressed: crate::pointer_replay::HeldPress::default(),
            focused: false,
            test_id: "text_input_reveal".to_string(),
        }
    }

    pub fn revealed(&self) -> bool {
        self.revealed
    }

    pub fn set_revealed(&mut self, on: bool) {
        self.dirty = true;
        self.revealed = on;
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.dirty = true;
        self.enabled = enabled;
        if !enabled {
            self.hovered = false;
            self.pressed.cancel();
            self.focused = false;
        }
    }

    pub fn set_field_id(&mut self, field_id: &str) {
        self.dirty = true;
        self.test_id = if field_id.is_empty() {
            "text_input_reveal".to_string()
        } else {
            format!("{field_id}_reveal")
        };
    }

    pub fn width_for(field_height: f64) -> f64 {
        field_height.clamp(24.0, 48.0)
    }

    /// Place the control at the field's trailing edge, clear of `inset` — the
    /// square the field's own trailing accessory (a go button) keeps
    /// outermost, so two controls never sit on the same pixels.
    pub fn place(&mut self, field: Rect, inset: f64) {
        let width = Self::width_for(field.height());
        let edge = (field.x1 - inset).max(field.x0 + width);
        self.rect = Rect::new(edge - width, field.y0, edge, field.y1);
    }

    pub fn contains(&self, point: Point) -> bool {
        self.enabled && self.rect.contains(point)
    }

    fn label(&self) -> &'static str {
        if self.revealed {
            HIDE_LABEL
        } else {
            SHOW_LABEL
        }
    }

    fn toggle(&mut self) -> bool {
        if !self.enabled {
            return false;
        }
        self.revealed = !self.revealed;
        true
    }

    pub fn tooltip_at(&self, point: Point) -> Option<(Rect, String)> {
        self.contains(point)
            .then(|| (self.rect, widget_text(self.label())))
    }
}

impl Widget for RevealToggle {
    fn composition_follows_allocation(&self) -> bool {
        true
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "the control is a few dozen logical pixels, far inside f32"
        )]
        let width = Self::width_for(self.rect.height().max(40.0)) as f32;
        let style = Style {
            position: Position::Absolute,
            size: Size {
                width: Dimension::length(width),
                height: Dimension::percent(1.0),
            },
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, _text_renderer, theme, mut env) = ctx.parts();
        if self.rect.is_zero_area() {
            return;
        }
        let metrics = &theme.tokens.metrics;
        let side = f64::from(metrics.bar_control_height).min(self.rect.height());
        let face = RoundedRect::from_rect(
            Rect::from_center_size(self.rect.center(), (side, side)),
            f64::from(theme.tokens.radii.item),
        );
        // The reveal stands beside the field's text, so its eye is as large as the glyph beside a
        // title, not the one inside a dense control.
        let glyph = f64::from(metrics.icon_lg).min(side);
        if self.enabled && (self.hovered || self.pressed.held().is_some()) {
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                theme.tokens.colors.lift_on(
                    theme.tokens.colors.surfaces.raised,
                    if self.pressed.held().is_some() {
                        1.0
                    } else {
                        0.5
                    },
                ),
                None,
                &face,
            );
        }
        if self.enabled && self.focused {
            crate::widget::paint_focus_ring(
                scene,
                transform,
                face.rect(),
                face.radii().top_left,
                theme,
            );
        }
        let color = if !self.enabled {
            theme
                .text_dim
                .with_alpha_factor(tilo_ui_base::widget::DISABLED_ALPHA)
        } else if self.hovered || self.focused {
            theme.text_primary
        } else {
            theme.text_dim
        };
        let icon = if self.revealed {
            Icon::EyeOff
        } else {
            Icon::Eye
        };
        icon.draw(
            scene,
            transform,
            Rect::from_center_size(self.rect.center(), (glyph, glyph)),
            color,
        );
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        self.dirty = true;
        if !self.enabled {
            return;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                // A hover change is a repaint, never consumed input.
                self.hovered = self.rect.contains(ctx.logical(position));
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                use crate::pointer_replay::{PressAt, Release};
                let at = self
                    .hovered
                    .then_some(PressAt::one(&self.test_id, self.rect));
                match state {
                    // Keyboard focus deliberately stays where it was: a
                    // pointer reveal must not pull the caret out of the field.
                    ElementState::Pressed => {
                        if let Some(at) = at {
                            self.pressed.press(at);
                            *ctx.handled = true;
                        }
                    }
                    ElementState::Released => {
                        let release = self.pressed.release(at);
                        *ctx.handled |= release.ended();
                        if release == Release::Click(()) {
                            self.toggle();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn needs_redraw(&self) -> bool {
        tilo_ui_base::widget::redraw_or_children(self.dirty, self)
    }
    fn mark_drawn(&mut self) {
        self.dirty = false;
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
    }

    fn name(&self) -> &'static str {
        "PasswordReveal"
    }

    fn test_id(&self) -> Option<&str> {
        Some(self.test_id.as_str())
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn tooltip(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.enabled
            .then(|| std::borrow::Cow::Borrowed(self.label()))
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.contains(point)
            .then_some(winit::window::CursorIcon::Pointer)
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn set_focus(&mut self, focused: bool) {
        self.dirty = true;
        self.focused = focused && self.enabled;
    }

    fn is_focused(&self) -> bool {
        self.focused
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _path: &ModelPath,
    ) -> bool {
        match action {
            tilo_ui_base::a11y::Action::Activate => self.toggle(),
            _ => false,
        }
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        Some(
            AccessNode::new(Role::Button)
                .with_name(widget_text(self.label()))
                .with_state(
                    AccessState::new()
                        .focused(self.focused)
                        .disabled(!self.enabled),
                ),
        )
    }

    fn is_layout_dirty(&self) -> bool {
        false
    }
}
