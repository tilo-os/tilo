#[allow(
    clippy::wildcard_imports,
    reason = "one part of the broker module: the shared state, its imports and the other parts reach this through the parent glob"
)]
use super::*;

mod admit;
mod asks;

pub(crate) use asks::{Refusal, asked_facts};

#[derive(Clone, Debug)]
pub struct InvocationEnvelope {
    pub(super) id: u64,
    pub(super) invocation: tilo_actions::InvocationId,
    pub resource: String,
    pub action: String,
    pub(super) argument: Option<String>,
    pub actor: tilo_actions::Actor,
    pub(super) context: Option<tilo_actions::ActionContext>,
    /// The role the invoker holds in the workspace, as this device decided it admitting the call.
    pub(super) role: Option<tilo_actions::policy::Role>,
}

impl InvocationEnvelope {
    /// The context the host set for the invocation: who invoked it, of what
    /// kind, for whom, in which run.
    #[cfg(test)]
    #[must_use]
    pub fn context(&self) -> Option<&tilo_actions::ActionContext> {
        self.context.as_ref()
    }
}

/// The application's terminal answer to a directed invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvocationCompletion {
    pub code: String,
    pub message: String,
}

pub struct InvocationJob {
    pub id: u64,
    pub completion: std::sync::mpsc::Receiver<InvocationCompletion>,
}

/// `answer`, waited for here: a test's view of a host's answer.
#[cfg(test)]
#[track_caller]
pub(crate) fn answered<T>(answer: tilo_actions::remote::Pending<T>) -> T {
    answer
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the host answers")
}

impl AppBrokerState {
    fn awaiting_invocation(&self, running: tilo_actions::InvocationId) -> bool {
        self.pending_invocations.lock().is_ok_and(|calls| {
            !calls
                .values()
                .any(|call| call.update.invocation() == running)
        }) && self.completed_invocations.lock().is_ok_and(|calls| {
            !calls
                .values()
                .any(|(_, update)| update.invocation() == running)
        })
    }

    /// A window can ask about a press over a second connection while the
    /// app's original announcement is still in transit. Wait for that id
    /// to arrive. This does not admit a caller or keep a finished call alive.
    /// The caller must still be checked against the current invocation.
    pub async fn wait_for_invocation(&self, running: tilo_actions::InvocationId) {
        let mut changed = self.invocation_changes();
        loop {
            if !self.awaiting_invocation(running) || changed.changed().await.is_err() {
                return;
            }
        }
    }

    /// Who an invoke an agent's connection makes continuing a running
    /// invocation is admitted for: that invocation's own caller, with their
    /// grants, reaching no further than it ([`Self::child_caller`]). `None`
    /// for any other request; the refusal to answer with when the connection
    /// runs no such invocation. An application's connection is decided by
    /// [`Self::app_request_caller`].
    pub(super) fn continued_caller(
        &self,
        peer_id: u64,
        message: &tilo_actions::remote::RemoteActionMessage,
    ) -> Option<Result<tilo_actions::remote::Caller, Box<tilo_actions::remote::RemoteActionMessage>>>
    {
        let tilo_actions::remote::RemoteActionMessage::Invoke(invoke) = message else {
            return None;
        };
        let running = invoke.on_behalf_of?;
        Some(self.child_caller(peer_id, running).ok_or_else(|| {
            Box::new(tilo_actions::remote::RemoteActionMessage::Receipt(
                tilo_actions::remote::InvocationReceipt {
                    invocation: invoke.invocation,
                    status: tilo_actions::remote::ReceiptStatus::Rejected {
                        error: tilo_actions::remote::ActionCallError::NotPermitted,
                    },
                },
            ))
        }))
    }

    /// Who the invocation `running`, which this broker delivered to a connection of application
    /// `app` in `workspace` and that still runs, was asked by: the caller a step the app takes
    /// for it outside its own connection (a field of its page filled from the vault) is decided
    /// as. An invocation the app made of itself, with no person's press behind it, was asked by
    /// the app alone.
    ///
    /// # Errors
    ///
    /// No such invocation runs, two share its id, it is another app's or another workspace's,
    /// or its caller no longer stands.
    pub(crate) fn running_caller(
        &self,
        app: &str,
        workspace: &str,
        running: tilo_actions::InvocationId,
    ) -> Result<tilo_actions::remote::Caller, String> {
        let (peer_id, original) = self.running_original(app, workspace, running)?;
        if original.through_app_api() {
            return Ok(tilo_actions::remote::Caller::local_app(app).in_workspace(workspace));
        }
        self.continuing_caller(peer_id, running)
            .ok_or_else(|| "whoever asked for this call is no longer admitted".into())
    }

    /// An app's own call on the device's socket, as its connection there asks it. One that
    /// continues an invocation (`on_behalf_of`) delivered to that app in its workspace, and
    /// still running, is that invocation's step: decided as whoever asked for it, reaching no
    /// further than they were admitted to, as a child call on the app's window connection is.
    /// One naming any other invocation is refused, never decided as the app instead. One naming
    /// none, or continuing one the app asked for itself, is the app's own.
    pub(crate) fn app_line_invoke(
        self: &Arc<Self>,
        caller: &tilo_actions::remote::Caller,
        request: &tilo_actions::remote::InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>,
    > {
        let Some(running) = request.on_behalf_of else {
            return self.action_invoke(caller, None, None, request);
        };
        // A window announces a press on its collaboration connection. Its
        // engine can reach this socket first. Wait only for an unseen id.
        // A completed, cancelled or mismatched parent is never retried.
        if self.awaiting_invocation(running) {
            let (reply, answer) = tilo_actions::remote::pending();
            let (state, caller, request) = (Arc::clone(self), caller.clone(), request.clone());
            tilo_rt::part().spawn(async move {
                let delivered = tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    state.wait_for_invocation(running),
                )
                .await;
                if reply.is_abandoned() {
                    return;
                }
                if delivered.is_err() {
                    reply.complete(Err(tilo_actions::remote::ActionCallError::NotPermitted));
                } else if let Err(error) = state.held_launch(&caller) {
                    reply.complete(Err(error));
                } else {
                    action_provider::answer_with(
                        state.continue_app_line(&caller, &request, running),
                        reply,
                    );
                }
            });
            return answer;
        }
        self.continue_app_line(caller, request, running)
    }

    fn continue_app_line(
        self: &Arc<Self>,
        caller: &tilo_actions::remote::Caller,
        request: &tilo_actions::remote::InvokeRequest,
        running: tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>,
    > {
        let continued = match (caller.launched_app(), caller.workspace()) {
            (Some(app), Some(workspace)) => self
                .running_original(app.as_str(), workspace, running)
                .and_then(|(peer_id, original)| {
                    if original.through_app_api() {
                        return Ok(None);
                    }
                    // The step is the app's, taken for whoever asked: it is decided as them
                    // through the app, reaching only what both of them may.
                    let asked = self
                        .child_caller(peer_id, running)
                        .ok_or("whoever asked for this call is no longer admitted")?;
                    let asked = match asked.acting().app() {
                        Some(_) => asked,
                        None => asked.through_app(app.as_str()),
                    };
                    Ok(Some((
                        asked,
                        original.launch_child_caller(request.invocation),
                    )))
                }),
            _ => Err("only an app's own connection continues its invocations".to_owned()),
        };
        match continued {
            Ok(Some((asked, origin))) => {
                // The child belongs to the original caller. A later observe
                // on the app line is the app's alone and cannot see it.
                let admission =
                    self.action_invoke_with_origin(&asked, None, None, Some(&origin), request);
                action_provider::follow_admission(device_host(Arc::clone(self)), asked, admission)
            }
            Ok(None) => self.action_invoke(caller, None, None, request),
            Err(why) => {
                tracing::info!(%why, "an app's call continues no running invocation of its own");
                tilo_actions::remote::Pending::ready(Err(
                    tilo_actions::remote::ActionCallError::NotPermitted,
                ))
            }
        }
    }

    /// The invocation `running` this broker delivered to a connection of application `app` in
    /// `workspace` and that still runs: the connection it was delivered to, and what it was.
    fn running_original(
        &self,
        app: &str,
        workspace: &str,
        running: tilo_actions::InvocationId,
    ) -> Result<
        (
            u64,
            Arc<super::published_invocation::OriginalInvocationData>,
        ),
        String,
    > {
        let matches = self
            .pending_invocations
            .lock()
            .map_err(|_| "invocation registry unavailable")?
            .values()
            .filter(|entry| entry.update.invocation() == running)
            .take(2)
            .map(|entry| {
                let runs_here = entry.cluster_id == workspace
                    && !entry.update.is_terminal()
                    && entry.cancellation_requested_at.is_none();
                (runs_here, entry.peer_id, entry.original.clone())
            })
            .collect::<Vec<_>>();
        let found = match matches.as_slice() {
            [(true, peer_id, Some(original))] => Some((*peer_id, std::sync::Arc::clone(original))),
            _ => None,
        };
        let (peer_id, original) = found.ok_or("no call of the app's that runs asked for this")?;
        if !original.delivered_to(app, workspace) {
            return Err("the call this names is another app's".into());
        }
        Ok((peer_id, original))
    }

    /// The caller of the invocation `running` that this broker delivered to
    /// the connection `peer_id` and that still runs. `None` when the
    /// connection runs no such invocation, two callers share its id, or its
    /// caller no longer stands.
    pub(crate) fn continuing_caller(
        &self,
        peer_id: u64,
        running: tilo_actions::InvocationId,
    ) -> Option<tilo_actions::remote::Caller> {
        self.running_for(peer_id, running).map(|(caller, _)| caller)
    }

    /// Who a request continuing the invocation `running`, which this broker
    /// delivered to the connection `peer_id` and that still runs, is decided
    /// as: its caller, reaching no further than it was admitted to without
    /// being asked for. `None` as [`Self::continuing_caller`].
    pub(crate) fn child_caller(
        &self,
        peer_id: u64,
        running: tilo_actions::InvocationId,
    ) -> Option<tilo_actions::remote::Caller> {
        self.running_for(peer_id, running)
            .map(|(caller, reach)| caller.within(reach))
    }

    /// Who a call application `app` makes in its window on connection `peer_id` for the
    /// invocation `running` is decided as: that invocation's caller ([`Self::child_caller`]). An
    /// agent's step is taken through the app, reaching only what both the agent and the app may;
    /// it is proven by the invocation the agent signed, which the dispatch attaches while that
    /// runs ([`Self::with_served_proof`]).
    pub(super) fn step_caller(
        &self,
        peer_id: u64,
        running: tilo_actions::InvocationId,
        app: &str,
    ) -> Option<tilo_actions::remote::Caller> {
        let asked = self.child_caller(peer_id, running)?;
        let acting = asked.acting();
        Some(if acting.is_agent() && acting.app().is_none() {
            asked.through_app(app)
        } else {
            asked
        })
    }

    /// The current caller of `running` on `peer_id`, and how far it was
    /// admitted to reach.
    pub(super) fn running_for(
        &self,
        peer_id: u64,
        running: tilo_actions::InvocationId,
    ) -> Option<(tilo_actions::remote::Caller, tilo_action_policy::Reach)> {
        // Apis that take the caller's own invocation id can admit two
        // callers' invocations under one id; such an id names nobody.
        let mut matching = self
            .pending_invocations
            .lock()
            .ok()?
            .values()
            .filter(|pending| pending.peer_id == peer_id && pending.update.invocation() == running)
            .map(|pending| (pending.caller.clone(), pending.reach))
            .take(2)
            .collect::<Vec<_>>();
        if matching.len() != 1 {
            return None;
        }
        let (caller, reach) = matching.pop()?;
        Some((caller?.current(self)?, reach))
    }
}

/// Who a running invocation was admitted for, however the API knew them:
/// the caller an edit its effect submits is admitted as.
#[derive(Clone)]
pub(super) enum ContinuingCaller {
    /// Host-admitted native person, revalidated for every continuation.
    NativePerson {
        workspace: String,
        certificate: Box<tilo_user_identity::DeviceCert>,
        time: crate::policy_clock::PolicyTime,
        direct: tilo_actions::remote::Caller,
    },
    /// A caller the API knew directly.
    Caller(tilo_actions::remote::Caller),
    /// A certified caller, its certificate checked again each time.
    Certified {
        caller: Box<VerifiedActionCaller>,
        /// A stricter foreign-device restriction the host kept for them.
        foreign_restriction: bool,
        /// The exact caller the API admitted, with its execution, when it
        /// knew one; it continues only while that execution is live.
        direct: Option<tilo_actions::remote::Caller>,
    },
    /// A person or agent on a connection this host admitted, in a workspace.
    Admitted {
        workspace: String,
        admitted: Box<AdmittedJoinIdentity>,
    },
    /// A shortcut's run on its saver's approval, which is checked again each time.
    Shortcut {
        approval: Box<super::shortcut_approval::ShortcutApproval>,
        direct: tilo_actions::remote::Caller,
    },
}

impl ContinuingCaller {
    pub(super) fn from_origin(origin: &InvocationCaller) -> Self {
        match origin {
            InvocationCaller::NativePerson {
                workspace,
                certificate,
                time,
                ..
            } => Self::NativePerson {
                workspace: workspace.clone(),
                certificate: certificate.clone(),
                time: time.clone(),
                direct: tilo_actions::remote::Caller::local_person(person_id_for_root(
                    certificate.user_public_key,
                ))
                .in_workspace(workspace.clone()),
            },
            InvocationCaller::Certified {
                caller,
                foreign_restriction,
            } => Self::Certified {
                caller: caller.clone(),
                foreign_restriction: *foreign_restriction,
                direct: None,
            },
            InvocationCaller::Local {
                route, admitted, ..
            } => Self::Admitted {
                workspace: route.cluster_id.clone(),
                admitted: admitted.clone(),
            },
            InvocationCaller::Shortcut(approval) => Self::Shortcut {
                direct: approval.caller(),
                approval: approval.clone(),
            },
        }
    }

    /// Who `caller` was admitted as: certified, with the ownership its api
    /// holds, when it holds one.
    pub(super) fn admitted(
        caller: Option<&tilo_actions::remote::Caller>,
        origin: Option<&InvocationCaller>,
    ) -> Option<Self> {
        match (caller, origin) {
            (
                Some(direct),
                Some(InvocationCaller::NativePerson {
                    workspace,
                    certificate,
                    time,
                    ..
                }),
            ) => Some(Self::NativePerson {
                workspace: workspace.clone(),
                certificate: certificate.clone(),
                time: time.clone(),
                direct: direct.clone(),
            }),
            (
                Some(direct),
                Some(InvocationCaller::Certified {
                    caller,
                    foreign_restriction,
                }),
            ) => Some(Self::Certified {
                caller: caller.clone(),
                foreign_restriction: *foreign_restriction,
                direct: Some(direct.clone()),
            }),
            (Some(direct), Some(InvocationCaller::Shortcut(approval))) => Some(Self::Shortcut {
                approval: approval.clone(),
                direct: direct.clone(),
            }),
            (Some(caller), _) => Some(Self::Caller(caller.clone())),
            (None, _) => origin.map(Self::from_origin),
        }
    }

    /// The caller as they stand now: a certified caller whose certificate
    /// no longer verifies, who changed, or whose execution ended, is nobody.
    /// A certified caller keeps their own device, so they stay held to the
    /// foreign-device cap wherever that device does not govern the workspace.
    pub(super) fn current(&self, state: &AppBrokerState) -> Option<tilo_actions::remote::Caller> {
        match self {
            Self::NativePerson {
                workspace,
                certificate,
                time,
                direct,
            } => {
                state.checked_policy_time(Some(time)).ok()?;
                state.current_native_person(workspace, certificate).ok()?;
                (direct.execution_id().is_none() || direct.execution_is_live())
                    .then(|| direct.clone())
            }
            Self::Caller(caller) => Some(caller.clone()),
            Self::Certified {
                caller,
                foreign_restriction,
                direct,
            } => {
                let admitted = state.current_action_caller(caller).ok()?;
                match direct {
                    Some(direct) => (direct.execution_id().is_none() || direct.execution_is_live())
                        .then(|| direct.clone()),
                    None => {
                        Some(admitted.certified_caller(&caller.workspace, *foreign_restriction))
                    }
                }
            }
            Self::Admitted {
                workspace,
                admitted,
            } => Some(admitted.caller(workspace)),
            Self::Shortcut { approval, direct } => {
                state
                    .current_shortcut_approval(
                        approval,
                        approval.workspace(),
                        BrokerActor::for_caller(direct).actor(),
                    )
                    .ok()?;
                (direct.execution_id().is_none() || direct.execution_is_live())
                    .then(|| direct.clone())
            }
        }
    }
}

impl InvocationEnvelope {
    /// The invocation as the app receives it on the collaboration wire.
    pub(super) fn on_wire(self) -> Result<runtime_collab::wire::Invocation, BrokerError> {
        Ok(runtime_collab::wire::Invocation {
            id: self.id,
            invocation: *self.invocation.0.as_bytes(),
            resource: self.resource,
            action: self.action,
            argument: self.argument,
            actor: self.actor,
            context: self
                .context
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|error| BrokerError::failed(error.to_string()))?,
            // The context's JSON leaves out what the person typed: it goes beside it, to this
            // app alone, from the approve the asked record handed back in memory.
            typed: runtime_collab::wire::Typed(
                self.context
                    .as_ref()
                    .and_then(|context| context.approval.as_ref())
                    .map(|approval| approval.typed.clone())
                    .unwrap_or_default(),
            ),
            role: self.role,
        })
    }
}

impl AppBrokerState {
    pub(super) fn publish_pending_activity(
        &self,
        pending: &PendingInvocation,
        update: &tilo_actions::InvocationUpdate,
    ) {
        if pending.cancellation_requested_at.is_some() && !update.is_terminal() {
            self.execution_activity.publish_status(
                pending.activity.as_ref(),
                ExecutionStatus::CancellationRequested,
            );
        } else {
            self.publish_activity(pending.activity.as_ref(), update);
        }
    }

    fn complete_successful_read(
        &self,
        pending: &PendingInvocation,
        update: &tilo_actions::InvocationUpdate,
    ) {
        if matches!(update, tilo_actions::InvocationUpdate::Succeeded { .. })
            && let Some(attempt) = &pending.read_attempt
            && let Some(records) = self.invocations.get()
        {
            records.completed_read(&update.invocation(), attempt);
        }
    }

    #[expect(
        clippy::significant_drop_tightening,
        reason = "the pending entry borrows the registry until it is staged; the lint misreads the borrow"
    )]
    pub(super) async fn apply_invocation_update(
        self: &Arc<Self>,
        peer_id: u64,
        id: u64,
        update: tilo_actions::InvocationUpdate,
        identity: Option<(CrdtRoute, AdmittedJoinIdentity)>,
    ) -> Result<(), BrokerError> {
        let state = self;
        // Copy only the local routing key before awaiting; never hold the registry lock across the owner turn.
        let owner_workspace = state
            .pending_invocations
            .lock()
            .map_err(|_| BrokerError::failed("invocation registry unavailable".into()))?
            .get(&id)
            .map(|pending| pending.cluster_id.clone());
        let requires_owner = state.durable_owner_required
            || owner_workspace
                .as_ref()
                .is_some_and(|workspace| state.publisher.records_effects_for(workspace));
        let _owner_order = if requires_owner {
            Some(state.owner_commit_order.lock().await)
        } else {
            None
        };
        if requires_owner && let Some((route, identity)) = &identity {
            state.revalidate_admission(route, identity)?;
        }
        let (staged, update, next_sequence) = {
            let registry = state
                .pending_invocations
                .lock()
                .map_err(|_| BrokerError::failed("invocation registry unavailable".into()))?;
            let pending = registry
                .get(&id)
                .filter(|pending| pending.peer_id == peer_id)
                .ok_or_else(|| BrokerError::failed("unknown invocation id".into()))?;
            let mut update = invocation_update::conform_to_contract(pending, update);
            // What the app says is its own: a failure it claims in a code only this device's
            // check of the caller answers with is the app's refusal.
            update.as_providers();
            let next_sequence = invocation_update::validate_invocation_update(pending, &update)?;
            (pending.clone(), update, next_sequence)
        };
        state
            .commit_effect_before_terminal(&staged, &update)
            .await?;
        if requires_owner && let Some((route, identity)) = &identity {
            state.revalidate_admission(route, identity)?;
        }
        state
            .settle_definite_outcome(peer_id, id, &staged.update, &update)
            .await?;
        let mut registry = state
            .pending_invocations
            .lock()
            .map_err(|_| BrokerError::failed("invocation registry unavailable".into()))?;
        let pending = registry
            .get_mut(&id)
            .filter(|pending| pending.peer_id == peer_id && pending.update == staged.update)
            .ok_or_else(|| {
                BrokerError::failed("invocation changed while committing; outcome unknown".into())
            })?;
        pending.last_activity = tilo_clock::now();
        pending.last_sequence = next_sequence;
        pending.update = update.clone();
        state.complete_successful_read(pending, &update);
        state.publish_pending_activity(pending, &update);
        state.invocation_changed();
        if update.is_terminal() {
            let completion = match &update {
                tilo_actions::InvocationUpdate::Succeeded { .. } => InvocationCompletion {
                    code: String::new(),
                    message: String::new(),
                },
                tilo_actions::InvocationUpdate::Failed { error, .. } => InvocationCompletion {
                    code: error.code.clone(),
                    message: error.message.clone(),
                },
                tilo_actions::InvocationUpdate::Cancelled { message, .. } => InvocationCompletion {
                    code: "action_cancelled".into(),
                    message: message.clone().unwrap_or_default(),
                },
                _ => {
                    return Err(BrokerError::failed(
                        "nonterminal invocation reached terminal handling".into(),
                    ));
                }
            };
            let pending = registry
                .remove(&id)
                .ok_or_else(|| BrokerError::failed("unknown invocation id".into()))?;
            // Retire it before releasing the registry: a waiter woken by the
            // change above must find it pending or completed, never neither.
            state.record_completion(id, pending.completion_owner(), update.clone());
            // What the app wrote for it may still be on its way: an app saves what an action
            // changed after it answers, and that save is this invocation's change. Its route may
            // name it until those changes land, or the route closes.
            state.keep_served(
                pending.peer_id,
                pending.update.invocation(),
                acting_of(&pending),
            );
            drop(registry);
            if let Ok(mut requests) = state.cancellation_requests.lock() {
                requests.remove(&id);
            }
            let _ = pending.tx.send(completion);
        } else {
            drop(registry);
        }
        Ok(())
    }
}

impl AppBrokerState {
    pub(super) fn start_invocation_confirmed_for_origin(
        &self,
        peer_id: u64,
        resource: &str,
        action: &str,
        inputs: InvocationInputs<'_>,
        origin: Option<InvocationCaller>,
    ) -> Result<StagedJob, Refusal> {
        let offered = self
            .publishers
            .surfaces
            .lock()
            .ok()
            .and_then(|surfaces| surfaces.get(&peer_id).cloned())
            .and_then(|surface| {
                let action = surface
                    .actions
                    .iter()
                    .find(|candidate| {
                        candidate.address.resource == resource && candidate.address.action == action
                    })
                    .cloned()?;
                Some((surface, action))
            })
            .ok_or_else(|| "the application no longer publishes that action".to_string())?;
        let _admission = self
            .admission_lock
            .lock()
            .map_err(|_| "invocation admission unavailable")?;
        self.dispatch_invocation_from_offered_owned(
            peer_id,
            offered,
            inputs,
            AdmissionProvenance {
                revision: None,
                origin,
                retained_time: None,
            },
        )
    }
    pub(super) fn dispatch_invocation_from_offered_owned(
        &self,
        peer_id: u64,
        offered: (PublishedSurface, ActionDescriptor),
        inputs: InvocationInputs<'_>,
        provenance: AdmissionProvenance<'_>,
    ) -> Result<StagedJob, Refusal> {
        self.admit_invocation_from_offered_owned(peer_id, offered, inputs, provenance)
    }
    /// The intent an admission of `offered` is recorded with: the exact
    /// request the caller asked for, and everything that decides it. Built
    /// once, so a repeated invocation is compared with what was admitted.
    pub(super) fn invocation_intent(
        offered: &(PublishedSurface, ActionDescriptor),
        inputs: IntentInputs<'_>,
    ) -> serde_json::Value {
        let IntentInputs {
            peer_id,
            actor,
            argument,
            revision,
            original_request,
            receipt_context,
            public_context,
        } = inputs;
        let mut request = serde_json::json!({
            "peer_id": peer_id, "app_id": offered.0.app_id, "document_id": offered.0.route.document_id,
            "resource": offered.1.address.resource, "action": offered.1.address.action, "argument": argument,
            "original_request": original_request,
        });
        // A device-only page's label, signed call, selection and approval can all contain
        // page text. The journal binds the complete context in its existing request digest.
        // Only the identity of the action is needed to verify a recovered effect receipt.
        if public_context.is_some()
            && let serde_json::Value::Object(fields) = &mut request
        {
            fields.insert(
                "receipt_context".to_owned(),
                serde_json::json!(receipt_context),
            );
        }
        let mut intent = serde_json::json!({ "request": request,
            "contract": offered.1.contract, "operation_kind": offered.1.kind,
            "context": public_context.unwrap_or(receipt_context), "actor": actor.actor(), "app_id": offered.0.app_id,
            "document_id": offered.0.route.document_id,
            "resource": offered.1.address.resource, "resource_kind": offered.1.resource_kind,
            "action": offered.1.address.action, "revision": revision });
        if public_context.is_some()
            && let serde_json::Value::Object(fields) = &mut intent
        {
            fields.insert(tilo_invocation_journal::DEVICE_ONLY.to_owned(), true.into());
        }
        intent
    }
    /// What `record`'s invocation is answered with when it is asked for
    /// again: its retained outcome, on a fresh local handle, with nothing
    /// delivered and nothing admitted.
    pub(super) fn retained_answer(&self, record: &DurableInvocation) -> StagedJob {
        self.record_completion(
            record.wire_id,
            record.key.owner.clone(),
            record.update.clone(),
        );
        let (_sent, completion) = std::sync::mpsc::channel();
        StagedJob {
            admitted: tilo_invocation_journal::Durable::settled(),
            start: Admitted::Reported(InvocationJob {
                id: record.wire_id,
                completion,
            }),
        }
    }
    /// Retire only this run's transient presence, preserving its pending jobs.
    pub fn retire_execution(&self, caller: &tilo_actions::remote::Caller) {
        caller.retire_execution();
        self.live_views.retire(caller);
        if let Ok(mut pending) = self.pending_invocations.lock() {
            for invocation in pending.values_mut() {
                if invocation
                    .activity
                    .as_ref()
                    .is_some_and(|target| target.belongs_to(caller))
                {
                    self.execution_activity
                        .publish_status(invocation.activity.as_ref(), ExecutionStatus::Ended);
                    if let Some(target) = &mut invocation.activity {
                        target.retire_scope();
                    }
                }
            }
        }
    }
    /// Observe subsequent broker execution events without scheduling app work.
    /// Report an invocation's progress on the observation bus, and in the
    /// view it runs in for an actor that view does not already show: an
    /// agent, an app, someone acting for a person, a person on another
    /// device. Nothing is performed out of sight; the view names who acts.
    pub(super) fn publish_activity(
        &self,
        target: Option<&ActivityTarget>,
        update: &tilo_actions::InvocationUpdate,
    ) {
        self.execution_activity.publish(target, update);
        let Some((target, shown)) = target.and_then(|target| Some((target, target.shown()?)))
        else {
            return;
        };
        let phase = match update {
            tilo_actions::InvocationUpdate::Accepted { .. }
            | tilo_actions::InvocationUpdate::Progress { .. }
            | tilo_actions::InvocationUpdate::Item { .. } => {
                tilo_actions::InteractionPhase::Applying
            }
            tilo_actions::InvocationUpdate::Succeeded { .. } => {
                tilo_actions::InteractionPhase::Committed
            }
            tilo_actions::InvocationUpdate::Failed { error, .. } => {
                tilo_actions::InteractionPhase::Failed {
                    code: Some(error.code.clone()),
                    message: error.message.clone(),
                }
            }
            tilo_actions::InvocationUpdate::Cancelled { .. } => {
                tilo_actions::InteractionPhase::Cancelled { message: None }
            }
        };
        // What it wrote is known once it applied: the characters, or the item it made, where
        // they landed, rather than the place it named.
        let landed = match update {
            tilo_actions::InvocationUpdate::Succeeded { output, .. } => shown.landed(output),
            _ => None,
        };
        let shown = landed.as_ref().unwrap_or(shown);
        self.publish_interaction(target.route(), shown, update.invocation(), phase);
    }
    /// Show `shown` in the view `route` names, in `phase` of `invocation`.
    pub(super) fn publish_interaction(
        &self,
        route: &CrdtRoute,
        shown: &execution_activity::ShownActor,
        invocation: tilo_actions::InvocationId,
        phase: tilo_actions::InteractionPhase,
    ) {
        let sequence = shown
            .sequence
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .saturating_add(1);
        let interaction = tilo_actions::SemanticInteraction {
            version: tilo_actions::INTERACTION_VERSION,
            invocation,
            sequence,
            actor: shown.actor.clone(),
            phase,
            action: shown.action.clone(),
            resource: shown.resource.clone(),
            anchor: shown.anchor.clone(),
            group: shown.group.clone(),
        };
        if interaction.validate().is_err() {
            return;
        }
        let Some(member) = shown
            .actor
            .members()
            .first()
            .map(|member| (*member).clone())
        else {
            return;
        };
        let key = PresenceKey::resource(&route.app_id, &shown.key.0, &shown.key.1);
        let payload = PresencePayload::Interaction(Box::new(interaction));
        if let Some(fanout) = self.fanout.upgrade() {
            // No connection is peer 0: the view the action runs in sees it too, and the
            // device's live presence says it where the shell's own words go.
            fanout.said(&member, key, payload, 0, route);
        }
    }
    /// The fixed 256-event buffer reports `Lagged` rather than concealing loss;
    /// consumers must clear stale presence on lag/closure. Dropping a receiver
    /// changes neither sessions nor app state. This is host-local provenance,
    /// not a substitute for authenticated transport or current workspace authority.
    #[must_use]
    pub fn subscribe_execution_activity(
        &self,
    ) -> tokio::sync::broadcast::Receiver<Arc<ExecutionActivity>> {
        self.execution_activity.subscribe()
    }
    /// Record that a pending or completed invocation changed, waking every
    /// [`Self::invocation_changes`] waiter.
    #[track_caller]
    pub(super) fn invocation_changed(&self) {
        self.invocation_generation
            .send_modify(|generation| *generation = generation.wrapping_add(1));
        tracing::debug!(
            target: "tilo::publications",
            generation = *self.invocation_generation.borrow(),
            cause = %std::panic::Location::caller(),
            "invocation statuses changed"
        );
    }
    /// A receiver that sees every later invocation change; what it has seen
    /// so far counts as seen.
    pub(crate) fn invocation_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.invocation_generation.subscribe()
    }
    /// What the windows here hold, as a generation that changes exactly when
    /// they do: what the device's daemon publishes.
    #[must_use]
    pub fn windows_generation(&self) -> u64 {
        *self.window_generation.borrow()
    }
    /// Record that what the windows here hold changed, waking every
    /// [`Self::window_changes`] waiter.
    pub(super) fn windows_changed(&self) {
        self.window_generation
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }
    /// A receiver that sees every later change of what the windows here hold;
    /// what it has seen so far counts as seen.
    #[must_use]
    pub fn window_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.window_generation.subscribe()
    }
    /// Whether job `id`'s action declares untrusted content.
    pub fn untrusted_job(&self, id: u64) -> bool {
        self.untrusted_jobs
            .lock()
            .is_ok_and(|untrusted| untrusted.contains(&id))
    }
    pub fn invocation_status(&self, id: u64) -> Option<tilo_actions::InvocationUpdate> {
        self.expire_stale_invocations();
        if let Some(update) = self.live_views.status(id, None) {
            return Some(update);
        }
        self.pending_invocations
            .lock()
            .ok()
            .and_then(|pending| pending.get(&id).map(|job| job.update.clone()))
            .or_else(|| {
                self.completed_invocations
                    .lock()
                    .ok()
                    .and_then(|jobs| jobs.get(&id).map(|(_, update)| update.clone()))
            })
    }
    pub fn invocation_statuses(
        &self,
        actor: &tilo_member_types::Actor,
    ) -> Vec<(u64, tilo_actions::InvocationUpdate)> {
        self.invocation_statuses_for_owner(&InvocationOwner::Local {
            actor: actor.clone(),
        })
    }
    pub(super) fn invocation_statuses_for_owner<'a>(
        &self,
        owner: impl Into<Asking<'a>>,
    ) -> Vec<(u64, tilo_actions::InvocationUpdate)> {
        let owner = owner.into();
        self.expire_stale_invocations();
        let mut jobs = self
            .pending_invocations
            .lock()
            .map(|pending| {
                pending
                    .iter()
                    .filter(|(_, job)| may_cancel(&job.owner, owner))
                    .map(|(id, job)| (*id, job.update.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if let Ok(completed) = self.completed_invocations.lock() {
            jobs.extend(
                completed
                    .iter()
                    .filter(|(_, (retained, _))| may_cancel(retained, owner))
                    .map(|(id, (_, update))| (*id, update.clone())),
            );
        }
        jobs.sort_by_key(|(id, _)| *id);
        jobs
    }
    /// Request cooperative cancellation for an actor-owned invocation.
    pub(crate) fn request_cancellation(
        &self,
        id: u64,
        actor: &tilo_member_types::Actor,
    ) -> Result<tilo_invocation_journal::Durable, String> {
        self.request_cancellation_for_owner(
            id,
            &InvocationOwner::Local {
                actor: actor.clone(),
            },
        )
    }
    /// Ask invocation `id`'s application to stop, for the caller that started it: one the
    /// caller's own record of its invocations names, so it asks as the owner the invocation
    /// was admitted under (an agent's session, not only the actor it acts as).
    pub(crate) fn request_cancellation_by_starter(
        &self,
        id: u64,
    ) -> Result<tilo_invocation_journal::Durable, String> {
        let owner = self
            .pending_invocations
            .lock()
            .ok()
            .and_then(|pending| pending.get(&id).map(|job| job.owner.clone()))
            .ok_or_else(|| NOT_RUNNING.to_string())?;
        self.request_cancellation_for_owner(id, &owner)
    }
    /// Ask invocation `id`'s application to stop, for `owner`. The asker is
    /// answered once the returned write resolves.
    pub(super) fn request_cancellation_for_owner<'a>(
        &self,
        id: u64,
        owner: impl Into<Asking<'a>>,
    ) -> Result<tilo_invocation_journal::Durable, String> {
        let owner = owner.into();
        self.expire_stale_invocations();
        if let Some(cancelled) = self.live_views.cancel(id, Some(owner.owner())) {
            return cancelled.map(|()| tilo_invocation_journal::Durable::settled());
        }
        // A host step that declared itself cancellable stops on its own flag, and answers as
        // cancelled when it does. Such a step keeps no pending invocation of its own.
        if let Some(asked_by) = self.host_step_owner(id) {
            if !may_cancel(&asked_by, owner) {
                return Err(NOT_RUNNING.into());
            }
            if self.stop_host_step(id) {
                return Ok(tilo_invocation_journal::Durable::settled());
            }
        }
        let mut pending = self
            .pending_invocations
            .lock()
            .map_err(|_| "the invocation registry is unavailable".to_string())?;
        let job = pending.get(&id).ok_or_else(|| NOT_RUNNING.to_string())?;
        if !may_cancel(&job.owner, owner) {
            return Err(NOT_RUNNING.into());
        }
        let waits = self.waits_on_cancellable_step(job);
        if !job.cancellable && !waits {
            return Err("the action did not declare cooperative cancellation".into());
        }
        let job = pending
            .get_mut(&id)
            .ok_or_else(|| "the invocation is not running".to_string())?;
        // An action that waits on a step that can be stopped can be stopped through it: it is
        // asked to, and may answer that it was.
        job.cancellable = true;
        let durable = self.persist_cancellation(job)?;
        if job.cancellation_requested_at.is_none() {
            job.cancellation_requested_at = Some(tilo_clock::now());
            self.execution_activity.publish_status(
                job.activity.as_ref(),
                ExecutionStatus::CancellationRequested,
            );
            self.invocation_changed();
        }
        drop(pending);
        self.cancellation_requests
            .lock()
            .map_err(|_| "the cancellation registry is unavailable".to_string())?
            .insert(id);
        Ok(durable)
    }
    pub fn can_cancel(&self, id: u64, actor: &tilo_member_types::Actor) -> bool {
        self.can_cancel_for_owner(
            id,
            &InvocationOwner::Local {
                actor: actor.clone(),
            },
        )
    }
    pub(super) fn can_cancel_for_owner<'a>(&self, id: u64, owner: impl Into<Asking<'a>>) -> bool {
        let owner = owner.into();
        self.expire_stale_invocations();
        self.pending_invocations
            .lock()
            .ok()
            .and_then(|pending| {
                pending.get(&id).map(|job| {
                    may_cancel(&job.owner, owner)
                        && (job.cancellable || self.waits_on_cancellable_step(job))
                })
            })
            .unwrap_or(false)
    }
    /// Whether `job` waits on a host step that declared itself cancellable, one a call its app
    /// made as its step: an action is cancellable while it awaits such a step, and its cancel,
    /// which its app passes on to the calls it waits on, stops that step. This is the one rule
    /// for every action in every language: no action opts in to being stopped.
    fn waits_on_cancellable_step(&self, job: &PendingInvocation) -> bool {
        self.host_step_stops.lock().is_ok_and(|stops| {
            stops
                .values()
                .any(|step| step.continues.as_ref().is_some_and(|of| of.is(job)))
        })
    }
    /// Ask the job `workspace` runs under `invocation` to stop, for `asker`, whoever started it:
    /// the job is found by its full key, then [`may_cancel`] decides. A job that is not the
    /// asker's to stop reads as no job at all, so asking says nothing about whether it exists;
    /// so does an id two apps' jobs in the workspace share, which names neither.
    pub(super) fn cancel_by_key(
        &self,
        workspace: &str,
        invocation: tilo_actions::InvocationId,
        asker: Asking<'_>,
    ) -> Result<tilo_invocation_journal::Durable, tilo_actions::remote::ActionCallError> {
        use tilo_actions::remote::ActionCallError;
        self.expire_stale_invocations();
        let named = |key: &JobKey| key.workspace == workspace && key.invocation == invocation;
        let mut found: Vec<(u64, JobKey, InvocationOwner)> = self
            .pending_invocations
            .lock()
            .map(|pending| {
                pending
                    .iter()
                    .filter_map(|(id, job)| Some((*id, job.key()?, job.owner.clone())))
                    .filter(|(_, key, _)| named(key))
                    .collect()
            })
            .unwrap_or_default();
        if let Ok(stops) = self.host_step_stops.lock() {
            found.extend(
                stops
                    .iter()
                    .filter(|(_, step)| named(&step.key))
                    .map(|(id, step)| (*id, step.key.clone(), step.owner.clone())),
            );
        }
        let [(job, _, owner)] = found.as_slice() else {
            return Err(ActionCallError::UnknownInvocation);
        };
        if !may_cancel(owner, asker) {
            return Err(ActionCallError::UnknownInvocation);
        }
        self.request_cancellation_for_owner(*job, asker)
            .map_err(|reason| ActionCallError::NotCancellable { reason })
    }
    /// Who asked for host step `id`, while it is a cancellable one that runs.
    fn host_step_owner(&self, id: u64) -> Option<InvocationOwner> {
        self.host_step_stops
            .lock()
            .ok()
            .and_then(|stops| stops.get(&id).map(|step| step.owner.clone()))
    }
    pub(super) fn disconnect_device_media(&self, peer_id: u64) {
        if let Some(media) = self.services.call_media.as_ref() {
            media.disconnect(peer_id);
        }
        if let Some(output) = self.services.audio_output.as_ref() {
            output.disconnect(peer_id);
        }
    }
    /// What `peer_id` published ends, before it is withdrawn: remember the app and workspace it
    /// published, so a call still naming it on that app's records reaches the app rather than a
    /// connection that takes nothing.
    pub(super) fn note_closed_connection(&self, peer_id: u64) {
        if let Ok(surfaces) = self.publishers.surfaces.lock()
            && let Some(surface) = surfaces.get(&peer_id)
        {
            self.launchable.note_closed(surface);
        }
    }

    /// A connection ended: every route it held is withdrawn, then what the
    /// connection itself owned.
    pub(super) fn remove_connection(&self, peer_id: u64) {
        let holds = self.connection_holds(peer_id);
        self.drop_saves_of(&holds);
        for hold in holds {
            self.withdraw_route_hold(hold);
        }
        self.launch_disconnected(peer_id);
        self.forget_windows_of(peer_id);
        self.disconnect_device_media(peer_id);
        self.disconnect_file_transfers(peer_id);
        if let Ok(mut children) = self.child_calls.lock() {
            children.retain(|(peer, _), _| *peer != peer_id);
        }
    }

    /// Keep that the connection `peer_id` made the call `invocation` as `caller`, inside an
    /// invocation delivered to it: it follows and cancels the call as that caller
    /// ([`Self::child_call`]). What it keeps of calls that ended goes with the next one.
    pub(super) fn made_child_call(
        &self,
        peer_id: u64,
        invocation: tilo_actions::InvocationId,
        caller: &tilo_actions::remote::Caller,
    ) {
        let Ok(mut children) = self.child_calls.lock() else {
            return;
        };
        children
            .retain(|(peer, call), kept| *peer != peer_id || self.remote_job(kept, call).is_some());
        children.insert((peer_id, invocation), caller.clone());
    }

    /// The caller the connection `peer_id` follows or cancels a call it made inside an
    /// invocation delivered to it as, when `message` follows or cancels one.
    pub(super) fn child_call(
        &self,
        peer_id: u64,
        message: &tilo_actions::remote::RemoteActionMessage,
    ) -> Option<tilo_actions::remote::Caller> {
        let (tilo_actions::remote::RemoteActionMessage::Observe { invocation, .. }
        | tilo_actions::remote::RemoteActionMessage::Cancel { invocation }) = message
        else {
            return None;
        };
        self.child_calls
            .lock()
            .ok()?
            .get(&(peer_id, *invocation))
            .cloned()
    }
    /// One route hold ended ([`route_holds`]): withdraw what it published
    /// and worked as there, and fail what was still pending on it.
    pub(super) fn withdraw_route_hold(&self, peer_id: u64) {
        // What it published leaves with it: a call still naming it reaches the app it was.
        self.note_closed_connection(peer_id);
        self.release_route_hold(peer_id);
        if let Ok(mut directories) = self.canonical_directories.lock() {
            directories.remove(peer_id);
        }
        // Withdraw provenance before any stale surface can be observed during cleanup.
        match self.host_workers.lock() {
            Ok(mut workers) => workers.remove(peer_id),
            Err(poisoned) => poisoned.into_inner().remove(peer_id),
        }
        if let Ok(mut tables) = self.surface_tables.lock() {
            tables.remove(&peer_id);
        }
        if let Ok(mut surfaces) = self.publishers.surfaces.lock()
            && surfaces.remove(&peer_id).is_some()
        {
            self.surfaces_changed();
        }
        if let Ok(mut roots) = self.action_directory_roots.lock() {
            roots.remove(&peer_id);
        }
        self.refresh_action_directory_root_snapshot();
        self.end_invocations(peer_id);
    }
    /// `peer_id` went away: its invocation stream ends, and each invocation
    /// still pending on it fails, or its outcome is unknown where it was
    /// journaled.
    pub(super) fn end_invocations(&self, peer_id: u64) {
        if let Ok(mut capabilities) = self.stable_invocation_subscribers.lock() {
            capabilities.remove(&peer_id);
        }
        // Its route is gone: what it answered answers for no change after it.
        if let Ok(mut served) = self.served_invocations.lock() {
            served.remove(&peer_id);
        }
        // A call asking what it offers now is answered as no: the app is gone, not slow. The
        // registry is let go of before they answer, which may ask another app in turn.
        let ended = self
            .pending_describes
            .lock()
            .ok()
            .and_then(|mut pending| pending.remove(&peer_id))
            .unwrap_or_default();
        for ask in ended {
            if let Some(completer) = ask.lock().ok().and_then(|mut ask| ask.take()) {
                completer.complete(None);
            }
        }
        // Gone already when its app ended the stream as it closed.
        let ended_by_app = !self
            .publishers
            .streams
            .lock()
            .is_ok_and(|mut subscribers| subscribers.remove(&peer_id).is_some());
        if !ended_by_app {
            self.publishers.streams_changed();
        }
        self.withdraw_local_questions(peer_id);
        let unfinished: Vec<(u64, PendingInvocation)> = {
            let Ok(mut pending) = self.pending_invocations.lock() else {
                return;
            };
            let ids = pending
                .iter()
                .filter_map(|(id, invocation)| {
                    (invocation.peer_id == peer_id && !self.committing(*id)).then_some(*id)
                })
                .collect::<Vec<_>>();
            ids.into_iter()
                .filter_map(|id| pending.remove(&id).map(|invocation| (id, invocation)))
                .collect()
        };
        for (id, invocation) in unfinished {
            tracing::warn!(
                peer_id,
                id,
                ended_by_app,
                update = ?(!invocation.device_only).then_some(&invocation.update),
                "collaboration broker: an application went away holding an invocation it never answered"
            );
            self.answer_unfinished(
                id,
                &invocation,
                "application disconnected before completing the action",
                "application outcome unknown after disconnect",
            );
        }
    }
    /// Answer `invocation`, taken out of the pending registry unfinished:
    /// an unjournaled one fails with `failed`, a journaled one's outcome is
    /// unknown, said as `unknown`.
    pub(super) fn answer_unfinished(
        &self,
        id: u64,
        invocation: &PendingInvocation,
        failed: &str,
        unknown: &str,
    ) {
        invocation.cancellation_fence.store(true, Ordering::Release);
        let (update, completion) = if invocation.journal_key.is_some() {
            (
                tilo_invocation_journal::unknown(invocation.update.invocation()),
                InvocationCompletion {
                    code: "action_outcome_unknown".into(),
                    message: unknown.into(),
                },
            )
        } else {
            (
                tilo_actions::InvocationUpdate::Failed {
                    invocation: invocation.update.invocation(),
                    error: tilo_actions::ActionFailure {
                        code: "action_failed".into(),
                        message: failed.into(),
                        details: None,
                        retryable: invocation.retryable_on_disconnect,
                    },
                },
                InvocationCompletion {
                    code: "action_failed".into(),
                    message: failed.into(),
                },
            )
        };
        if self.persist_uncertain_outcome(invocation, &update).is_err() {
            // Its uncertainty is not durable either: its asker still hears
            // that no outcome comes, rather than waiting on nobody.
            self.execution_activity.publish_status(
                invocation.activity.as_ref(),
                ExecutionStatus::OutcomeUnknown,
            );
            let _ = invocation.tx.send(InvocationCompletion {
                code: "action_outcome_unknown".into(),
                message: unknown.into(),
            });
            return;
        }
        self.publish_activity(invocation.activity.as_ref(), &update);
        self.record_completion(id, invocation.completion_owner(), update);
        if let Ok(mut requests) = self.cancellation_requests.lock() {
            requests.remove(&id);
        }
        let _ = invocation.tx.send(completion);
    }
    pub(super) fn disconnect_file_transfers(&self, peer_id: u64) {
        if let Some(service) = self.services.browser_service_sessions.as_ref() {
            service.disconnect(peer_id);
        }
        if let Some(clipboard) = self.services.file_clipboard.as_ref() {
            clipboard.disconnect(peer_id);
        }
    }
}

/// Why a cancel is refused: the invocation does not run, or it is not the asker's to stop. The
/// two read the same, so asking says nothing about an invocation that is someone else's.
pub(super) const NOT_RUNNING: &str = "the invocation is not running";

/// Who asks to cancel an invocation, or to see it.
#[derive(Clone, Copy)]
pub(super) enum Asking<'a> {
    /// Whoever presents this owner: an app's connection, an actor named by the device's own
    /// shell, a shortcut's unattended run acting as its person. Only what it started is its own.
    As(&'a InvocationOwner),
    /// A person's own certified session or connection, as the owner its admission retains (the
    /// person, certified on one of their devices): what it started, and what an agent of the
    /// person runs, on any of their devices, whose runs they can always stop.
    Session(&'a InvocationOwner),
}

impl<'a> From<&'a InvocationOwner> for Asking<'a> {
    fn from(owner: &'a InvocationOwner) -> Self {
        Self::As(owner)
    }
}

impl Asking<'_> {
    const fn owner(&self) -> &InvocationOwner {
        match self {
            Self::As(owner) | Self::Session(owner) => owner,
        }
    }
}

/// Whether `asker` may cancel an invocation `owner` started: the invoker itself, or, from the
/// person's own certified session, the person an agent of theirs runs it for. Nobody else: not
/// another agent of the same person, not an app, not another member of the workspace, and not
/// a run that only acts as the person, such as a shortcut's unattended run.
fn may_cancel(owner: &InvocationOwner, asker: Asking<'_>) -> bool {
    match asker {
        Asking::As(asking) => owner == asking,
        Asking::Session(asking) => {
            owner == asking
                || matches!(
                    (owner, asking),
                    (
                        InvocationOwner::AuthenticatedLocal {
                            root: started,
                            agent: Some(_),
                            ..
                        },
                        InvocationOwner::Certified { root: person, .. },
                    ) if started == person
                )
        }
    }
}
