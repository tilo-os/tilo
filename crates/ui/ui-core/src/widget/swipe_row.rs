//! [`SwipeRow`] — a row that follows the finger sideways and uncovers what swiping it does.

use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, Vec2};
use vello::peniko::Fill;
use winit::event::{TouchPhase, WindowEvent};

use tilo_ui_base::icons::Icon;
use tilo_ui_base::{motion::Direction, motion::MotionValue, motion::Snap};

use crate::widget::SwipeActionProps;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::virtual_viewport::KineticSampler;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::{tokens::MotionSource, tokens::TextRole};
use tilo_ui_base::{widget::Decorator, widget::Element, widget::EventCtx, widget::Widget};

/// How far a released row must have moved, as a share of its width, for its action to run.
pub const COMMIT_SHARE: f64 = 0.35;
/// How far a finger moves before the row decides whether the drag is sideways: the platform's
/// tap slop, past which a touch is no tap.
const SLOP: f64 = tilo_ui_base::interaction::TouchPointerEmulator::TAP_SLOP;

struct Side {
    icon: Icon,
    label: String,
    destructive: bool,
    run: Option<Box<dyn FnMut()>>,
}

impl Side {
    fn of(props: SwipeActionProps) -> Self {
        let SwipeActionProps {
            label,
            icon,
            destructive,
            swipe,
        } = props;
        Self {
            icon: icon.unwrap_or(if destructive {
                Icon::Trash
            } else {
                Icon::Check
            }),
            label,
            destructive,
            run: swipe.handler(),
        }
    }
}

const POINTER: u64 = u64::MAX;

/// Whether the contact `id` moves `drag`: its own finger, or the pointer the platform makes of
/// a finger (a touchscreen's drag reaches widgets as the pointer once it heads across).
fn follows(drag: &Drag, id: u64) -> bool {
    drag.id == id || id == POINTER
}

struct Drag {
    id: u64,
    start: Point,
    from: f64,
    /// Whether the drag is sideways: unknown until it moved past [`SLOP`].
    sideways: Option<bool>,
    /// Whether the finger left where it came down: a contact that never did is a tap.
    dragged: bool,
    last_x: f64,
    samples: KineticSampler,
}

#[tilo_ui_base::component::not_a_component(
    part,
    "a row's swipe, from `ui.Swipe` and its `swipe` slot"
)]
pub struct SwipeRow {
    content: Element,
    leading: Option<Side>,
    trailing: Option<Side>,
    offset: MotionValue<f64>,
    drag: Option<Drag>,
    drawn: f64,
    ran: usize,
    /// Whether the person uses a touchscreen now: a finger's sideways drag then reaches the row
    /// as a left-button drag ([`tilo_ui_base::interaction::TouchClaim::DragAcross`]); a mouse's drag
    /// selects text instead.
    touch: bool,
    pointer: Point,
}

impl SwipeRow {
    /// `content`, swiping to `leading` and `trailing` (either may be absent).
    #[must_use]
    pub fn new(
        content: Element,
        leading: Option<SwipeActionProps>,
        trailing: Option<SwipeActionProps>,
    ) -> Self {
        Self {
            content,
            leading: leading.map(Side::of),
            trailing: trailing.map(Side::of),
            offset: MotionValue::new(0.0),
            drag: None,
            drawn: 0.0,
            ran: 0,
            touch: false,
            pointer: Point::ZERO,
        }
    }

    #[must_use]
    pub fn offset(&self) -> f64 {
        self.offset.get(tilo_ui_base::motion::frame_now())
    }

    #[must_use]
    pub fn ran(&self) -> usize {
        self.ran
    }

    #[must_use]
    pub fn content(&self) -> &dyn Widget {
        self.content.as_ref()
    }

    fn width(&self) -> f64 {
        self.content.get_rect().width().max(1.0)
    }

    /// `offset` kept to the sides that have an action, and to the row's width.
    fn bounded(&self, offset: f64) -> f64 {
        let width = self.width();
        let most = if self.leading.is_some() { width } else { 0.0 };
        let least = if self.trailing.is_some() { -width } else { 0.0 };
        offset.clamp(least, most)
    }

    fn side(&self, offset: f64) -> Option<&Side> {
        if offset > 0.0 {
            self.leading.as_ref()
        } else if offset < 0.0 {
            self.trailing.as_ref()
        } else {
            None
        }
    }

    /// Whether letting go at `offset` runs the action.
    fn past_threshold(&self, offset: f64) -> bool {
        offset.abs() >= self.width() * COMMIT_SHARE
    }

    fn settle(&mut self, velocity: f64, theme_motion: tilo_ui_base::tokens::EffectiveMotion) {
        let now = tilo_ui_base::motion::frame_now();
        let timing = Snap::SPEC.timing(Direction::Exit, theme_motion, MotionSource::Gesture);
        self.offset.release(0.0, velocity, timing, now);
    }

    fn release(&mut self, mut drag: Drag, cancelled: bool) {
        let now = tilo_ui_base::motion::frame_now();
        let offset = self.offset.get(now);
        let velocity = drag.samples.release(now).map_or(0.0, |(x, _)| x);
        let motion = tilo_ui_base::tokens::EffectiveMotion::default();
        let projected = Snap::rest_for(offset, velocity, motion);
        // A deliberate pullback cancels even after crossing the threshold.
        // Destructive commands always require the full distance under the finger.
        let reached = self.past_threshold(offset);
        let flick = (offset - drag.from).abs() >= 2.0 * SLOP
            && self.side(offset).is_some_and(|side| !side.destructive);
        if !cancelled
            && drag.dragged
            && drag.sideways == Some(true)
            && (reached || flick)
            && projected * offset.signum() >= self.width() * COMMIT_SHARE
        {
            let side = if offset > 0.0 {
                self.leading.as_mut()
            } else {
                self.trailing.as_mut()
            };
            if let Some(run) = side.and_then(|side| side.run.as_mut()) {
                run();
                self.ran = self.ran.saturating_add(1);
            }
        }
        // The motion is read with the theme's at the next draw; until then, the default.
        // Keep the rebound on this side of the row.
        let inward = (velocity * offset.signum()).clamp(-10.0 * offset.abs(), 0.0);
        self.settle(inward * offset.signum(), motion);
    }

    /// A finger's drag that reaches the row as the pointer: the left button goes down once the
    /// finger heads across, so the drag is sideways from the start.
    fn pointer(&mut self, event: &WindowEvent, ctx: &EventCtx<'_>) -> bool {
        use winit::event::{ElementState, MouseButton};
        let phase = match event {
            WindowEvent::CursorMoved { position, .. } if position.x < 0.0 || position.y < 0.0 => {
                return false;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = ctx.logical(position);
                TouchPhase::Moved
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.drag.is_some() => {
                if let Some(drag) = self.drag.as_mut() {
                    drag.sideways = Some(true);
                }
                return true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.touch => TouchPhase::Started,
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                // Touch emulation releases the pointer before forwarding both Ended
                // and Cancelled. Only the original contact knows which occurred.
                if let Some(drag) = self.drag.as_ref().filter(|drag| drag.id != POINTER) {
                    return drag.sideways == Some(true) && drag.dragged;
                }
                TouchPhase::Ended
            }
            _ => return false,
        };
        let started = phase == TouchPhase::Started;
        let handled = self.contact(POINTER, phase, self.pointer);
        if started && let Some(drag) = self.drag.as_mut() {
            drag.sideways = Some(true);
        }
        handled
    }

    fn touch(&mut self, event: &winit::event::Touch, ctx: &EventCtx<'_>) -> bool {
        let at = ctx.logical(event.location);
        self.contact(event.id, event.phase, at)
    }

    fn contact(&mut self, id: u64, phase: TouchPhase, at: Point) -> bool {
        let now = tilo_ui_base::motion::frame_now();
        match phase {
            TouchPhase::Started if self.drag.is_none() && self.content.get_rect().contains(at) => {
                let from = self.offset.get(now);
                self.offset.snap(from);
                self.drag = Some(Drag {
                    id,
                    start: at,
                    from,
                    sideways: None,
                    dragged: false,
                    last_x: at.x,
                    samples: KineticSampler::new(),
                });
                false
            }
            TouchPhase::Moved => {
                let Some(drag) = self.drag.as_mut().filter(|drag| follows(drag, id)) else {
                    return false;
                };
                let moved = at - drag.start;
                if moved.hypot() >= SLOP {
                    drag.dragged = true;
                    if drag.sideways.is_none() {
                        drag.sideways = Some(moved.x.abs() > moved.y.abs());
                    }
                }
                // Raw touch and the emulated pointer can report the same position.
                let dx = at.x - drag.last_x;
                if dx.abs() > f64::EPSILON {
                    drag.samples.record_drag(dx, 0.0, now);
                    drag.last_x = at.x;
                }
                match drag.sideways {
                    Some(true) => {
                        let want = drag.from + moved.x;
                        let offset = self.bounded(want);
                        self.offset.snap(offset);
                        true
                    }
                    Some(false) => {
                        let drag = self.drag.take();
                        if let Some(drag) = drag {
                            self.release(drag, true);
                        }
                        false
                    }
                    None => false,
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                let Some(drag) = self.drag.take_if(|drag| follows(drag, id)) else {
                    return false;
                };
                let sideways = drag.sideways == Some(true) && drag.dragged;
                self.release(drag, phase == TouchPhase::Cancelled);
                sideways
            }
            TouchPhase::Started => false,
        }
    }

    /// Draw what the row uncovers at `offset`: the action's ground, its glyph, and its label
    /// once letting go would run it.
    fn paint_uncovered(
        &self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
        offset: f64,
    ) {
        let Some(side) = self.side(offset) else {
            return;
        };
        let row = self.content.get_rect();
        let uncovered = if offset > 0.0 {
            Rect::new(row.x0, row.y0, row.x0 + offset, row.y1)
        } else {
            Rect::new(row.x1 + offset, row.y0, row.x1, row.y1)
        };
        let armed = self.past_threshold(offset);
        let (fill, ink) = uncovered_colors(theme, side.destructive, armed);
        scene.fill(Fill::NonZero, transform, fill, None, &uncovered);
        let inset = f64::from(theme.tokens.spacing.s4);
        let small = f64::from(theme.tokens.metrics.icon_sm);
        let large = f64::from(theme.tokens.metrics.icon_md);
        let progress = (offset.abs() / (self.width() * COMMIT_SHARE)).min(1.0);
        let icon = small + (large - small) * progress;
        if uncovered.width() < icon + 2.0 * inset {
            return;
        }
        // A tall row can keep the caption beneath the glyph even on a phone.
        let gap = f64::from(theme.tokens.spacing.s1);
        let style = theme.text(TextRole::Caption);
        let (w, h) = text.measure_style(&side.label, None, &style);
        let (w, h) = (f64::from(w), f64::from(h));
        if row.height() >= large + h + 3.0 * gap {
            let width = uncovered
                .width()
                .min((self.width() * COMMIT_SHARE).max(w + 2.0 * gap));
            let x = if offset > 0.0 {
                uncovered.x0 + width / 2.0
            } else {
                uncovered.x1 - width / 2.0
            };
            let y = uncovered.center().y - (h + gap) * progress / 2.0;
            side.icon.draw(
                scene,
                transform,
                Rect::from_center_size((x, y), (icon, icon)),
                ink,
            );
            if armed && width >= w + 2.0 * gap {
                text.draw_style(
                    scene,
                    &side.label,
                    ink,
                    transform.pre_translate(Vec2::new(x - w / 2.0, y + icon / 2.0 + gap)),
                    None,
                    &style,
                );
            }
            return;
        }
        let x = if offset > 0.0 {
            uncovered.x0 + inset
        } else {
            uncovered.x1 - inset - icon
        };
        let glyph = Rect::new(
            x,
            uncovered.center().y - icon / 2.0,
            x + icon,
            uncovered.center().y + icon / 2.0,
        );
        side.icon.draw(scene, transform, glyph, ink);
        if !armed {
            return;
        }
        let style = theme.text(TextRole::Label);
        let (w, h) = text.measure_style(&side.label, None, &style);
        let gap = f64::from(theme.tokens.spacing.s2);
        let spare = uncovered.width() - icon - 2.0 * inset - gap;
        if spare < f64::from(w) {
            return;
        }
        let label_x = if offset > 0.0 {
            glyph.x1 + gap
        } else {
            glyph.x0 - gap - f64::from(w)
        };
        text.draw_style(
            scene,
            &side.label,
            ink,
            transform.pre_translate(Vec2::new(
                label_x,
                uncovered.center().y - f64::from(h) / 2.0,
            )),
            None,
            &style,
        );
    }
}

impl Decorator for SwipeRow {
    type Inner = dyn Widget;

    fn inner(&self) -> &(dyn Widget + 'static) {
        self.content.as_ref()
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        self.content.as_mut()
    }

    fn name(&self) -> &'static str {
        "SwipeRow"
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) {
        if let WindowEvent::Touch(touch) = event
            && self.touch(touch, ctx)
        {
            *ctx.handled = true;
            return;
        }
        if self.pointer(event, ctx) {
            *ctx.handled = true;
            return;
        }
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.sideways == Some(true))
        {
            return;
        }
        self.content.handle_event(event, ctx);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        let now = tilo_ui_base::motion::frame_now();
        // Reduced motion lands a settle at once.
        if theme.motion().reduced() && self.drag.is_none() && self.offset.is_moving(now) {
            self.offset.snap(0.0);
        }
        let offset = self.offset.get(now);
        self.drawn = offset;
        if offset == 0.0 {
            self.content.draw_child(scene, transform, text, theme, &env);
            return;
        }
        let row = self.content.get_rect();
        scene.push_layer(
            Fill::NonZero,
            vello::peniko::BlendMode::default(),
            1.0,
            transform,
            &row,
        );
        self.paint_uncovered(scene, transform, text, theme, offset);
        let moved = transform.pre_translate(Vec2::new(offset, 0.0));
        scene.fill(
            Fill::NonZero,
            moved,
            theme.tokens.colors.surfaces.content,
            None,
            &row,
        );
        self.content.draw_child(scene, moved, text, theme, &env);
        scene.pop_layer();
    }

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.touch = environment.modality == tilo_ui_base::interaction::InputModality::Touch;
        self.content.set_interaction_environment(environment);
    }

    /// A finger heading across swipes the row; heading up or down it scrolls the list.
    fn touch_claim(&self, point: Point) -> tilo_ui_base::interaction::TouchClaim {
        let has_action = self.leading.is_some() || self.trailing.is_some();
        if has_action && self.content.get_rect().contains(point) {
            tilo_ui_base::interaction::TouchClaim::DragAcross
        } else {
            self.content.touch_claim(point)
        }
    }

    fn wants_pointer_capture(&self) -> bool {
        self.drag.is_some() || self.content.wants_pointer_capture()
    }

    fn needs_animation_frame(&self) -> bool {
        self.offset.is_moving(tilo_ui_base::motion::frame_now())
            || self.content.needs_animation_frame()
    }

    /// Rest what the frame drew.
    fn mark_drawn(&mut self) {
        self.drawn = self.offset.get(tilo_ui_base::motion::frame_now());
        self.content.mark_drawn();
    }

    fn needs_redraw(&self) -> bool {
        let offset = self.offset.get(tilo_ui_base::motion::frame_now());
        (offset - self.drawn).abs() > f64::EPSILON
            || (self.content.needs_redraw() || self.content.needs_animation_frame())
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        let offset = self.offset.get(tilo_ui_base::motion::frame_now());
        if (offset - self.drawn).abs() > f64::EPSILON {
            regions.push(self.content.get_rect());
        } else {
            self.content.collect_damage(regions);
        }
    }
}

/// The fill a swipe uncovers and the ink of its glyph and label: quiet until armed, then the
/// accent (the danger colour for a destructive command), with the ink made for a filled control
/// stepped out until the label reads at body-text contrast.
pub(crate) fn uncovered_colors(
    theme: &Theme,
    destructive: bool,
    armed: bool,
) -> (vello::peniko::Color, vello::peniko::Color) {
    let colors = &theme.tokens.colors;
    if !destructive && !armed {
        return (
            colors.lift_on(colors.surfaces.content, 1.0),
            theme.text_primary,
        );
    }
    let fill = if destructive {
        colors.semantic.danger
    } else {
        colors.intent.accent
    };
    let ink = colors.ink_on(
        fill,
        colors.intent.on_accent,
        tilo_ui_base::tokens::contrast::BODY_TEXT_MIN_CONTRAST,
    );
    (fill, ink)
}

#[cfg(test)]
#[path = "swipe_row_tests.rs"]
mod tests;
