//! A cancellable one-time secret travels in the first receipt or the
//! original session's first terminal observation. The normal idempotency
//! log keeps the invocation id and outcome, with neither argument nor value.
//! An unanswered delivery expires even if its connection stays open.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tilo_actions::remote::{
    ActionCallError, Caller, InvocationReceipt, InvocationState, InvokeRequest, Pending, pending,
};
use tilo_actions::{ActionFailure, ActionOutput, InvocationId, InvocationUpdate};
use tilo_lock::MutexRecover as _;
use tokio::sync::Notify;

use super::{Answered, InWorkspace, ServiceWorkspaceActions, Workspaces, caller_wait};

pub(super) type Deliveries = HashMap<InvocationId, Delivery>;

pub(super) struct Delivery {
    caller: Caller,
    stop: Arc<Notify>,
    value: Option<Value>,
}

fn cancelled(invocation: InvocationId) -> InvocationState {
    InvocationState::new(
        invocation,
        InvocationUpdate::Cancelled {
            invocation,
            message: None,
        },
    )
}

fn given(invocation: InvocationId) -> InvocationState {
    InvocationState::new(
        invocation,
        InvocationUpdate::Succeeded {
            invocation,
            output: ActionOutput::default(),
        },
    )
}

impl ServiceWorkspaceActions {
    // The invocation log lock precedes the delivery lock everywhere.
    pub(super) fn deliver(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        let mut log = self.log();
        let Some(state) = log.admitted(caller, id)? else {
            return Some(InvocationState::new(
                *id,
                InvocationUpdate::Accepted { invocation: *id },
            ));
        };
        if !matches!(state.update, InvocationUpdate::Accepted { .. }) {
            return Some(state.clone());
        }
        let mut deliveries = self.shared.private.lock_recover();
        let Some(delivery) = deliveries.get(id) else {
            return Some(state.clone());
        };
        if delivery.caller != *caller
            || caller
                .execution_lease()
                .is_some_and(|lease| !lease.is_live())
        {
            return None;
        }
        if delivery.value.is_none() {
            return Some(state.clone());
        }
        let delivery = deliveries.remove(id)?;
        drop(deliveries);
        log.complete(id, given(*id));
        drop(log);
        delivery.stop.notify_one();
        Some(super::invocation_states::succeeded(*id, delivery.value?))
    }

    pub(in crate::workspaces) fn cancel_private(
        &self,
        caller: &Caller,
        id: &InvocationId,
    ) -> Option<Result<(), ActionCallError>> {
        let mut log = self.log();
        let mut deliveries = self.shared.private.lock_recover();
        if deliveries.get(id)?.caller != *caller {
            return Some(Err(ActionCallError::UnknownInvocation));
        }
        let delivery = deliveries.remove(id)?;
        drop(deliveries);
        log.complete(id, cancelled(*id));
        drop(log);
        delivery.stop.notify_one();
        self.moved();
        Some(Ok(()))
    }

    // Publish the outcome atomically with the one waiting value, if any.
    // Cancellation and expiry never overwrite a replacement invocation.
    fn finished(&self, state: InvocationState, stop: &Arc<Notify>, value: Option<Value>) -> bool {
        let id = state.invocation();
        let mut log = self.log();
        let mut deliveries = self.shared.private.lock_recover();
        let Some(entry) = deliveries
            .get_mut(&id)
            .filter(|entry| Arc::ptr_eq(&entry.stop, stop))
        else {
            return false;
        };
        if value.is_some() {
            // Until the original caller has taken the one reply, this slot
            // is still in flight and cannot be evicted or reused.
            entry.value = value;
        } else {
            deliveries.remove(&id);
            log.complete(&id, state);
        }
        drop(deliveries);
        drop(log);
        self.moved();
        true
    }
}

impl InWorkspace {
    fn reserve_private(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        stop: &Arc<Notify>,
    ) -> Result<InvocationReceipt, ActionCallError> {
        let invocation = request.invocation;
        let marker = InvokeRequest {
            invocation,
            ..InvokeRequest::plain(request.target.clone(), serde_json::Map::new())
        };
        let accepted = InvocationState::new(invocation, InvocationUpdate::Accepted { invocation });
        let mut log = self.server.log();
        if log.reserve_keeping(caller, &marker, |state| !state.is_terminal())?
            == tilo_action_calls::Reservation::Admitted
        {
            return Err(ActionCallError::InvocationConflict);
        }
        let receipt = accepted.receipt();
        log.complete(&invocation, accepted);
        self.server.shared.private.lock_recover().insert(
            invocation,
            Delivery {
                caller: caller.clone(),
                stop: Arc::clone(stop),
                value: None,
            },
        );
        drop(log);
        Ok(receipt)
    }

    pub(super) fn private_answer(
        &self,
        workspaces: Workspaces,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let invocation = request.invocation;
        let stop = Arc::new(Notify::new());
        let accepted = match self.reserve_private(caller, &request, &stop) {
            Ok(receipt) => receipt,
            Err(error) => return Pending::ready(Err(error)),
        };
        let (done, pending) = pending();
        let mut receipt = Some(done);
        let (host, workspace, certificate, caller) = (
            self.server.clone(),
            self.workspace_id,
            self.certificate.clone(),
            caller.clone(),
        );
        self.server.shared.runtime.spawn(async move {
            let lease = caller.execution_lease();
            let disconnected = async {
                match lease {
                    Some(lease) => lease.closed().await,
                    None => std::future::pending().await,
                }
            };
            tokio::pin!(disconnected);
            // Allow quick refusals and preflights to arrive directly. Release
            // slower calls promptly so the caller can follow or cancel.
            let wait = caller_wait(&request).min(Duration::from_millis(25));
            let result = {
                let mut work = Box::pin(workspaces.answer_call(
                    workspace,
                    &caller,
                    certificate.as_ref(),
                    &request,
                ));
                let answer = async {
                    if let Ok(result) = tokio::time::timeout(wait, &mut work).await {
                        return result;
                    }
                    if let Some(done) = receipt.take() {
                        done.complete(Ok(accepted));
                    }
                    work.await
                };
                tokio::select! {
                    biased;
                    () = stop.notified() => None,
                    () = &mut disconnected => None,
                    result = answer => Some(result),
                }
            };
            drop(request);
            let state = outcome(invocation, result.as_ref());
            let (mut value, refusal) = match result {
                Some(Ok(Answered::Value(value))) => (Some(value), None),
                Some(Err(error)) => (None, Some(error)),
                _ => (None, None),
            };
            let waiting = if receipt.is_none() {
                value.take()
            } else {
                None
            };
            if !host.finished(state.clone(), &stop, waiting) {
                if let Some(done) = receipt {
                    done.complete(Ok(cancelled(invocation).receipt()));
                }
                return;
            }
            if let Some(done) = receipt {
                done.complete(match (refusal, value) {
                    (_, Some(value)) => {
                        Ok(super::invocation_states::succeeded(invocation, value).receipt())
                    }
                    (Some(error), _) => Err(error),
                    _ => Ok(state.receipt()),
                });
            } else if matches!(state.update, InvocationUpdate::Succeeded { .. }) {
                tokio::select! {
                    () = stop.notified() => return,
                    () = &mut disconnected => {},
                    () = tokio::time::sleep(Duration::from_secs(30)) => {},
                }
                host.finished(cancelled(invocation), &stop, None);
            }
        });
        pending
    }
}

fn outcome(
    invocation: InvocationId,
    result: Option<&Result<Answered, ActionCallError>>,
) -> InvocationState {
    match result {
        Some(Ok(Answered::Value(_))) => given(invocation),
        Some(Err(error)) => {
            let message = match error {
                ActionCallError::Refused { reason }
                | ActionCallError::Unavailable { reason }
                | ActionCallError::InvalidRequest { reason } => reason.clone(),
                _ => error.to_string(),
            };
            let error = ActionFailure {
                code: error.code().to_owned(),
                message,
                details: None,
                retryable: false,
            };
            InvocationState::new(invocation, InvocationUpdate::Failed { invocation, error })
        }
        Some(Ok(Answered::Live(_))) | None => cancelled(invocation),
    }
}
