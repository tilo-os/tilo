//! Action-bound controls: the capability a widget provides when it owns an
//! [`ActionEmitter`](super::ActionEmitter) (a button, a checkbox, a custom painted control), and the
//! walks the host uses to reach every control in a retained tree.

use std::collections::HashSet;

use super::capability::{capability, capability_mut};
use super::{
    ControlBindingKind, ControlBindingMetadata, ResourceOperationStart, Widget,
    semantic_action_bindings_into,
};

/// How the host answered a control's invocation: started (done at once with its output, or accepted
/// to finish later), or refused.
pub type ControlResult = Result<ResourceOperationStart, tilo_actions::ApiError>;

/// Who asked for a queued invocation on this device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    /// A person's gesture: a press, a key, a pick from a menu.
    #[default]
    Person,
    /// The app on its own, for nobody's gesture: a read receipt, keeping a record in step with what is
    /// shown.
    App,
}

impl Origin {
    /// Whether a person asked for it, so a refusal is said over the window.
    #[must_use]
    pub fn is_persons(self) -> bool {
        matches!(self, Self::Person)
    }
}

/// A key the person pressed on the control holding the keyboard. Enter and Space activate it, as
/// a click would, and what they run can differ between the two (Space checks a row's box, Enter
/// opens the row); another key runs what the control itself does with it (an arrow on a strip
/// chooses the segment it moves to), and nothing where it does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationKey {
    Enter,
    Space,
    /// Any other named key: an arrow, Home, End.
    Named(winit::keyboard::NamedKey),
}

impl ActivationKey {
    /// The key `key`, where it is a named one; a typed character activates nothing.
    #[must_use]
    pub fn of(key: &winit::keyboard::Key) -> Option<Self> {
        match key {
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter) => Some(Self::Enter),
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::Space) => Some(Self::Space),
            winit::keyboard::Key::Named(named) => Some(Self::Named(*named)),
            _ => None,
        }
    }

    /// Whether it is Enter or Space, which activate a control as a click would.
    #[must_use]
    pub fn activates(self) -> bool {
        matches!(self, Self::Enter | Self::Space)
    }
}

/// Say, while the host drains it, who asked for the invocation a queue is handing over (see
/// [`Origin`]).
pub fn note_drained_origin(origin: Origin) {
    crate::widget::input_provenance::note_drained_origin(origin);
}

/// A control intent and the effect invocation it continues, when an effect's handler or completion
/// queued it.
pub type AttributedControlInvocation = (
    tilo_action_types::ControlInvocation,
    Option<tilo_action_types::InvocationId>,
);

pub trait ActionControls: Widget {
    /// Bind retained producers before their first callback.
    fn attach_controls(
        &mut self,
        domain: &crate::ControlDomain,
        attachment: crate::control_domain::DomainAttachment,
    ) {
        for child in self.children_mut() {
            attach_controls(child, domain, attachment);
        }
    }

    /// Drain one queued action-bound control intent from this subtree.
    fn take_control_invocation(&mut self) -> Option<tilo_action_types::ControlInvocation> {
        self.children_mut()
            .into_iter()
            .find_map(take_control_invocation)
    }

    /// [`Self::take_control_invocation`], with the effect invocation the intent continues when an
    /// effect's handler or completion queued it: the host applies it for that invocation's invoker.
    fn take_attributed_control_invocation(&mut self) -> Option<AttributedControlInvocation> {
        self.take_control_invocation()
            .map(|invocation| (invocation, None))
    }

    /// Report the admission result of one queued local control invocation.
    fn on_control_invocation_result(
        &mut self,
        address: &tilo_action_types::ActionAddress,
        result: &ControlResult,
    ) {
        result_to_children(self, address, result);
    }

    /// The actions a press at `point` in this widget reaches, where the widget draws controls
    /// that are no widgets of their own (a menu's rows): `None` where it draws none there, which
    /// leaves it to the bindings the widget is bound to ([`bound_actions_at`]); none for a
    /// control there that runs no action of its own.
    fn action_addresses_at(
        &self,
        _point: crate::kurbo::Point,
    ) -> Option<Vec<tilo_action_types::ActionAddress>> {
        None
    }

    /// Whether a press at `point` fires the event `event` the widget's component declares (a
    /// choice of a dropdown's open list fires its `change`): the action that event is bound to is
    /// reached with it, wherever the widget draws what fires it, and the actions of its other
    /// events are not.
    fn fires_event_at(&self, _event: &str, _point: crate::kurbo::Point) -> bool {
        false
    }

    /// The action bindings of what this widget holds, which answer for themselves in their own
    /// places (its children, the widget it decorates) or nowhere while they are not drawn (a menu
    /// it keeps shut): none of them is this widget's own, which a press on it reaches
    /// ([`bound_actions_at`]).
    fn held_action_bindings(&self) -> Vec<ControlBindingMetadata> {
        held_action_bindings(self)
    }

    /// The actions `key` runs when it activates this widget, where the widget keeps several
    /// targets of its own under the keyboard (a toolbar's commands, a list's rows): those of the
    /// one that holds it, for that key. `None` leaves it to what the widget binds itself
    /// ([`focused_action_addresses`]).
    fn focused_action_addresses(
        &self,
        _key: ActivationKey,
    ) -> Option<Vec<tilo_action_types::ActionAddress>> {
        None
    }

    /// Whether `key` activating this widget fires the event `event` its component declares (Enter
    /// on a list's row fires its `activate`, on an open dropdown its `change`): the action that
    /// event is bound to is reached with the key, and those of its other events are not.
    fn fires_event_on_activation(&self, _event: &str, _key: ActivationKey) -> bool {
        false
    }

    /// Inventory action-native and explicitly legacy controls.
    fn control_action_bindings(&self) -> Vec<ControlBindingMetadata> {
        default_bindings(self)
    }

    /// Action-emitter bindings in the same order and exposure as the full inventory.
    fn action_control_bindings(&self) -> Vec<ControlBindingMetadata> {
        self.control_action_bindings()
            .into_iter()
            .filter(|binding| matches!(binding.kind, ControlBindingKind::Action(_)))
            .collect()
    }

    /// Whether this exposed subtree contains controls consuming action availability.
    fn has_action_control_bindings(&self) -> bool {
        self.control_action_bindings()
            .iter()
            .any(|binding| matches!(binding.kind, ControlBindingKind::Action(_)))
    }

    /// Push the fresh local permission-filtered action surface into every retained control: refresh
    /// this widget's own emitter, then its children.
    fn refresh_control_action_availability(
        &mut self,
        allowed: &HashSet<tilo_action_types::ActionAddress>,
    ) {
        for child in self.children_mut() {
            refresh_control_action_availability(child, allowed);
        }
    }

    /// Local control intent queued behind asynchronous startup preparation.
    fn has_pending_control_invocation(&self) -> bool {
        self.children()
            .into_iter()
            .any(has_pending_control_invocation)
    }

    /// [`Self::has_pending_control_invocation`], counting only intents a press of the person's
    /// made: what the input typed after that press waits for, never a call the window queued for
    /// itself.
    fn has_pending_pressed_control_invocation(&self) -> bool {
        self.children()
            .into_iter()
            .any(has_pending_pressed_control_invocation)
    }
}

/// The ownership, drain and availability [`ActionControls`](crate::widget::controls::ActionControls)
/// methods of a widget whose only producer is its optional `self.action` emitter.
#[macro_export]
macro_rules! optional_emitter_controls {
    () => {
        $crate::optional_emitter_controls!(ownership);
        fn refresh_control_action_availability(
            &mut self,
            allowed: &std::collections::HashSet<$crate::tilo_action_types::ActionAddress>,
        ) {
            if let Some(action) = &mut self.action {
                action.refresh_availability(allowed);
            }
        }
    };
    (ownership) => {
        fn attach_controls(
            &mut self,
            domain: &$crate::ControlDomain,
            attachment: $crate::control_domain::DomainAttachment,
        ) {
            if let Some(action) = &mut self.action {
                let _ = action.attach(domain, attachment);
            }
        }
        fn take_control_invocation(
            &mut self,
        ) -> Option<$crate::tilo_action_types::ControlInvocation> {
            self.action
                .as_mut()
                .and_then($crate::widget::ActionEmitter::take)
        }
    };
}
pub use crate::optional_emitter_controls;

/// A value control's binding: its action, else the collaborative document key it writes, else its
/// semantic action.
pub fn value_control_bindings<I>(
    control_id: &str,
    action: Option<&super::ActionEmitter<I>>,
    document_key: Option<&str>,
) -> Vec<ControlBindingMetadata> {
    if let Some(action) = action {
        return vec![action.metadata(control_id)];
    }
    let kind = if let Some(key) = document_key {
        ControlBindingKind::CollaborativeDocument(key.to_owned())
    } else {
        ControlBindingKind::SemanticAction(control_id.to_owned())
    };
    vec![ControlBindingMetadata {
        control_id: control_id.to_owned(),
        kind,
    }]
}

pub fn default_bindings(widget: &(impl Widget + ?Sized)) -> Vec<ControlBindingMetadata> {
    // Read a widget's kept rows where it keeps them, not a copy of each.
    let mut bindings = Vec::new();
    if let Some(shared) = widget.accessibility_shared() {
        semantic_action_bindings_into(&shared.node, &mut bindings);
        for child in &shared.children {
            semantic_action_bindings_into(child, &mut bindings);
        }
    } else if let Some(node) = widget.accessibility() {
        semantic_action_bindings_into(&node, &mut bindings);
    }
    // The widget a decorator wraps is no child of it: the walk meets it in the
    // decorator's place. A surface whose root widget is one of those — a
    // terminal, whose prompt line is bound to the session's `run` — binds its
    // controls there, and asking only its children would never reach them.
    // That widget keeps its own inventory, which answers for its whole subtree
    // ([`ActionControls`] stops the walk the same way wherever it is met), and
    // the children below a decorator are that subtree's: they are already in
    // the answer, so walking them again would count every control twice.
    if let Some(decorated) = decorated_bindings(widget) {
        bindings.extend(decorated);
        return bindings;
    }
    widget.for_each_child(&mut |child| bindings.extend(control_action_bindings(child)));
    bindings
}

/// What the widget a decorator wraps binds, for a decorator that stands for one: a decorator's
/// inner widget is no child of it, and a decorator that keeps its inner widget out of the tree
/// answers no [`Decorated`](crate::widget::Decorated).
fn decorated_bindings(widget: &(impl Widget + ?Sized)) -> Option<Vec<ControlBindingMetadata>> {
    decorated_controls(widget).map(ActionControls::control_action_bindings)
}

/// The controls of the widget `widget` decorates, however many decorators deep: no child of it,
/// but met in its place.
fn decorated_controls(widget: &(impl Widget + ?Sized)) -> Option<&dyn ActionControls> {
    controls_in_place(capability::<dyn crate::widget::Decorated>(widget)?.decorated())
}

fn result_to_children(
    widget: &mut (impl Widget + ?Sized),
    address: &tilo_action_types::ActionAddress,
    result: &ControlResult,
) {
    for child in widget.children_mut() {
        if !crate::widget::component_walk::has_separate_document_owner(child) {
            on_control_invocation_result(child, address, result);
        }
    }
}

/// Bind every retained control producer under `widget`.
pub fn attach_controls(
    widget: &mut dyn Widget,
    domain: &crate::ControlDomain,
    attachment: crate::control_domain::DomainAttachment,
) {
    if let Some(controls) = capability_mut::<dyn ActionControls>(&mut *widget) {
        controls.attach_controls(domain, attachment);
        return;
    }
    for child in widget.children_mut() {
        attach_controls(child, domain, attachment);
    }
}

/// Drain one queued control intent from `widget`'s subtree.
pub fn take_control_invocation(
    widget: &mut dyn Widget,
) -> Option<tilo_action_types::ControlInvocation> {
    if let Some(controls) = capability_mut::<dyn ActionControls>(&mut *widget) {
        return controls.take_control_invocation();
    }
    widget
        .children_mut()
        .into_iter()
        .find_map(take_control_invocation)
}

/// [`take_control_invocation`], with the effect invocation the intent continues
/// ([`ActionControls::take_attributed_control_invocation`]).
pub fn take_attributed_control_invocation(
    widget: &mut dyn Widget,
) -> Option<AttributedControlInvocation> {
    if let Some(controls) = capability_mut::<dyn ActionControls>(&mut *widget) {
        return controls.take_attributed_control_invocation();
    }
    widget
        .children_mut()
        .into_iter()
        .find_map(take_attributed_control_invocation)
}

thread_local! {
    static RESULT_FOR: std::cell::Cell<Option<tilo_action_types::InvocationId>> =
        const { std::cell::Cell::new(None) };
}

/// The operation the result being reported continues, while a host reports one: the invocation of
/// the effect that submitted the edit, which waits for it to land.
#[must_use]
pub fn result_on_behalf_of() -> Option<tilo_action_types::InvocationId> {
    RESULT_FOR.with(std::cell::Cell::get)
}

/// [`on_control_invocation_result`] for a submission that continues the operation `on_behalf_of`,
/// which [`result_on_behalf_of`] names meanwhile.
pub fn on_control_invocation_result_for(
    widget: &mut dyn Widget,
    address: &tilo_action_types::ActionAddress,
    result: &ControlResult,
    on_behalf_of: Option<tilo_action_types::InvocationId>,
) {
    struct Restore(Option<tilo_action_types::InvocationId>);
    impl Drop for Restore {
        fn drop(&mut self) {
            RESULT_FOR.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(RESULT_FOR.with(|cell| cell.replace(on_behalf_of)));
    on_control_invocation_result(widget, address, result);
}

/// Report a control invocation's admission result through `widget`'s subtree.
pub fn on_control_invocation_result(
    widget: &mut dyn Widget,
    address: &tilo_action_types::ActionAddress,
    result: &ControlResult,
) {
    if let Some(controls) = capability_mut::<dyn ActionControls>(&mut *widget) {
        controls.on_control_invocation_result(address, result);
        return;
    }
    result_to_children(widget, address, result);
}

/// The action-emitter portion of the current exposed inventory.
pub fn action_control_bindings(widget: &dyn Widget) -> Vec<ControlBindingMetadata> {
    if let Some(controls) = capability::<dyn ActionControls>(widget) {
        return controls.action_control_bindings();
    }
    children_action_control_bindings(widget)
}

/// The actions `widget`'s action-emitter bindings invoke: what a press that reaches it may run as
/// the person's ([`crate::press::reached`]).
pub fn action_addresses(widget: &dyn Widget) -> Vec<tilo_action_types::ActionAddress> {
    bound_addresses(action_control_bindings(widget))
}

/// The actions `bindings` invoke, in their order: what a press that reaches those bindings may
/// run as the person's.
pub fn bound_addresses(
    bindings: impl IntoIterator<Item = ControlBindingMetadata>,
) -> Vec<tilo_action_types::ActionAddress> {
    bindings
        .into_iter()
        .filter_map(|binding| match binding.kind {
            ControlBindingKind::Action(address) => Some(address),
            _ => None,
        })
        .collect()
}

/// The actions of the topmost control at `point` in `root`'s tree: the control a pointer pressed
/// there reaches, `None` where none is. A control is what a widget binds itself, never what it
/// gathers from the widgets it holds (a column's, a list's): a press on a container's blank space
/// or on a label reaches nothing, and one on a row's title none of the buttons beside it. A widget
/// that draws several controls of its own answers which one stands at `point`
/// ([`ActionControls::action_addresses_at`]). `Some` with none is a control there that runs no
/// action of its own (a menu's button): it hides what is drawn under it, in this tree and in the
/// presentations of the window drawn before it. An open modal (a menu, a dialog) takes the
/// window's input as its [`Widget::modal_capture`] says: a press reaches only what it holds, and
/// a press outside it reaches nothing. Elsewhere a child stands over its parent and what is drawn
/// later over what is drawn before it: a label inside a button reaches the button holding it.
pub fn bound_actions_at(
    root: &dyn Widget,
    point: crate::kurbo::Point,
) -> Option<Vec<tilo_action_types::ActionAddress>> {
    fn over(
        widget: &dyn Widget,
        point: crate::kurbo::Point,
        found: &mut Option<Vec<tilo_action_types::ActionAddress>>,
    ) {
        // A widget that draws its own controls says which one stands at `point`, wherever it
        // draws them (a menu's nested menu stands beside it). A control it names there is drawn
        // over its children (an open menu over the rows it was opened on): the press is that
        // control's, never a child's under it. One that runs nothing of its own there (a menu's
        // button, a choice its app answers) stands over what holds it all the same: the press
        // reaches none of the actions of the parts around it.
        if let Some(actions) =
            controls_in_place(widget).and_then(|controls| controls.action_addresses_at(point))
        {
            let named = !actions.is_empty();
            *found = Some(actions);
            if named {
                return;
            }
        } else if widget.get_rect().contains(point) {
            let actions = own_action_addresses(widget, None);
            if !actions.is_empty() {
                *found = Some(actions);
            }
        }
        // A child placed over its content may stand outside its parent's rect.
        for child in widget.children() {
            over(child, point, found);
        }
    }
    let mut at = root;
    if at.modal_capture().is_some() {
        // Down to the widget that is the open modal: the child holding it, until none does.
        while let Some(holder) = at
            .children()
            .into_iter()
            .find(|child| child.modal_capture().is_some())
        {
            at = holder;
        }
    }
    let mut found = None;
    over(at, point, &mut found);
    found
}

/// The controls `widget` stands for: its own, or those of the widget it decorates, however
/// many decorators deep (a described component's host around the control it built).
fn controls_in_place(widget: &dyn Widget) -> Option<&dyn ActionControls> {
    if let Some(controls) = capability::<dyn ActionControls>(widget) {
        return Some(controls);
    }
    controls_in_place(capability::<dyn crate::widget::Decorated>(widget)?.decorated())
}

/// The actions `widget` itself is bound to, and those the widget it decorates is: its bindings less
/// those of what it holds ([`ActionControls::held_action_bindings`]), which the hit test meets in their own
/// places. A container that gathers its children's bindings into its own binds none itself.
/// With `key`, those that key runs while the widget holds the keyboard.
fn own_action_addresses(
    widget: &dyn Widget,
    key: Option<ActivationKey>,
) -> Vec<tilo_action_types::ActionAddress> {
    let mut own = Vec::new();
    if let Some(controls) = capability::<dyn ActionControls>(widget) {
        // A widget that keeps several of its own targets under the keyboard says which one
        // holds it, for itself and what it decorates.
        if let Some(actions) = key.and_then(|key| controls.focused_action_addresses(key)) {
            return actions;
        }
        // Another key runs nothing the widget binds, unless the widget says it does.
        let mut held = if key.is_some_and(|key| !key.activates()) {
            controls.action_control_bindings()
        } else {
            controls.held_action_bindings()
        };
        for binding in controls.action_control_bindings() {
            if let Some(at) = held.iter().position(|theirs| *theirs == binding) {
                held.swap_remove(at);
            } else if let ControlBindingKind::Action(address) = binding.kind {
                own.push(address);
            }
        }
    }
    // A decorator stands in its widget's place: what that widget binds itself is a press here
    // too, however many decorators deep (a described component's host around a button).
    if let Some(decorated) = capability::<dyn crate::widget::Decorated>(widget) {
        for address in own_action_addresses(decorated.decorated(), key) {
            if !own.contains(&address) {
                own.push(address);
            }
        }
    }
    own
}

/// The actions `key` runs when it activates `widget` while it has the keyboard: those of the part
/// of it that holds the keyboard ([`ActionControls::focused_action_addresses`]), else what the
/// widget binds itself, never what it gathers from the widgets it holds.
#[must_use]
pub fn focused_action_addresses(
    widget: &dyn Widget,
    key: ActivationKey,
) -> Vec<tilo_action_types::ActionAddress> {
    own_action_addresses(widget, Some(key))
}

/// What `key` runs on the part of `widget` the keyboard is on, where the controls it stands for
/// keep several targets under the keyboard ([`ActionControls::focused_action_addresses`]); `None`
/// for a widget that is one control.
#[must_use]
pub fn keyed_action_addresses(
    widget: &dyn Widget,
    key: ActivationKey,
) -> Option<Vec<tilo_action_types::ActionAddress>> {
    controls_in_place(widget)?.focused_action_addresses(key)
}

/// Whether `key` activating `widget` fires its component's event `event`
/// ([`ActionControls::fires_event_on_activation`]), asked of the controls it stands for.
#[must_use]
pub fn fires_event_on_activation(widget: &dyn Widget, event: &str, key: ActivationKey) -> bool {
    controls_in_place(widget).is_some_and(|controls| controls.fires_event_on_activation(event, key))
}

/// The action bindings of the widget `widget` decorates and of its children: what it holds, which
/// answer for themselves in their own places ([`ActionControls::held_action_bindings`]).
pub fn held_action_bindings(widget: &(impl Widget + ?Sized)) -> Vec<ControlBindingMetadata> {
    let mut held = decorated_controls(widget)
        .map(ActionControls::action_control_bindings)
        .unwrap_or_default();
    widget.for_each_child(&mut |child| held.extend(action_control_bindings(child)));
    held
}

/// The action-emitter bindings of `widget`'s exposed children, and of the widget a decorator wraps
/// — no child of it, but met in its place.
pub fn children_action_control_bindings(widget: &dyn Widget) -> Vec<ControlBindingMetadata> {
    if let Some(controls) = decorated_controls(widget) {
        return controls.action_control_bindings();
    }
    let mut bindings = Vec::new();
    widget.for_each_child(&mut |child| bindings.extend(action_control_bindings(child)));
    bindings
}

/// The control inventory of `widget`'s subtree.
pub fn control_action_bindings(widget: &dyn Widget) -> Vec<ControlBindingMetadata> {
    if let Some(controls) = capability::<dyn ActionControls>(widget) {
        return controls.control_action_bindings();
    }
    default_bindings(widget)
}

/// Whether `widget`'s subtree contains controls consuming action availability.
pub fn has_action_control_bindings(widget: &dyn Widget) -> bool {
    if let Some(controls) = capability::<dyn ActionControls>(widget) {
        return controls.has_action_control_bindings();
    }
    children_have_action_control_bindings(widget)
}

/// Whether any of `widget`'s exposed children contain controls consuming action availability; the
/// counterpart of [`children_action_control_bindings`].
pub fn children_have_action_control_bindings(widget: &dyn Widget) -> bool {
    if decorated_controls(widget).is_some_and(ActionControls::has_action_control_bindings) {
        return true;
    }
    let mut found = false;
    widget.for_each_child(&mut |child| {
        if !found {
            found = has_action_control_bindings(child);
        }
    });
    found
}

/// Push the permission-filtered action surface into every control under `widget`.
#[allow(
    clippy::implicit_hasher,
    reason = "the host publishes its action surface as one std HashSet"
)]
pub fn refresh_control_action_availability(
    widget: &mut dyn Widget,
    allowed: &HashSet<tilo_action_types::ActionAddress>,
) {
    if let Some(controls) = capability_mut::<dyn ActionControls>(&mut *widget) {
        controls.refresh_control_action_availability(allowed);
        return;
    }
    for child in widget.children_mut() {
        refresh_control_action_availability(child, allowed);
    }
}

/// Whether a control intent under `widget` waits on startup preparation.
pub fn has_pending_control_invocation(widget: &dyn Widget) -> bool {
    if let Some(controls) = capability::<dyn ActionControls>(widget) {
        return controls.has_pending_control_invocation();
    }
    widget
        .children()
        .into_iter()
        .any(has_pending_control_invocation)
}

/// Whether a control intent the person's press made waits under `widget`: what the input typed
/// after that press follows, where [`has_pending_control_invocation`] counts the window's own
/// queued calls too.
pub fn has_pending_pressed_control_invocation(widget: &dyn Widget) -> bool {
    if let Some(controls) = capability::<dyn ActionControls>(widget) {
        return controls.has_pending_pressed_control_invocation();
    }
    widget
        .children()
        .into_iter()
        .any(has_pending_pressed_control_invocation)
}

/// A control whose press has nothing to run — no bound action and no handler of its own — says
/// so, with the control it is, the words it answers to and the place it stands: a window whose
/// app has not published its actions yet may hold the press and deliver it when they land, and
/// one that cannot answers it at the control, as it refuses an assistive technology's activation
/// of one, rather than taking the press and doing nothing with it. A widget that would otherwise
/// swallow the press calls this from the gesture that answered it.
pub fn note_unanswered_press(control: &str, event: &str, words: &str, rect: crate::kurbo::Rect) {
    UNANSWERED_PRESS.with(|note| {
        *note.borrow_mut() = Some((control.to_owned(), event.to_owned(), words.to_owned(), rect));
    });
}

/// What a control this window answered nothing to says, taken: the control, the event it made,
/// the words it answers to and where it stands, or `None` when every press the input ran answered
/// something.
#[must_use]
pub fn take_unanswered_press() -> Option<(String, String, String, crate::kurbo::Rect)> {
    UNANSWERED_PRESS.with(|note| note.borrow_mut().take())
}

thread_local! {
    static UNANSWERED_PRESS: std::cell::RefCell<Option<(String, String, String, crate::kurbo::Rect)>> =
        const { std::cell::RefCell::new(None) };
}
