//! An action of a workspace another device hosts, run on that host.
//!
//! Where an action runs and where its view shows are separate. A record of a
//! workspace placed on a host is the host's to change: the host decides the
//! person's invocation with the workspace's policy and runs it in its own
//! worker, and the change reaches this device's window by sync like any
//! other. So the broker sends such an invocation to the host instead of
//! deciding it and delivering it to the app here, and answers the caller
//! with the host's receipt once the invocation settled there. The view stays
//! here: the app's window shows the record, and the broker notes it as where
//! the person works now.
//!
//! What only this device can do stays here: an action on the invoking
//! device or one its person attends, a view, an agent's or an app's call,
//! and every action of a workspace this device hosts itself.

use std::sync::Arc;

use tilo_action_calls::settle_with;
use tilo_actions::remote::asked::RecordRef;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, Completer, InvocationReceipt, InvokeRequest,
    MAX_REMOTE_WAIT, Pending, ReceiptStatus, UpdateMark, pending,
};

use super::super::published_invocation::InvocationCaller;
use super::super::{
    ActionDescriptor, ActionDirectoryBridgeReply, ActionDirectoryBridgeResponse,
    ActionDirectoryRoot, AppBrokerState, published_directory_action,
};
use super::own_device::is_person_here;
use crate::collab_broker::CrdtRoute;

/// The host an invocation runs on, and the request it is sent as there.
pub(super) struct Forward {
    host: Arc<dyn ActionProvider + Send + Sync>,
    request: InvokeRequest,
    workspace: String,
    app_id: String,
}

impl AppBrokerState {
    /// Where `caller`'s `request` for `action` of the record at `route` runs
    /// when the record's workspace is hosted on another device: that host,
    /// with the request naming the record as the host names it. `None` for
    /// everything decided and run here.
    pub(super) fn hosted_forward(
        &self,
        caller: &Caller,
        origin: Option<&InvocationCaller>,
        route: &CrdtRoute,
        action: &ActionDescriptor,
        request: &InvokeRequest,
    ) -> Option<Forward> {
        if route.document_id.is_empty()
            || action.kind == tilo_actions::OperationKind::View
            || action.contract.runs_on_invokers_device()
            || !is_person_here(caller, origin)
        {
            return None;
        }
        let host = self
            .services
            .hosted_workspaces
            .as_ref()?
            .host_actions(&route.cluster_id)?;
        let mut request = request.clone();
        request.target.provider.clone_from(&route.app_id);
        request.target.address =
            tilo_actions::ActionAddress::new(&action.address.resource, &action.address.action);
        // A revision names the action as this device's app published it; the
        // host decides on its own copy of the record.
        request.revision = None;
        Some(Forward {
            host,
            request,
            workspace: route.cluster_id.clone(),
            app_id: route.app_id.clone(),
        })
    }

    /// [`Self::hosted_forward`] for `request` naming an action a live app
    /// publishes by its connection.
    pub(super) fn eager_forward(
        &self,
        caller: &Caller,
        origin: Option<&InvocationCaller>,
        request: &InvokeRequest,
    ) -> Option<Forward> {
        let peer_id = request.target.provider.parse::<u64>().ok()?;
        let address = &request.target.address;
        let (route, action) = self.publishers.surfaces.lock().ok().and_then(|surfaces| {
            let surface = surfaces.get(&peer_id).filter(|surface| surface.live)?;
            let action = surface.actions.iter().find(|action| {
                action.address.resource == address.resource
                    && action.address.action == address.action
            })?;
            Some((surface.route.clone(), action.clone()))
        })?;
        self.hosted_forward(caller, origin, &route, &action, request)
    }

    /// [`Self::hosted_forward`] for `request` naming an action of the
    /// directory `root`, as its app resolved it (`reply`).
    pub(super) fn directory_forward(
        &self,
        caller: &Caller,
        root: &ActionDirectoryRoot,
        request: &InvokeRequest,
        origin: Option<&InvocationCaller>,
        reply: Option<&ActionDirectoryBridgeReply>,
    ) -> Option<Forward> {
        let Some(Ok(ActionDirectoryBridgeResponse::Resolution(
            runtime_collab::ActionDirectoryResolution::Found { row, .. },
        ))) = reply
        else {
            return None;
        };
        let action = published_directory_action(row).ok()?;
        let route = CrdtRoute::record(&root.app_id, &root.cluster_id, &root.document_id);
        self.hosted_forward(caller, origin, &route, &action, request)
    }

    /// Send `forward` to its host for `caller`, answered with the host's
    /// receipt once the invocation settled there. The app's window is where
    /// the person works now, as it is for an invocation delivered to it.
    pub(super) fn send_to_host(
        &self,
        caller: &Caller,
        forward: Forward,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let Forward {
            host,
            request,
            workspace,
            app_id,
        } = forward;
        let actor = self.caller_actor(caller);
        self.launchable
            .note_view(&workspace, actor.actor(), &app_id);
        let admission = host.invoke(caller, request);
        follow_admission(host, caller.clone(), admission)
    }
}

/// Return the outcome on the original line when the caller at the other end
/// cannot observe this invocation as the actor who admitted it.
pub(in crate::collab_app_broker) fn follow_admission(
    host: Arc<dyn ActionProvider + Send + Sync>,
    caller: Caller,
    admission: Pending<Result<InvocationReceipt, ActionCallError>>,
) -> Pending<Result<InvocationReceipt, ActionCallError>> {
    let (done, answer) = pending();
    admission.then(move |receipt| match receipt {
        Some(Ok(receipt)) => follow(host, caller, receipt, done),
        Some(Err(error)) => done.complete(Err(error)),
        None => done.complete(Err(ActionCallError::Unavailable {
            reason: "the workspace's host did not answer".into(),
        })),
    });
    answer
}

/// Complete `done` with `receipt` once the host says the invocation settled:
/// an accepted one is followed there, a while at a time, for as long as it
/// runs. One that waits there for its person's yes in its asked record is
/// answered as under way at once, so its caller reads where it waits and
/// follows it to its end themselves. A host that stops telling leaves the
/// admission as it stood.
pub(super) fn follow(
    host: Arc<dyn ActionProvider + Send + Sync>,
    caller: Caller,
    receipt: InvocationReceipt,
    done: Completer<Result<InvocationReceipt, ActionCallError>>,
) {
    if !matches!(receipt.status, ReceiptStatus::Accepted) || done.is_abandoned() {
        done.complete(Ok(receipt));
        return;
    }
    follow_past(host, caller, receipt, UpdateMark::Accepted, done);
}

/// [`follow`] from the move `seen`, the last one the host told of the invocation.
fn follow_past(
    host: Arc<dyn ActionProvider + Send + Sync>,
    caller: Caller,
    receipt: InvocationReceipt,
    seen: UpdateMark,
    done: Completer<Result<InvocationReceipt, ActionCallError>>,
) {
    let now = tilo_clock::now();
    let until = now.checked_add(MAX_REMOTE_WAIT).unwrap_or(now);
    settle_with(&host, &caller, receipt.invocation, Some(seen), until).then(move |state| {
        match state.flatten() {
            Some(state) if state.is_terminal() => done.complete(Ok(state.receipt())),
            Some(state) if RecordRef::waited_in(&state.update).is_some() => {
                done.complete(Ok(state.receipt()));
            }
            // Moved on, or still running at the end of a wait: follow it again.
            // One that answered sooner with nothing new is a host that cannot
            // tell.
            Some(state) if UpdateMark::of(&state.update) != seen || tilo_clock::now() >= until => {
                let seen = UpdateMark::of(&state.update);
                follow_past(host, caller, state.receipt(), seen, done);
            }
            Some(state) => done.complete(Ok(state.receipt())),
            None => done.complete(Ok(receipt)),
        }
    });
}
