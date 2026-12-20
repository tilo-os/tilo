//! [`HoverToolbar`] — controls shown over the trailing top corner of a row while it is
//! hovered or holds focus: a message's quick reactions and Reply.

use std::cell::Cell;
use std::rc::Rc;

use vello::kurbo::{Point, Rect};
use winit::event::WindowEvent;

use tilo_ui_base::{motion::Presence, motion::Transient};

use crate::widget::arrange::{Align, At, Layers, Row, Stack};
use crate::widget::context_menu_area::focus_within;
use tilo_ui_base::tokens::EffectiveMotion;
use tilo_ui_base::widget::{DrawChild, Tone};
use tilo_ui_base::{tokens::MotionSource, tokens::Rhythm};
use tilo_ui_base::{widget::Decorator, widget::Element, widget::EventCtx, widget::Widget};
use tilo_ui_controls::widget::{Button, ButtonRole};

/// Where a row's controls stand.
#[derive(Clone, Copy)]
enum Stands {
    /// Centred on the row's top edge at its trailing corner.
    Straddling,
    /// Inside the upper trailing corner of a card.
    Corner,
    /// Vertically centred inside the row's trailing edge, with no floating card.
    Trailing,
    /// In a band of their own this tall over the row, at its trailing end.
    Above(f64),
}

/// How the toolbar is shown, shared by the row that decides and the toolbar that draws.
#[derive(Default)]
struct Shown {
    /// Input belongs to the strip as soon as it opens, including the first
    /// animation frame when the painted opacity is still zero.
    active: Cell<bool>,
    openness: Cell<f64>,
    changed: Cell<bool>,
}

/// A row with controls shown over its trailing top corner while it is hovered or holds
/// focus.
#[tilo_ui_base::component::not_a_component(part, "shown by the `ui.HoverToolbar` attachment")]
pub struct HoverToolbar {
    layers: Layers,
    shown: Rc<Shown>,
    presence: Presence,
    painted: f64,
    motion: EffectiveMotion,
    hovered: bool,
    focused: bool,
    owner_reveals: bool,
    /// A coarse pointer cannot reveal a control before pressing it.
    /// Cards keep their corner tools visible. Rows still use focus and long press.
    touch: bool,
    /// Where its controls stand, which says what focus shows them.
    stands: Stands,
}

impl HoverToolbar {
    /// `row`, with `controls` shown over it on hover and focus.
    #[must_use]
    pub fn new(row: Element, controls: Vec<Element>) -> Self {
        Self::around(
            crate::widget::arrange::Part::new(row),
            controls,
            Stands::Straddling,
            None,
        )
    }

    pub(super) fn in_card(body: Element, controls: Vec<Element>) -> Self {
        Self::around(
            crate::widget::arrange::Part::new(body),
            controls,
            Stands::Corner,
            None,
        )
    }

    pub(super) fn set_card_revealed(&mut self, revealed: bool) {
        self.owner_reveals = revealed;
    }

    pub(super) fn card_tools(&mut self) -> Option<&mut dyn tilo_ui_base::component::PartViews> {
        let face = self
            .layers
            .child_mut(1)?
            .as_any_mut()?
            .downcast_mut::<ToolbarFace>()?;
        let row = face
            .bar
            .as_any_mut()?
            .downcast_mut::<crate::widget::arrange::Arranged<crate::widget::arrange::FlexLayout>>(
            )?;
        Some(row)
    }

    /// `row`, with `controls` shown vertically centred inside its trailing edge on hover and
    /// focus, with no floating card or straddling outside the row — suited to compact tree and
    /// list rows.
    #[must_use]
    pub fn inline_trailing(row: Element, controls: Vec<Element>) -> Self {
        Self::around(
            crate::widget::arrange::Part::new(row),
            controls,
            Stands::Trailing,
            None,
        )
    }

    /// `row` filling the room it is given under a band `band` logical pixels tall its controls
    /// are shown in — content at a size of its own, a place on a canvas — with
    /// `controls` at the band's trailing end, over the content's top edge rather than on it, on
    /// hover and focus: the band is kept whether they are shown or not, so showing them covers
    /// nothing of the content and moves nothing, and the pointer that went to them is still over
    /// what they belong to.
    #[must_use]
    pub fn above(row: Element, controls: Vec<Element>, band: f64) -> Self {
        let mut part = crate::widget::arrange::Part::new(row);
        part.fit = crate::widget::arrange::Fit::fill(1.0);
        Self::around(part, controls, Stands::Above(band), None)
    }

    /// [`Self::above`], with `caption` at the band's leading end at rest as well as on
    /// hover: what the content is, said quietly while its controls are away (a place on a canvas
    /// names what it shows). The band is as tall either way, so nothing moves when the controls
    /// come; a caption longer than a line wraps, and the band grows to say it in full.
    #[must_use]
    pub fn above_captioned(
        row: Element,
        controls: Vec<Element>,
        band: f64,
        caption: Element,
    ) -> Self {
        let mut part = crate::widget::arrange::Part::new(row);
        part.fit = crate::widget::arrange::Fit::fill(1.0);
        Self::around(part, controls, Stands::Above(band), Some(caption))
    }

    /// The row in `row`, with `controls` shown on hover and focus where `stands` says, and
    /// `caption` at rest in a band over it.
    fn around(
        row: crate::widget::arrange::Part,
        controls: Vec<Element>,
        stands: Stands,
        caption: Option<Element>,
    ) -> Self {
        let shown = Rc::new(Shown::default());
        let mut bar = Row::row().gap(Rhythm::Tight);
        let over_message = matches!(stands, Stands::Straddling);
        for mut control in controls {
            // The strip provides the shared edge. Preserve an explicit primary action,
            // the danger ink of removal, and each button's own focus and toggle feedback.
            if over_message
                && let Some(button) = control
                    .as_any_mut()
                    .and_then(|any| any.downcast_mut::<Button>())
                && button.glyph().is_some()
                && !button.shrinks_to_icon()
            {
                match button.role_of() {
                    ButtonRole::Secondary => button.set_role(ButtonRole::Plain),
                    ButtonRole::Destructive => {
                        button.set_role(ButtonRole::Plain);
                        button.set_tone(Tone::Danger);
                    }
                    _ => {}
                }
            }
            bar = bar.push(control);
        }
        // Compact inline trailing controls sit directly inside the row without a floating card;
        // straddling and above-band toolbars sit on a floating surface over content.
        let surface: Element = match stands {
            Stands::Trailing | Stands::Corner => Box::new(bar.align(Align::Center)),
            Stands::Straddling => Box::new(bar.padding(Rhythm::Tight)),
            Stands::Above(_) => Box::new(
                crate::widget::Surface::new(crate::widget::SurfaceLevel::Floating, Box::new(bar))
                    .padded(Rhythm::Tight),
            ),
        };
        let face = ToolbarFace {
            bar: surface,
            over_message,
            shadow: None,
            shown: Rc::clone(&shown),
        };
        let layers = match stands {
            // Over the row's top edge, half above it: a one-line message keeps its text clear.
            Stands::Straddling => Layers::layers().push_part(row).with_toolbar(Box::new(face)),
            Stands::Corner => Layers::layers()
                .push_part(row)
                .with_inset_toolbar(Box::new(face), At::TopTrailing),
            // Inside the row's trailing edge, vertically centred, never overflowing neighbours.
            Stands::Trailing => Layers::layers()
                .push_part(row)
                .with_inset_toolbar(Box::new(face), At::Trailing),
            // The band over the content, the controls at its trailing end, a tight step above
            // the content's edge.
            Stands::Above(height) => {
                // The band is as tall as it is told whatever the controls are, so the content
                // under it stands where its pin says; the controls sit at its trailing end, on
                // its foot. A caption longer than a line wraps, and the band grows down to hold
                // all of it: the caption is said in full, never cut short.
                let mut bar = Stack::row()
                    .fill_width()
                    .fill_height()
                    .gap(Rhythm::Related)
                    .distribute(crate::widget::arrange::Distribute::End)
                    .align(Align::End);
                // The caption takes the band's room up to the controls, at its leading end,
                // a tight step above the content's edge as the controls stand.
                let captioned = caption.is_some();
                if let Some(caption) = caption {
                    let mut said = crate::widget::arrange::Part::new(caption);
                    // The caption takes the band's room at its leading end, whole: what it
                    // says stands at the foot and the rest of the band takes the pointer, as
                    // a window's bar is taken by the whole bar. It stretches across the band
                    // although the row says how its parts stand there, because what it wraps
                    // places its own words.
                    said.fit = crate::widget::arrange::Fit::fill(1.0).align(Align::Stretch);
                    bar = bar.push_part(said);
                }
                let bar = bar.push(Box::new(face));
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "a band a few dozen pixels tall"
                )]
                let tall = tilo_ui_base::widget::Length::Dp(height as f32);
                let mut band = crate::widget::arrange::Part::new(Box::new(bar));
                let sizing = crate::widget::arrange::Sizing::hug().min(tall);
                band.fit = crate::widget::arrange::Fit::fill(1.0).height(if captioned {
                    sizing
                } else {
                    sizing.max(tall)
                });
                let column = Stack::stack()
                    .fill_width()
                    .fill_height()
                    .gap(Rhythm::None)
                    .push_part(band)
                    .push_part(row);
                let mut whole = crate::widget::arrange::Part::new(Box::new(column));
                whole.fit = crate::widget::arrange::Fit::fill(1.0);
                Layers::layers().push_part(whole)
            }
        };
        Self {
            layers,
            shown,
            presence: Presence::closed(),
            painted: 0.0,
            motion: EffectiveMotion::default(),
            hovered: false,
            focused: false,
            owner_reveals: false,
            touch: false,
            stands,
        }
    }

    /// Whether focus is where it shows the controls. Over a row (a message), focus anywhere in
    /// the row does, as hover does. Over content of its own in a band (a place on a canvas), only
    /// focus in the controls does: the content's own focus — a field, a list, a text being read —
    /// is the content's, and a handle shown for it would stand over a place at rest. The pointer
    /// shows them, and Tab reaches them, which shows them too.
    fn focus_shows(&self) -> bool {
        match self.stands {
            Stands::Corner => self.touch || self.owner_reveals || focus_within(&self.layers),
            Stands::Straddling | Stands::Trailing => focus_within(&self.layers),
            Stands::Above(_) => self
                .layers
                .children()
                .into_iter()
                .next()
                .and_then(|column| column.children().into_iter().next())
                .is_some_and(focus_within),
        }
    }

    /// Whether the toolbar is shown now (or on its way).
    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.presence.is_open()
    }

    /// The row under the toolbar.
    #[must_use]
    pub fn row(&self) -> Option<&dyn Widget> {
        self.layers.children().into_iter().next()
    }

    /// The row under the toolbar, mutably.
    pub fn row_mut(&mut self) -> Option<&mut (dyn Widget + 'static)> {
        self.layers.child_mut(0).map(std::ops::DerefMut::deref_mut)
    }

    /// Whether `point` hits a visible toolbar control or an interactive sub-control inside the
    /// wrapped row (so list reordering does not hijack clicks on the row's buttons/checkboxes).
    #[must_use]
    pub fn claims_pointer(&self, point: Point) -> bool {
        if self.shown.active.get()
            && self
                .layers
                .children()
                .into_iter()
                .nth(1)
                .is_some_and(|face| face.get_rect().contains(point))
        {
            return true;
        }
        self.row()
            .and_then(|widget| widget.as_any())
            .and_then(|any| any.downcast_ref::<crate::widget::ListRow>())
            .is_some_and(|row| row.claims_pointer(point))
    }

    fn follow(&mut self) {
        let want = self.hovered || self.focused;
        self.shown.active.set(want);
        let now = tilo_ui_base::motion::frame_now();
        if self.focused && self.presence.is_moving(now) {
            // Tab can arrive during the pointer reveal. Show the focused
            // control as promptly as if the mouse had never been there.
            self.presence.snap(true);
        } else if want != self.presence.is_open() {
            let source = if self.hovered {
                MotionSource::Pointer
            } else {
                MotionSource::Keyboard
            };
            let spec = if matches!(self.stands, Stands::Straddling) && !self.focused {
                Transient::READOUT
            } else {
                Transient::CONFIRMATION
            };
            if !want && matches!(self.stands, Stands::Straddling) {
                self.presence
                    .hide_hover(self.painted, spec, self.motion, now);
            } else {
                self.presence.show(want, spec, self.motion, source, now);
            }
        }
        let openness = self.presence.progress(now);
        if (openness - self.shown.openness.get()).abs() > f64::EPSILON {
            self.shown.openness.set(openness);
            self.shown.changed.set(true);
        }
    }
}

impl Decorator for HoverToolbar {
    type Inner = Layers;

    fn inner(&self) -> &Layers {
        &self.layers
    }

    fn inner_mut(&mut self) -> &mut Layers {
        &mut self.layers
    }

    fn name(&self) -> &'static str {
        "HoverToolbar"
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let at: Point = ctx.logical(position);
                // The upper half straddles the preceding row. Keep it reachable
                // after reveal without letting an invisible strip summon itself.
                let on_strip = matches!(self.stands, Stands::Straddling)
                    && self.is_shown()
                    && self
                        .layers
                        .child_mut(1)
                        .is_some_and(|face| face.get_rect().contains(at));
                self.hovered = !self.touch && (self.layers.get_rect().contains(at) || on_strip);
            }
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => self.hovered = false,
            WindowEvent::Touch(_) => {
                self.touch = true;
                self.hovered = false;
            }
            _ => {}
        }
        // Deliver the revealing move itself. A click can follow before
        // the compositor has presented even one frame of the fade.
        self.shown.active.set(self.hovered || self.focused);
        self.layers.handle_event(event, ctx);
        self.focused = self.focus_shows();
        self.follow();
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.focused = self.focus_shows();
        self.motion = theme.motion();
        self.follow();
        self.layers.draw_child(scene, transform, text, theme, &env);
        self.painted = self.shown.openness.get();
    }

    fn needs_animation_frame(&self) -> bool {
        // A slow frame can miss the end of the spring. The final frame
        // still has to clear the toolbar and its shadow.
        self.presence.is_moving(tilo_ui_base::motion::frame_now())
            || (self.painted - f64::from(self.presence.is_open())).abs() > f64::EPSILON
            || self.layers.needs_animation_frame()
    }

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        let corner = matches!(self.stands, Stands::Corner);
        let was_touch = self.touch;
        self.touch = if corner {
            !environment.supports_hover()
        } else {
            environment.modality == tilo_ui_base::interaction::InputModality::Touch
        };
        if self.touch {
            self.hovered = false;
        }
        self.layers.set_interaction_environment(environment);
        if corner && self.touch != was_touch {
            // The first tap can arrive before the host paints the new modality.
            self.focused = self.focus_shows();
            self.follow();
        }
    }
}

/// The toolbar as drawn: faded in and out with the row's hover, taking the pointer only while
/// shown.
struct ToolbarFace {
    bar: Element,
    over_message: bool,
    shadow: Option<tilo_ui_base::tokens::Shadow>,
    shown: Rc<Shown>,
}

impl ToolbarFace {
    fn visible(&self) -> bool {
        self.shown.openness.get() > 0.0
    }
}

impl Decorator for ToolbarFace {
    type Inner = dyn Widget;

    fn inner(&self) -> &(dyn Widget + 'static) {
        self.bar.as_ref()
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        self.bar.as_mut()
    }

    fn name(&self) -> &'static str {
        "HoverToolbarFace"
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) {
        let pointer = matches!(
            event,
            WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::Touch(_)
        );
        // A fading strip can overlap the next message. Deliver moves to
        // clear hover and finish captured gestures, but no fresh presses.
        let press = matches!(
            event,
            WindowEvent::MouseInput { .. } | WindowEvent::Touch(_)
        );
        if pointer
            && !self.shown.active.get()
            && (!self.visible() || press)
            && !self.bar.has_held_press()
            && self.bar.modal_capture().is_none()
        {
            return;
        }
        self.bar.handle_event(event, ctx);
    }

    fn paint_bounds(&self) -> Rect {
        let rect = self.bar.get_rect();
        let bounds = self.bar.paint_bounds();
        self.shadow
            .as_ref()
            .and_then(|shadow| tilo_ui_base::surface::shadow_bounds(rect, shadow))
            .map_or(bounds, |outer| bounds.union(outer))
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        let (scene, transform, text, theme, env) = ctx.parts();
        let openness = self.shown.openness.get();
        if openness <= 0.0 {
            return;
        }
        // Messages float just above the text. Keep the shadow in the same
        // opacity group as the icons so it never pops in on the last frame.
        if self.over_message {
            self.shadow = Some(theme.tokens.elevation.contact);
        }
        if openness < 1.0 {
            scene.push_layer(
                vello::peniko::Fill::NonZero,
                vello::peniko::BlendMode::default(),
                tilo_ui_base::motion::unit_opacity(openness),
                transform,
                &Decorator::paint_bounds(self),
            );
        }
        if let Some(shadow) = &self.shadow {
            let rect = self.bar.get_rect();
            let radius = f64::from(theme.tokens.radii.control + theme.tokens.spacing.rhythm.tight);
            tilo_ui_base::surface::shadow(scene, transform, rect, radius, shadow);
            tilo_ui_base::surface::panel(scene, transform, rect, radius, theme);
            let inner = theme.on_ground(tilo_ui_base::chrome::panel_ground(theme));
            self.bar.draw_child(scene, transform, text, &inner, &env);
        } else {
            self.bar.draw_child(scene, transform, text, theme, &env);
        }
        if openness < 1.0 {
            scene.pop_layer();
        }
    }

    fn needs_redraw(&self) -> bool {
        self.shown.changed.get()
            || (self.visible() && (self.bar.needs_redraw() || self.bar.needs_animation_frame()))
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        if self.shown.changed.get() {
            regions.push(Decorator::paint_bounds(self));
        } else if self.visible() {
            self.bar.collect_damage(regions);
        }
    }

    fn mark_drawn(&mut self) {
        self.shown.changed.set(false);
        self.bar.mark_drawn();
    }
}

#[cfg(test)]
#[path = "hover_toolbar_tests.rs"]
mod tests;
