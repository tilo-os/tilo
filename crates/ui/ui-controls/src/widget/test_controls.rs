//! Test support for action-bound controls: a mount outside host ownership
//! and a one-parameter test action.
#![allow(
    clippy::unwrap_used,
    reason = "a test-support binding: a failure here is the assertion"
)]

use tilo_ui_base::{widget::Decorator, widget::Widget, widget::capability, widget::controls};

#[tilo_ui_base::component::not_a_component(
    framework,
    "a test's mount of a control outside a host's ownership"
)]
/// A control mounted with no host domain: it attaches nothing, takes no invocation through the
/// host and leaves what may run to the test. A denial is therefore not tested through the window
/// with a control wrapped here: the host never refreshes what the wrapped control may run.
pub struct Unattached<W>(pub W);

impl<W: Widget + 'static> Decorator for Unattached<W> {
    type Inner = W;

    fn inner(&self) -> &W {
        &self.0
    }

    fn inner_mut(&mut self) -> &mut W {
        &mut self.0
    }

    fn provide<'a>(&'a self, request: &mut capability::Request<'a, '_>) {
        if request.wants::<dyn controls::ActionControls>() {
            request.provide::<dyn controls::ActionControls>(self);
            return;
        }
        self.0.provide(request);
    }

    fn provide_mut<'a>(&'a mut self, request: &mut capability::RequestMut<'a, '_>) {
        if request.wants::<dyn controls::ActionControls>() {
            request.provide::<dyn controls::ActionControls>(self);
            return;
        }
        self.0.provide_mut(request);
    }

    fn name(&self) -> &'static str {
        "Unattached"
    }
}

impl<W: Widget + 'static> controls::ActionControls for Unattached<W> {
    fn attach_controls(
        &mut self,
        _domain: &tilo_ui_base::ControlDomain,
        _attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
    }

    fn take_control_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        None
    }

    /// What the person may run is the test's to say, on the wrapped control: the host, which
    /// publishes nothing of it, says none.
    fn refresh_control_action_availability(
        &mut self,
        _allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
    }

    // What a press or a key reaches is the wrapped control's, as the window's input routing
    // reads it: only the attachment is withheld.
    fn action_addresses_at(
        &self,
        point: tilo_ui_base::kurbo::Point,
    ) -> Option<Vec<tilo_actions::ActionAddress>> {
        capability::capability::<dyn controls::ActionControls>(&self.0)
            .and_then(|controls| controls.action_addresses_at(point))
    }

    fn fires_event_at(&self, event: &str, point: tilo_ui_base::kurbo::Point) -> bool {
        capability::capability::<dyn controls::ActionControls>(&self.0)
            .is_some_and(|controls| controls.fires_event_at(event, point))
    }

    fn focused_action_addresses(
        &self,
        key: controls::ActivationKey,
    ) -> Option<Vec<tilo_actions::ActionAddress>> {
        Some(controls::focused_action_addresses(&self.0, key))
    }

    fn fires_event_on_activation(&self, event: &str, key: controls::ActivationKey) -> bool {
        controls::fires_event_on_activation(&self.0, event, key)
    }
}

pub fn test_value_action_binding<I: serde::Serialize + 'static>(
    param: tilo_actions::ParamType,
) -> tilo_actions::ActionBinding<I> {
    use tilo_actions::{ActionParam, ActionSpec, EncodedAction, OperationKind, ResourceSpec};
    let spec = ActionSpec::typed_operation(
        "set",
        "Set",
        "value",
        OperationKind::Effect,
        "test.set_value",
        vec![ActionParam::required("value", param, "Value")],
        |_| EncodedAction::encode_operation("test.set_value", &()).unwrap(),
    );
    let resource = ResourceSpec::new("test:control", "test", "Test").with_action(spec.clone());
    tilo_actions::ActionBinding::new(&resource, &spec, |value: I| {
        serde_json::Map::from_iter([("value".to_owned(), serde_json::json!(value))])
    })
    .unwrap()
}
