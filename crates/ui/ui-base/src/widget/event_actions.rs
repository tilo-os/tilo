//! [`EventActions`]: a described component whose events run actions, as one control the host
//! attaches, drains, lists and refreshes, however its widget fires those events.
//!
//! A component's event bound to an action ([`crate::component::Event::Action`]) carries the
//! action's binding, and the binding carries the queue its invocations wait in
//! ([`super::BoundAction`]). A widget that fires the event, keeps it as a handler or hands it to a
//! part it draws reports through that queue. What is built of a source whose events run actions
//! stands in this decorator ([`crate::component::reading_actions`]): each component the registry
//! builds, and each row a list builds once the row scrolls into view, so the host reaches the
//! queue whatever the widget does with the event. A widget that holds an emitter of its own for
//! the event's binding (a button, a checkbox) shares that queue, and lists the control itself:
//! the decorator lists only the actions its widget does not.

use std::collections::HashSet;

use super::capability;
use super::controls::{self, ActionControls, AttributedControlInvocation, ControlResult};
use super::{ActionEmitter, ControlBindingKind, ControlBindingMetadata, Element, Widget};
use crate::control_domain::{DomainAttachment, WeakControlDomain};

/// A built component, with the actions its events run.
pub struct EventActions {
    content: Element,
    /// The control id the decorator lists an action under: the component's key.
    key: String,
    actions: Vec<ActionEmitter<()>>,
    /// The domain the host attached the controls to, so the actions of props taken in place
    /// attach where those before them did.
    attached: Option<WeakControlDomain>,
    /// The set of actions the person may run here, as the host last said it.
    allowed: Option<HashSet<tilo_action_types::ActionAddress>>,
}

impl EventActions {
    /// `content`, built for the instance `key`, whose events run `actions`.
    #[must_use]
    pub fn new(content: Element, key: &str, actions: Vec<ActionEmitter<()>>) -> Self {
        Self {
            content,
            key: key.to_owned(),
            actions,
            attached: None,
            allowed: None,
        }
    }

    /// `content`, built for the instance `key`, standing where the host reaches the actions its
    /// events run: `content` itself when they run none.
    #[must_use]
    pub fn around(content: Element, key: &str, actions: Vec<ActionEmitter<()>>) -> Element {
        if actions.is_empty() {
            content
        } else {
            Box::new(Self::new(content, key, actions))
        }
    }

    /// The key of the instance the component was built for.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The actions of the props the component took in place: attached to the domain the host
    /// attached the ones before them to, with the availability it last said.
    pub fn set_actions(&mut self, mut actions: Vec<ActionEmitter<()>>) {
        let domain = self.attached.as_ref().and_then(WeakControlDomain::upgrade);
        for action in &mut actions {
            if let Some(domain) = &domain
                && let Err(error) = action.attach(domain, DomainAttachment::Dynamic)
            {
                tracing::warn!(?error, key = %self.key, "a component's new action could not attach");
            }
            if let Some(allowed) = &self.allowed {
                action.refresh_availability(allowed);
            }
        }
        self.actions = actions;
    }
}

impl super::Decorator for EventActions {
    type Inner = dyn Widget;

    fn inner(&self) -> &(dyn Widget + 'static) {
        self.content.as_ref()
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        self.content.as_mut()
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        self.content.as_any()
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        self.content.as_any_mut()
    }

    fn concrete_type_name(&self) -> &'static str {
        self.content.concrete_type_name()
    }

    fn take_structure_change(&mut self) -> super::StructureChange {
        self.content.take_structure_change()
    }

    fn provide<'a>(&'a self, request: &mut capability::Request<'a, '_>) {
        if request.wants::<dyn ActionControls>() {
            request.provide::<dyn ActionControls>(self);
            return;
        }
        if request.wants::<dyn super::Decorated>() {
            request.provide::<dyn super::Decorated>(self);
            return;
        }
        self.content.provide(request);
    }

    fn provide_mut<'a>(&'a mut self, request: &mut capability::RequestMut<'a, '_>) {
        if request.wants::<dyn ActionControls>() {
            request.provide::<dyn ActionControls>(self);
            return;
        }
        if request.wants::<Self>() {
            request.provide::<Self>(self);
            return;
        }
        if request.wants::<dyn super::DecoratedMut>() {
            request.provide::<dyn super::DecoratedMut>(self);
            return;
        }
        self.content.provide_mut(request);
    }
}

impl ActionControls for EventActions {
    fn attach_controls(&mut self, domain: &crate::ControlDomain, attachment: DomainAttachment) {
        for action in &mut self.actions {
            if let Err(error) = action.attach(domain, attachment) {
                tracing::warn!(?error, key = %self.key, "a component's action could not attach");
            }
        }
        self.attached = Some(domain.downgrade());
        controls::attach_controls(self.content.as_mut(), domain, attachment);
    }

    /// The control the content draws at `point`, and the actions of this component's events
    /// when a press there fires them (a choice of its open list), never where it fires none.
    fn action_addresses_at(
        &self,
        point: crate::kurbo::Point,
    ) -> Option<Vec<tilo_action_types::ActionAddress>> {
        let content = capability::capability::<dyn ActionControls>(self.content.as_ref());
        let mut reached = content.and_then(|content| content.action_addresses_at(point));
        if self.fires_events_at(point) {
            let reached = reached.get_or_insert_with(Vec::new);
            for action in &self.actions {
                let address = action.binding().address();
                if !reached.contains(address) {
                    reached.push(address.clone());
                }
            }
        }
        reached
    }

    fn fires_events_at(&self, point: crate::kurbo::Point) -> bool {
        capability::capability::<dyn ActionControls>(self.content.as_ref())
            .is_some_and(|content| content.fires_events_at(point))
    }

    fn take_control_invocation(&mut self) -> Option<tilo_action_types::ControlInvocation> {
        self.take_attributed_control_invocation()
            .map(|(invocation, _)| invocation)
    }

    fn take_attributed_control_invocation(&mut self) -> Option<AttributedControlInvocation> {
        if let Some(invocation) = self.actions.iter_mut().find_map(ActionEmitter::take) {
            return Some((invocation, None));
        }
        controls::take_attributed_control_invocation(self.content.as_mut())
    }

    fn on_control_invocation_result(
        &mut self,
        address: &tilo_action_types::ActionAddress,
        result: &ControlResult,
    ) {
        controls::on_control_invocation_result(self.content.as_mut(), address, result);
    }

    fn control_action_bindings(&self) -> Vec<ControlBindingMetadata> {
        let mut bindings = controls::control_action_bindings(self.content.as_ref());
        for action in &self.actions {
            let address = action.binding().address();
            let listed = bindings.iter().any(|binding| {
                matches!(&binding.kind, ControlBindingKind::Action(listed) if listed == address)
            });
            if !listed {
                bindings.push(action.metadata(format!("{}/{}", self.key, address.action)));
            }
        }
        bindings
    }

    fn refresh_control_action_availability(
        &mut self,
        allowed: &HashSet<tilo_action_types::ActionAddress>,
    ) {
        for action in &mut self.actions {
            action.refresh_availability(allowed);
        }
        self.allowed = Some(allowed.clone());
        controls::refresh_control_action_availability(self.content.as_mut(), allowed);
    }

    /// Whether a press waits to run: one of the actions the content's events run, which wait in
    /// their bindings' queues until the host takes them, or one the content holds itself.
    fn has_pending_control_invocation(&self) -> bool {
        self.actions.iter().any(ActionEmitter::has_pending)
            || controls::has_pending_control_invocation(self.content.as_ref())
    }

    fn has_pending_pressed_control_invocation(&self) -> bool {
        self.actions.iter().any(ActionEmitter::has_pending_pressed)
            || controls::has_pending_pressed_control_invocation(self.content.as_ref())
    }
}
