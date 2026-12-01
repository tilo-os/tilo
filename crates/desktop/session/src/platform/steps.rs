//! What the session's own actions ask of the session that holds them.
//!
//! The session's own actions — the layout, its undo, the windows, the notices — are decided
//! by the broker like any other step and carried out on the session's pass, where the layout
//! lives on the thread that shows it. A role that offers them names this service; the host's own
//! APIs answer it (the native session's API queue, the page's own).
//!
//! A step answers on the pass that carries it out, or later, once what it waits for happened
//! (a window it opened shows): its caller may cancel it meanwhile, which sets its [`Step::stop`]
//! and wakes the pass ([`SessionSteps::stopped`]), and the step stops and answers so.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tilo_actions::remote::{ActionCallError, Caller, Completer, InvokeRequest, Pending};
use tilo_actions::{ActionAddress, InvocationId};
use tilo_lock::MutexRecover as _;

/// One step of the session's own actions, as its caller asked it.
pub(crate) struct Step {
    /// Who runs it.
    pub actor: tilo_actions::Actor,
    /// What it runs.
    pub address: ActionAddress,
    /// Its arguments in the slot form the broker carries.
    pub slot: Option<String>,
    /// The place the ask is in, by the resource that place shows — the conversation of the turn
    /// an agent asks in — or empty for the place in front. A step that opens a place stands it
    /// there (`docs/designs/app-language/one-app-model.md` §3).
    pub beside: String,
    /// The invocation it serves and the run it is a step of ([`serving`]).
    pub serving: tilo_actions::ActionContext,
    /// Set once its caller cancelled it: a step still waiting for its answer stops then.
    pub stop: Arc<AtomicBool>,
    /// Another of the person's devices the call came from, when it came from one: what the step
    /// says it was asked from.
    pub device: Option<tilo_actions::InvokerDevice>,
}

impl Step {
    /// The step `request` asks of `actor` for `caller`, stopped by `stop`: its arguments, the run
    /// it serves and the device it came from as the request and the caller say.
    pub(crate) fn of(
        actor: tilo_actions::Actor,
        caller: &Caller,
        request: &InvokeRequest,
        beside: String,
        stop: Arc<AtomicBool>,
    ) -> Self {
        Self {
            actor,
            address: request.target.address.clone(),
            slot: request.argument.to_slot(),
            beside,
            serving: serving(request),
            stop,
            device: device_of(caller),
        }
    }
}

/// The other device of its person's that sent `caller`'s call, when another one did: named by its
/// key alone, which the session names by what the workspace calls it.
pub(crate) fn device_of(caller: &Caller) -> Option<tilo_actions::InvokerDevice> {
    caller
        .is_from_another_device()
        .then(|| caller.device_public_key())
        .flatten()
        .map(|key| tilo_actions::InvokerDevice::certified(*key, ""))
}

/// A step of the session's own actions, answered on its pass.
pub(crate) trait SessionSteps: Send + Sync {
    /// Run `step`, completed on the session's pass, which is where the layout and the windows
    /// are, or once what it waits for happened. The answer is `None` for a step the session
    /// accepted and carries on with.
    fn invoke_step(
        &self,
        step: Step,
        done: Completer<Result<Option<tilo_actions::ActionOutput>, ActionCallError>>,
    );

    /// A step's caller cancelled it ([`Step::stop`]): the pass looks at the steps that wait.
    fn stopped(&self);
}

/// What a step of the session's own actions serves: the invocation `request` is, and the run it
/// is a step of. What it changes in the layout names both, so taking the invocation back takes
/// the step back with it.
pub(crate) fn serving(
    request: &tilo_actions::remote::InvokeRequest,
) -> tilo_actions::ActionContext {
    tilo_actions::ActionContext {
        group: request
            .context
            .as_ref()
            .and_then(|context| context.group.clone()),
        source_invocation: Some(request.invocation),
        ..tilo_actions::ActionContext::default()
    }
}

/// The steps a provider handed the session that have not answered, by invocation: what its
/// caller's cancel stops ([`tilo_actions::remote::Admits::stop_call`]).
#[derive(Default)]
pub(crate) struct Running {
    stops: std::sync::Mutex<HashMap<InvocationId, Stopping>>,
}

/// What stops a call still under way: a flag its runner watches, or the cancel it sends where
/// the call actually runs.
pub(crate) type Stopping = Arc<dyn Fn() + Send + Sync>;

impl Running {
    /// Follow `invocation`, stopped by `stop`, until `answer` comes: answered, it is no longer
    /// there to stop.
    pub(crate) fn follow<T: Send + 'static>(
        self: &Arc<Self>,
        invocation: InvocationId,
        stop: &Arc<AtomicBool>,
        answer: Pending<T>,
    ) -> Pending<T> {
        let stop = Arc::clone(stop);
        self.following(
            invocation,
            Arc::new(move || stop.store(true, Ordering::Release)),
            answer,
        )
    }

    /// Follow `invocation`, telling `when_stopped` that its caller cancelled it, until `answer`
    /// comes: answered, it is no longer there to stop.
    pub(crate) fn following<T: Send + 'static>(
        self: &Arc<Self>,
        invocation: InvocationId,
        when_stopped: Stopping,
        answer: Pending<T>,
    ) -> Pending<T> {
        self.stops.lock_recover().insert(invocation, when_stopped);
        let running = Arc::downgrade(self);
        answer.map(move |answer| {
            if let Some(running) = running.upgrade() {
                running.stops.lock_recover().remove(&invocation);
            }
            answer
        })
    }

    /// Stop `invocation`: whether it was still running.
    pub(crate) fn stop(&self, invocation: &InvocationId) -> bool {
        let Some(stop) = self.stops.lock_recover().remove(invocation) else {
            return false;
        };
        stop();
        true
    }
}
