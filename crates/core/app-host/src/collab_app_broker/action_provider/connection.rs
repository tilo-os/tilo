//! A call to an app that keeps a long-lived connection to an outside service (a chat bridge's
//! gateway), run where that connection runs.
//!
//! One device of the workspace has the connection's lease and runs the app's process
//! ([`tilo_workspace_service::work::Turn::Connection`]); every other device sends a call to the app's actions
//! there, and never starts the app itself, so the connection never runs twice. The call travels
//! as its caller signed it: the device that has the lease decides it as the agent, visitor or
//! person who made it and records this device as the one that brought it. The person at this
//! device needs no signature of their own: this device's call is theirs. A call of anyone else
//! that carries no signature of theirs stays here, refused, since the other device would run it
//! as nobody. The caller is answered once the call settled there. A call that reaches a device
//! which lost the lease meanwhile is refused there, never passed along again.

use std::sync::Arc;

use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, Completer, InvocationReceipt, InvokeRequest, Pending,
    application_provider, pending,
};

use super::super::AppBrokerState;
use super::super::published_invocation::InvocationCaller;
use super::own_device::is_person_here;
use crate::services::ConnectionActions;

impl AppBrokerState {
    /// A question from the action this window is serving about a step on its own document
    /// goes back to the same live publisher for ordinary admission.
    /// No launch, server operation or call that leaves the workspace takes this route.
    pub(super) fn asks_on_own_document(
        &self,
        peer: u64,
        workspace: &str,
        app: &str,
        request: &InvokeRequest,
    ) -> bool {
        request.asks
            && request.on_behalf_of.is_some()
            && tilo_actions::remote::application_provider_resource(&request.target.provider)
                .is_none()
            && self.peer_action(peer, &request.target.address).is_some_and(
                |(publisher, here, _, action)| {
                    publisher == app
                        && here == workspace
                        && action.locus == tilo_actions::ExecutionLocus::ClientLocal
                        && action.kind == tilo_actions::OperationKind::Document
                        && !action.contract.leaves()
                        && action.contract.outside_capabilities().next().is_none()
                },
            )
    }

    /// Place `request`, a call to an app, and run it there: here when this device runs the app's
    /// connection or the app keeps none, on the device that has the connection's lease
    /// otherwise ([`tilo_workspace_service::work::connection_call`]), and nowhere, with why, while no device has
    /// it. This is the one place a call to an app is placed.
    pub(super) fn invoke_application(
        self: &Arc<Self>,
        caller: &Caller,
        (origin, serving): (
            Option<&InvocationCaller>,
            Option<Arc<dyn tilo_actions::remote::Serving>>,
        ),
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if self.services.hosted_workspaces.is_none() {
            self.record_kept(caller, request);
            return self.invoke_application_here(caller, (origin, serving), request);
        }
        let runtime = match super::super::launchable::delivery_runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                return Pending::ready(Err(ActionCallError::Unavailable {
                    reason: format!("the call could not be placed: {error}"),
                }));
            }
        };
        let (done, answer) = pending();
        let (state, caller, origin, request) = (
            Arc::clone(self),
            caller.clone(),
            origin.cloned(),
            request.clone(),
        );
        runtime.spawn(async move {
            match state.placed(&caller, origin.as_ref(), &request).await {
                Ok(None) => {
                    state.record_kept(&caller, &request);
                    let here = state.invoke_application_here(
                        &caller,
                        (origin.as_ref(), serving),
                        &request,
                    );
                    done.complete(here.await.unwrap_or_else(|| {
                        Err(ActionCallError::Unavailable {
                            reason: "the app's answer was dropped before it arrived".into(),
                        })
                    }));
                }
                Ok(Some(there)) => {
                    // Followed there, by its caller, once it was taken.
                    state.sent_on(&caller, &request, &there);
                    run_there(there, caller, request, done).await;
                }
                Err(error) => done.complete(Err(error)),
            }
        });
        answer
    }

    /// `request`, a call the app `caller` names makes, carrying as its proof the invocation its
    /// `on_behalf_of` names when this device took it, it still runs, and it called that app: the
    /// device's word is which app made the call, and its signature on the request that leaves it
    /// says so. Whatever proof an app on this device put on its call itself is dropped, so an app
    /// never hands over a proof it saw before, and its own call is the app's alone; a call another
    /// device brought keeps the proof that device attached. A call no app makes leaves as it is.
    pub(super) fn with_served_proof(
        &self,
        caller: &Caller,
        stepping: bool,
        mut request: InvokeRequest,
    ) -> InvokeRequest {
        let Some(app) = caller.acting().app() else {
            return request;
        };
        let brought = caller.is_from_another_device() || caller.forwarder().is_some();
        if brought && request.signed.is_some() {
            return request;
        }
        // A call the person's press in the app's window made carries the call their device
        // signed for that press, which the broker attested ([`Caller::pressed_with`]): only for a
        // call that is a step of the press's action while it still runs (`stepping`), as its
        // admission decided it. Any other call the app makes is its own.
        if let Some(press) = caller
            .signed_press()
            .map(|press| &press.signed)
            .filter(|press| press.serves(&request) && press.pressed_in().is_some())
        {
            // A call that is no step of the press, or made once it ended, carries nothing: the
            // record of invocations other devices asked for never hands the press's act on.
            request.signed = stepping.then(|| Box::new(press.clone()));
            return request;
        }
        let Some(served) = request.on_behalf_of else {
            request.signed = None;
            return request;
        };
        let proof = self.remote_invocations.lock().ok().and_then(|log| {
            log.request_of(&served)
                .and_then(|original| original.signed.clone())
                .filter(|signed| {
                    signed.statement().invocation == served
                        && signed
                            .called_app()
                            .is_some_and(|(_, called)| called == app.as_str())
                })
        });
        request.signed = proof;
        request
    }

    /// Keep a call another device brought here, or one an app makes on behalf of an invocation
    /// it serves, in this device's record of the invocations it was asked for: the record its
    /// status is read from, which its completion and its cancellation end, what proves a call
    /// its app makes for it still serves a live one, and what taking back the invocation it
    /// serves takes back with it.
    pub(super) fn record_kept(self: &Arc<Self>, caller: &Caller, request: &InvokeRequest) {
        let Some(records) = self.invocations.get() else {
            return;
        };
        if caller.forwarder().is_none() && request.on_behalf_of.is_none() {
            return;
        }
        let route: Arc<dyn ActionProvider + Send + Sync> =
            Arc::new(super::AppCalls::new(Arc::downgrade(self)));
        records.record(
            caller,
            caller,
            request,
            caller.workspace(),
            (route, caller.clone()),
        );
    }

    /// The device that runs the connection of `request`'s app, when another device than this
    /// one does; `None` to run it here.
    ///
    /// # Errors
    ///
    /// No device runs the connection; this device lost it after another device sent the call
    /// here; or the call carries no signature of a caller other than the person at this device.
    async fn placed(
        &self,
        caller: &Caller,
        origin: Option<&InvocationCaller>,
        request: &InvokeRequest,
    ) -> Result<Option<Arc<dyn ActionProvider + Send + Sync>>, ActionCallError> {
        let (Some(hosted), Some((workspace, app))) = (
            self.services.hosted_workspaces.as_ref(),
            application_provider(&request.target.provider),
        ) else {
            return Ok(None);
        };
        match hosted.connection_actions(workspace, app).await {
            ConnectionActions::Here => Ok(None),
            ConnectionActions::Unplaced(why) => Err(ActionCallError::Unavailable { reason: why }),
            // A call another device brought here because this one had the lease goes no further
            // once it lost it: the device that sent it asks again where the lease is now.
            ConnectionActions::On(_) if caller.forwarder().is_some() => {
                Err(ActionCallError::Refused {
                    reason: "this device no longer runs this app's connection".into(),
                })
            }
            ConnectionActions::On(_)
                if request.signed.is_none() && !is_person_here(caller, origin) =>
            {
                Err(ActionCallError::Refused {
                    reason: "this app's connection runs on another device, and the call carries \
                             no signature of its caller's to run there"
                        .into(),
                })
            }
            ConnectionActions::On(actions) => Ok(Some(actions)),
        }
    }
}

/// Send `request` to `actions`, the device that runs its app's connection, and complete `done`
/// with that device's receipt once the call settled there.
async fn run_there(
    actions: Arc<dyn ActionProvider + Send + Sync>,
    caller: Caller,
    request: InvokeRequest,
    done: Completer<Result<InvocationReceipt, ActionCallError>>,
) {
    match actions.invoke(&caller, request).await {
        Some(Ok(receipt)) => super::hosted::follow(actions, caller, receipt, done),
        Some(Err(error)) => done.complete(Err(error)),
        None => done.complete(Err(ActionCallError::Unavailable {
            reason: "the device that runs this app's connection did not answer".into(),
        })),
    }
}
