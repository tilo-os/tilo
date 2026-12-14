//! Control dispatch: what the app does with the control intents its tree queued, written once.

use tilo_actions::{ActionAddress, ApiError, ControlInvocation, InvocationId};
use tilo_ui_base::widget::ResourceOperationStart;
use tilo_ui_base::widget::controls::Origin;

use super::ResourceInvocation;

/// What entering an API started, or why it refused.
pub(crate) type Started = Result<ResourceOperationStart, ApiError>;

/// How long a press of the person's waits for what it changes to arrive from the workspace
/// before the window says it has not: what a just-opened window shows arrives in a round trip.
const ARRIVAL_WAIT: tilo_process_services::time::Duration =
    tilo_process_services::time::Duration::from_secs(30);

/// A press of the person's whose API answered that what it changes has not arrived from the
/// workspace yet ([`tilo_actions::api::NOT_READY`]: nothing was made, ask again).
pub(crate) struct WaitingControl {
    intent: ControlInvocation,
    origin: Origin,
    until: tilo_process_services::time::Instant,
}

fn waits_for_arrival(result: &Started) -> bool {
    match result {
        Err(ApiError::Unavailable { code, .. }) if code == tilo_actions::api::NOT_READY => true,
        Err(error) => error.undecided(),
        Ok(_) => false,
    }
}

fn still_waiting(
    first: Option<tilo_process_services::time::Instant>,
) -> Option<tilo_process_services::time::Instant> {
    let now = tilo_process_services::time::now();
    let until = first.unwrap_or_else(|| now.checked_add(ARRIVAL_WAIT).unwrap_or(now));
    (now < until).then_some(until)
}

/// What an edit an effect submitted for its invoker came from, told how it ended once the broker
/// settled it.
#[derive(Clone)]
pub(crate) enum FollowUpControl {
    /// A control of the window's own document.
    Outer(ActionAddress),
}

impl crate::app::App {
    /// Tell the effect `running` and the control its edit came from how the broker settled it.
    pub(crate) fn follow_up_settled(
        &mut self,
        control: &FollowUpControl,
        running: InvocationId,
        result: &Started,
    ) {
        let FollowUpControl::Outer(address) = control;
        self.outer_control_settled(address, Some(running), result);
    }

    /// Run what the person chose in the window's palette, once it collected what the action asks
    /// for. One whose action waits for the person's yes goes through the device's dispatch.
    pub(crate) fn run_palette_operation(
        &mut self,
        pending: &crate::action_palette::PendingOperation,
    ) -> Started {
        let argument = pending.wire_argument();
        let actor = tilo_actions::Actor::Member(self.local_author().clone());
        let request = ResourceInvocation::new(&pending.address, &actor)
            .argument(argument.as_deref())
            .ambient_context(Some(&pending.context))
            .pressed(true)
            .press(pending.press);
        match self.invoke_chosen_address(&request) {
            Err(ApiError::ConfirmationRequired) => {
                let (arg, typed) = pending.api_arguments();
                let asks = (true, pending.press);
                self.invoke_via_broker(&pending.address, typed.as_ref(), arg.as_deref(), asks)
            }
            started => started,
        }
    }

    /// The person's own press of `address` waits for their yes: send it through the device's
    /// dispatch, which asks them over this window, and say why where it could not go.
    pub(crate) fn press_through_device(
        &mut self,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        press: Option<u32>,
    ) -> bool {
        let arg = json_argument(arguments);
        match self.invoke_via_broker(address, Some(arguments), Some(arg.as_str()), (true, press)) {
            Ok(_) => true,
            Err(error) => {
                self.refuse_visibly(&error);
                false
            }
        }
    }

    /// Deliver the control intents the tree queued.
    pub(crate) fn dispatch_drained_controls(
        &mut self,
        registered: tilo_ui_base::control_domain::RegisteredControls,
    ) -> usize {
        let mut dispatched = 0usize;
        for waiting in std::mem::take(self.waiting_controls()) {
            let went = self.dispatch_outer_control_invocation(
                waiting.intent,
                None,
                waiting.origin,
                Some(waiting.until),
            );
            dispatched = dispatched.saturating_add(usize::from(went));
        }
        let mut registered = registered;
        loop {
            let (went, delivered) = self.dispatch_control_round(std::mem::take(&mut registered));
            dispatched = dispatched.saturating_add(went);
            if delivered == 0 {
                return dispatched;
            }
        }
    }

    pub(crate) fn dispatch_control_round(
        &mut self,
        registered: tilo_ui_base::control_domain::RegisteredControls,
    ) -> (usize, usize) {
        let mut dispatched = 0usize;
        let mut delivered = 0usize;
        let tilo_ui_base::control_domain::RegisteredControls { mut outer, .. } = registered;
        while let Some((intent, on_behalf_of, origin)) = outer
            .pop_front()
            .map(|intent| (intent, None, Origin::Person))
            .or_else(|| {
                tilo_ui_base::widget::input_provenance::take_attributed_with_origin(
                    self.host_root_mut(),
                )
            })
        {
            delivered = delivered.saturating_add(1);
            if self.dispatch_outer_control_invocation(intent, on_behalf_of, origin, None) {
                dispatched = dispatched.saturating_add(1);
            }
        }
        (dispatched, delivered)
    }

    /// Deliver one control intent the outer document produced.
    pub(crate) fn dispatch_outer_control_invocation(
        &mut self,
        intent: ControlInvocation,
        on_behalf_of: Option<InvocationId>,
        origin: Origin,
        waited: Option<tilo_process_services::time::Instant>,
    ) -> bool {
        let says_refusal = on_behalf_of.is_none() && origin.is_persons();
        if on_behalf_of.is_none() && self.take_search_invocation(&intent) {
            return true;
        }
        let acting = on_behalf_of.and_then(|id| self.acting_for_mut().get(&id).cloned());
        if !self.locally_offered(&intent) {
            if says_refusal && acting.is_none() && self.declares(&intent) {
                let asks = self.declared_press_asks(&intent);
                let arg = json_argument(&intent.arguments);
                let started = self.invoke_via_broker(
                    &intent.address,
                    Some(&intent.arguments),
                    Some(arg.as_str()),
                    (asks, intent.press),
                );
                if let Err(error) = &started {
                    self.refuse_visibly(error);
                }
                self.outer_control_settled(&intent.address, on_behalf_of, &started);
                return started.is_ok();
            }
            let error = ApiError::Unknown(intent.address.clone());
            tracing::warn!(
                resource = %intent.address.resource,
                action = %intent.address.action,
                code = error.code(),
                "action-bound control is unavailable to the local actor"
            );
            if says_refusal {
                self.refuse_visibly(&error);
            } else {
                self.refused_unsaid(&error);
            }
            self.outer_control_settled(&intent.address, on_behalf_of, &Err(error));
            return false;
        }
        if let (Some(acting), Some(running)) = (&acting, on_behalf_of)
            && self.broker_connected()
        {
            let result = self.send_follow_up(
                running,
                &intent.address,
                &intent.arguments,
                acting.context.clone(),
                FollowUpControl::Outer(intent.address.clone()),
            );
            if let Err(error) = &result {
                self.refused_unsaid(error);
                self.outer_control_settled(&intent.address, on_behalf_of, &result);
            }
            return result.is_ok();
        }
        let json = json_argument(&intent.arguments);
        let actor = acting.as_ref().map_or_else(
            || tilo_actions::Actor::Member(self.local_author().clone()),
            |acting| acting.invoker.acting.by.clone(),
        );
        let scopes = acting
            .as_ref()
            .map(crate::invocation_scope::Continuation::enter);
        let result = self.invoke_outer_control(
            &ResourceInvocation::new(&intent.address, &actor)
                .argument(Some(&json))
                .ambient_context(acting.as_ref().and_then(|acting| acting.context.as_ref()))
                .pressed(acting.is_none() && says_refusal)
                .press(intent.press),
        );
        drop(scopes);
        if says_refusal
            && acting.is_none()
            && waits_for_arrival(&result)
            && let Some(until) = still_waiting(waited)
        {
            self.waiting_controls().push(WaitingControl {
                intent,
                origin,
                until,
            });
            return false;
        }
        self.outer_control_settled(&intent.address, on_behalf_of, &result);
        match result {
            Ok(_) => true,
            Err(ApiError::ConfirmationRequired) if acting.is_none() && says_refusal => {
                self.press_through_device(&intent.address, &intent.arguments, intent.press)
            }
            Err(error) => {
                tracing::warn!(resource = %intent.address.resource, action = %intent.address.action, %error, ?origin, "action-bound control invocation refused");
                if acting.is_none() && says_refusal {
                    self.refuse_visibly(&error);
                } else {
                    self.refused_unsaid(&error);
                }
                false
            }
        }
    }

    /// Tell the running effect and the app how an outer control ended.
    pub(crate) fn outer_control_settled(
        &mut self,
        address: &ActionAddress,
        on_behalf_of: Option<InvocationId>,
        result: &Started,
    ) {
        self.note_continuation(on_behalf_of, result);
        tilo_ui_base::widget::controls::on_control_invocation_result(
            self.host_root_mut(),
            address,
            result,
        );
    }
}

/// `arguments` as the API's text argument.
pub(crate) fn json_argument(arguments: &serde_json::Map<String, serde_json::Value>) -> String {
    format!(
        "{}{}",
        tilo_actions::ARGUMENTS_JSON_PREFIX,
        serde_json::Value::Object(arguments.clone())
    )
}
