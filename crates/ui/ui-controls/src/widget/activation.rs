//! Pointer, keyboard and accessibility activation shared by the content composites that are themselves
//! one pressable target (a list row, a media card, an interactive container).

use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, RoundedRect, Stroke};
use winit::event::{ElementState, MouseButton, WindowEvent};

use crate::pointer_replay::{HeldPress, PressAt, Release};
use tilo_ui_base::{
    widget::ActionEmitter, widget::ControlBindingKind, widget::ControlBindingMetadata,
};

/// Hover, press and focus of one pressable surface. Faces take this so an
/// immediate-mode caller and the retained widget paint the same states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interaction {
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub disabled: bool,
}

/// The keyboard focus ring around a pressable surface of `radius`: your
/// colour, 2 px, just outside the surface so it never covers its content.
/// Composites that own their focus (rows, cards) paint it themselves; a
/// painted surface with its own hit-testing calls this.
pub fn paint_focus_ring(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    radius: f64,
    theme: &tilo_ui_base::theme::Theme,
) {
    // Keyboard focus only: a click that focused the surface shows nothing.
    if !tilo_ui_base::focus_visible::shown() {
        return;
    }
    scene.stroke(
        &Stroke::new(2.0),
        transform,
        theme.border_focus,
        None,
        &RoundedRect::from_rect(rect.inflate(1.0, 1.0), radius + 1.0),
    );
}

/// Lay everything painted next under the disabled veil, over the shape the
/// control draws as its bounds: a disabled control is its rest face dimmed as
/// one group, at full-strength edges so it still reads where it stands. The
/// caller pops the layer once its face is painted.
pub fn paint_disabled(scene: &mut Scene, transform: Affine, bounds: &impl vello::kurbo::Shape) {
    scene.push_layer(
        vello::peniko::Fill::NonZero,
        vello::peniko::BlendMode::default(),
        tilo_ui_base::widget::DISABLED_ALPHA,
        transform,
        bounds,
    );
}

thread_local! {
    static PRESSES: std::cell::RefCell<Vec<Point>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The presses asked for since the last call, in order.
#[cfg(feature = "model")]
pub fn take_presses() -> Vec<Point> {
    PRESSES.with(|presses| std::mem::take(&mut *presses.borrow_mut()))
}

/// When a control acts on its press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Acts {
    /// A click: on a release over the target the press began on, so a person who slides off
    /// before letting go cancels it.
    #[default]
    OnRelease,
    /// A drag or a hold (a slider's knob, a key that repeats while held): on the press, and the
    /// press stays the control's wherever the pointer goes, out of the window too, until the
    /// release.
    WhileHeld,
}

/// What a pointer event did to a control's [`Targets`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act<T = ()> {
    /// The hover or the press moved: only the look changed.
    Look,
    /// A click's press landed on `T`; it acts on the release.
    Held(T),
    /// A press and its release both landed on `T`: the click acts now.
    Click(T),
    /// A drag or hold took `T`: it acts now, and follows the pointer.
    Grab(T),
    /// The drag or hold of `T` ended.
    LetGo(T),
}

/// The hover and the press over a control's targets: `T = ()` for a control that is one target,
/// an index or a name for a bar's items, a row of swatches or a trail of segments. A control that
/// keeps its hover and its press here has a pointer that leaves the window end both, as every
/// other such control does. It is plain data: a control a view builds again mid-gesture hands it
/// to its successor whole.
#[derive(Clone, Copy, Debug)]
pub struct Targets<T = ()> {
    acts: Acts,
    hovered: Option<T>,
    pressed: Option<T>,
    held: HeldPress<T>,
    cursor: Point,
    /// The pointer is over the window: after a leave there is no place to hover again.
    present: bool,
}

impl<T> Default for Targets<T> {
    fn default() -> Self {
        Self::new(Acts::OnRelease)
    }
}

impl<T> Targets<T> {
    pub fn new(acts: Acts) -> Self {
        Self {
            acts,
            hovered: None,
            pressed: None,
            held: HeldPress::default(),
            cursor: Point::ZERO,
            present: false,
        }
    }

    pub fn cursor(&self) -> Point {
        self.cursor
    }
}

impl<T: Copy + PartialEq> Targets<T> {
    pub fn hovered(&self) -> Option<T> {
        self.hovered
    }

    pub fn pressed(&self) -> Option<T> {
        self.pressed
    }

    fn at(&self, targets: &[(T, Rect)]) -> Option<(T, Rect)> {
        if !self.present {
            return None;
        }
        targets
            .iter()
            .copied()
            .find(|(_, rect)| rect.contains(self.cursor))
    }

    /// Follow `event` over `targets`, the first whose rect holds the pointer winning; `key` names
    /// the control across a rebuild ([`PressAt`]). A press it takes and a release that ends one
    /// are handled.
    pub fn handle(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
        key: &str,
        targets: &[(T, Rect)],
    ) -> Option<Act<T>> {
        let look = (self.hovered, self.pressed);
        let act = match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.hover_at(Some(ctx.logical(position)), targets);
                None
            }
            WindowEvent::CursorLeft { .. } => {
                self.hover_at(None, targets);
                if self.acts == Acts::OnRelease {
                    self.cancel();
                }
                None
            }
            // The window lost the keys with the pointer resting where it was: the hover and a
            // click's press end, and the next press there still lands.
            WindowEvent::Focused(false) => {
                self.hovered = None;
                if self.acts == Acts::OnRelease {
                    self.cancel();
                }
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => match self.at(targets) {
                Some((target, rect)) => {
                    *ctx.handled = true;
                    self.press(target, key, rect);
                    Some(match self.acts {
                        Acts::OnRelease => Act::Held(target),
                        Acts::WhileHeld => Act::Grab(target),
                    })
                }
                // A press elsewhere: the release of a click held here went to another control, so
                // that click is over. The press the person makes now is not this control's to end.
                None if self.acts == Acts::OnRelease => {
                    self.held.forget();
                    self.pressed = None;
                    None
                }
                None => None,
            },
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => match self.acts {
                Acts::WhileHeld => self.pressed.inspect(|_| *ctx.handled = true).map(|target| {
                    self.cancel();
                    Act::LetGo(target)
                }),
                Acts::OnRelease => {
                    let release = self.release(key, self.at(targets));
                    *ctx.handled |= release.ended();
                    match release {
                        Release::Click(target) => Some(Act::Click(target)),
                        _ => None,
                    }
                }
            },
            _ => None,
        };
        act.or_else(|| (look != (self.hovered, self.pressed)).then_some(Act::Look))
    }

    /// Hover again where the pointer rests over `targets` as they are now (after a relayout, a
    /// menu that closed); whether the hover changed.
    pub fn rehover(&mut self, targets: &[(T, Rect)]) -> bool {
        self.hover_at(self.present.then_some(self.cursor), targets)
    }

    /// The pointer is at `at` over `targets` (`None`: it left); whether the hover changed.
    pub fn hover_at(&mut self, at: Option<Point>, targets: &[(T, Rect)]) -> bool {
        self.present = at.is_some();
        self.cursor = at.unwrap_or(self.cursor);
        let hovered = at.and_then(|_| self.at(targets)).map(|(target, _)| target);
        std::mem::replace(&mut self.hovered, hovered) != hovered
    }

    pub fn press(&mut self, target: T, key: &str, rect: Rect) {
        self.held.press(PressAt { target, key, rect });
        self.pressed = Some(target);
    }

    /// A release over `over` (`None` when it is over none of the targets).
    pub fn release(&mut self, key: &str, over: Option<(T, Rect)>) -> Release<T> {
        self.pressed = None;
        self.held
            .release(over.map(|(target, rect)| PressAt { target, key, rect }))
    }

    /// The gesture ended without a release this control saw: forget the press.
    pub fn cancel(&mut self) {
        self.held.cancel();
        self.pressed = None;
    }
}

#[derive(Default)]
pub struct Activation {
    id: String,
    action: Option<ActionEmitter<()>>,
    on_activate: Option<Box<dyn FnMut()>>,
    /// The action a view's own event runs, which the window named although it binds no control of
    /// its own for it (the call gives the action arguments): the control is that action's place,
    /// and pressing it reports the event.
    names: Option<tilo_actions::ActionAddress>,
    pub state: Interaction,
    pointer: Targets,
    /// It opens or shows something (a view operation), which a double-click asks for once.
    opens: bool,
    /// A press leaves the keyboard where it is: the ground under a field, which is no control
    /// of its own, never takes the keys from the field a person types in.
    keeps_focus: bool,
}

std::thread_local! {
    /// The window whose document the pointer last clicked in, the control it clicked, when and
    /// where: a click on the same control again in the same window within the multi-click window
    /// at the same place is the rest of a double-click, never a second open. Kept apart from the
    /// control, which a view may build afresh between the two clicks; the window is its
    /// document's actor, so one card keyed `blue` in one window never counts a click in another
    /// window's card of that key as its own second click.
    static LAST_CLICK: std::cell::RefCell<
        Option<(automerge::ActorId, String, tilo_process_services::time::Instant, Point)>,
    > = const { std::cell::RefCell::new(None) };
}

impl Activation {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }

    /// The same activation, whose press leaves the keyboard where it is.
    #[must_use]
    pub fn keeping_focus(mut self) -> Self {
        self.keeps_focus = true;
        self
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn set_callback(&mut self, f: Box<dyn FnMut()>) {
        self.on_activate = Some(f);
        self.action = None;
        self.names = None;
        self.opens = false;
    }

    pub fn set_action(&mut self, binding: impl crate::Bind<()>) {
        self.action = Some(ActionEmitter::new(crate::Bind::bound(binding)));
        self.on_activate = None;
        self.names = None;
        self.opens = false;
    }

    /// A press that opens or shows something: a double-click asks for it once.
    pub fn set_open(&mut self, handler: Box<dyn FnMut()>) {
        self.set_callback(handler);
        self.opens = true;
    }

    pub fn set_event(&mut self, event: tilo_ui_base::component::Event) {
        self.set_item_event(event, false);
    }

    /// A view can use the same event to open an item or toggle it in selection
    /// mode. Only opening it should coalesce consecutive clicks.
    pub fn set_item_event(&mut self, event: tilo_ui_base::component::Event, selectable: bool) {
        match event {
            tilo_ui_base::component::Event::None => self.clear_event(),
            tilo_ui_base::component::Event::Action(binding) => self.set_action(binding),
            tilo_ui_base::component::Event::View(intent) => {
                let names = intent.names().cloned();
                self.set_callback(Box::new(intent.sender()));
                self.opens = !selectable;
                self.names = names;
            }
        }
    }

    pub fn clear_event(&mut self) {
        self.on_activate = None;
        self.action = None;
        self.names = None;
    }

    pub fn is_bound(&self) -> bool {
        self.action.is_some() || self.on_activate.is_some()
    }

    pub fn is_enabled(&self) -> bool {
        self.is_bound()
            && !self.state.disabled
            && self.action.as_ref().is_none_or(ActionEmitter::is_available)
    }

    pub fn cursor(&self) -> Point {
        self.pointer.cursor
    }

    /// Whether a pointer press on it is taken: an action the person may not run still takes it,
    /// and the dispatch says why it does not run ([`Self::click`]).
    pub fn takes_press(&self) -> bool {
        self.is_bound() && !self.state.disabled
    }

    /// The person's own click: it activates, or sends the press of an action they may not run
    /// here, to be refused with why ([`ActionEmitter::press`]).
    pub fn click(&mut self) -> bool {
        if self.is_enabled() {
            return self.activate();
        }
        if !self.takes_press() {
            return false;
        }
        if let Some(action) = &mut self.action
            && let Err(error) = action.press(())
        {
            tracing::warn!(%error, control = %self.id, "action-bound surface refused its arguments");
        }
        true
    }

    pub fn activate(&mut self) -> bool {
        if !self.is_enabled() {
            return false;
        }
        if let Some(action) = &mut self.action {
            if let Err(error) = action.emit(()) {
                tracing::warn!(%error, control = %self.id, "action-bound surface refused its arguments");
            }
            return true;
        }
        if let Some(callback) = &mut self.on_activate {
            callback();
            return true;
        }
        false
    }

    pub fn handle_pointer(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
        rect: Rect,
        exclude: &[Rect],
    ) -> bool {
        let before = self.state;
        let surface = [((), rect)];
        // The surface is hovered over its inner controls too, but a press there is theirs.
        let targets: &[((), Rect)] = match event {
            WindowEvent::MouseInput { .. } if !self.takes_press() => return false,
            WindowEvent::MouseInput { .. }
                if exclude.iter().any(|inner| inner.contains(self.cursor())) =>
            {
                &[]
            }
            _ => &surface,
        };
        match self.pointer.handle(event, ctx, &self.id, targets) {
            Some(Act::Held(())) if self.is_enabled() && !self.keeps_focus => {
                *ctx.focus_target = Some(ctx.node_id);
            }
            Some(Act::Click(())) if !self.repeats_last_click(ctx.state.doc().get_actor()) => {
                self.click();
            }
            _ => {}
        }
        self.state.hovered = self.pointer.hovered.is_some();
        self.state.pressed = self.pointer.pressed.is_some();
        before != self.state
    }

    /// Note a pointer click in the window whose document is `window`, and whether it only repeats
    /// the one before: a double-click on something that opens (a file in a list, a contact) opens
    /// it once, as a person who double-clicks by habit means. A control that changes something
    /// counts every click.
    fn repeats_last_click(&self, window: &automerge::ActorId) -> bool {
        let now = tilo_process_services::time::now();
        LAST_CLICK.with_borrow_mut(|last| {
            let repeats = self.opens
                && last.as_ref().is_some_and(|(in_window, id, at, place)| {
                    in_window == window
                        && *id == self.id
                        && now.duration_since(*at) < tilo_ui_base::gesture::multi_click_interval()
                        && place.distance(self.cursor()) < tilo_ui_base::gesture::MULTI_CLICK_DIST
                });
            *last = self
                .opens
                .then(|| (window.clone(), self.id.clone(), now, self.cursor()));
            repeats
        })
    }

    pub fn cancel_press(&mut self) {
        self.pointer.cancel();
        self.state.pressed = false;
    }

    pub fn attach(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
        if let Some(action) = &mut self.action {
            let _ = action.attach(domain, attachment);
        }
    }

    pub fn take_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        self.action.as_mut().and_then(ActionEmitter::take)
    }

    pub fn bindings(&self) -> Vec<ControlBindingMetadata> {
        if let Some(action) = &self.action {
            return vec![action.metadata(self.id.clone())];
        }
        self.names
            .clone()
            .map(|address| {
                vec![ControlBindingMetadata {
                    control_id: self.id.clone(),
                    kind: ControlBindingKind::Action(address),
                }]
            })
            .unwrap_or_default()
    }

    pub fn refresh_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) -> bool {
        let Some(action) = &mut self.action else {
            return false;
        };
        let before = action.is_available();
        action.refresh_availability(allowed);
        before != action.is_available()
    }
}

/// Implement [`ActionControls`](tilo_ui_base::widget::controls::ActionControls) for
/// a widget whose own press is an [`Activation`] at `self.$field` and whose
/// children (if any) are reached through the default walks.
#[doc(hidden)]
#[macro_export]
macro_rules! __activation_controls {
    ($ty:ty, $($field:tt).+) => {
        impl tilo_ui_base::widget::controls::ActionControls for $ty {
            fn attach_controls(
                &mut self,
                domain: &tilo_ui_base::ControlDomain,
                attachment: tilo_ui_base::control_domain::DomainAttachment,
            ) {
                self.$($field).+.attach(domain, attachment);
                for child in tilo_ui_base::widget::Widget::children_mut(self) {
                    tilo_ui_base::widget::controls::attach_controls(child, domain, attachment);
                }
            }
            fn take_control_invocation(&mut self) -> Option<tilo_ui_base::tilo_actions::ControlInvocation> {
                self.$($field).+.take_invocation().or_else(|| {
                    tilo_ui_base::widget::Widget::children_mut(self)
                        .into_iter()
                        .find_map(tilo_ui_base::widget::controls::take_control_invocation)
                })
            }
            fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
                let mut bindings = self.$($field).+.bindings();
                for child in tilo_ui_base::widget::Widget::children(self) {
                    bindings.extend(tilo_ui_base::widget::controls::control_action_bindings(child));
                }
                bindings
            }
            fn refresh_control_action_availability(
                &mut self,
                allowed: &std::collections::HashSet<tilo_ui_base::tilo_actions::ActionAddress>,
            ) {
                self.$($field).+.refresh_availability(allowed);
                for child in tilo_ui_base::widget::Widget::children_mut(self) {
                    tilo_ui_base::widget::controls::refresh_control_action_availability(child, allowed);
                }
            }
        }
    };
}
pub use crate::__activation_controls as activation_controls;
