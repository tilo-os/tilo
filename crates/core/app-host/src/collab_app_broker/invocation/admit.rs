#[allow(
    clippy::wildcard_imports,
    reason = "one part of the broker module: the shared state, its imports and the other parts reach this through the parent glob"
)]
use super::*;

impl AppBrokerState {
    /// Shared semantic admission for a freshly offered live action.
    #[expect(
        clippy::too_many_lines,
        reason = "a freshly offered live action and its durable identity are consumed into one admission while all checks remain atomic"
    )]
    pub(in crate::collab_app_broker) fn admit_invocation_from_offered_owned(
        &self,
        peer_id: u64,
        offered: (PublishedSurface, ActionDescriptor),
        inputs: InvocationInputs<'_>,
        provenance: AdmissionProvenance<'_>,
    ) -> Result<StagedJob, super::asks::Refusal> {
        let InvocationInputs {
            original_request,
            requested,
            caller,
            execution,
            argument,
            actor,
            confirmation_token,
            context,
        } = inputs;
        let AdmissionProvenance {
            revision,
            origin,
            retained_time,
        } = provenance;
        let continuing = ContinuingCaller::admitted(caller, origin.as_ref());
        let the_persons_press = origin
            .as_ref()
            .is_some_and(InvocationCaller::the_persons_press);
        let owner = self.invocation_owner(origin.as_ref(), &offered.0.route.cluster_id, actor)?;
        owner.validate()?;
        let session = self.agent_session_of(caller, &offered.0.route.cluster_id);
        // Use the installed package and the resolved action. A window can also
        // answer about its page through the root, history and other resources.
        let device_only =
            super::super::app_asks::on_this_device(&offered.0.app_id, &offered.1.resource_kind);
        let device = self
            .certificate_authority
            .get()
            .and_then(|authority| authority.device());
        let page_window =
            device_only || tilo_desktop_model::window_share::page_window(&offered.0.app_id);
        let page_origin = if page_window {
            invoker::page_origin(caller, origin.as_ref(), device)?
        } else {
            None
        };
        // Never trust an envelope's invoker: the host sets it.
        // A direct person may have sent no context to carry their device.
        let context = invoker::host_set_invoker(
            context.or_else(|| {
                page_origin
                    .as_ref()
                    .map(|_| tilo_actions::ActionContext::default())
            }),
            original_request,
            actor,
            caller,
            execution.as_ref(),
        )?;
        let context = invoker::holding_connection(context, (actor, caller), &offered.0.app_id);
        let context = invoker::working_from(
            context,
            match &session {
                Some(Ok(going)) => going.origin.as_ref(),
                _ => page_origin.as_ref(),
            },
        );
        // The person's own call that their press on the shell's own surfaces made (a palette's
        // row, a menu's item, a shortcut's key) runs as their act in the app it reaches, as a press
        // in its window does: only the attestation this host holds says so, never a caller's
        // context.
        let pressed = requested
            .zip(actor.actor().person_id())
            .is_some_and(|(invocation, person)| self.pressed_call(invocation, person));
        let context = match (context, pressed) {
            (None, false) => None,
            (context, pressed) => Some(tilo_actions::ActionContext {
                pressed,
                ..context.unwrap_or_default()
            }),
        };
        // The device that carries the call out is this host's own, never one a caller named.
        let context = context.map(|context| match device {
            Some(device) => context.carried_out_by(device),
            None => tilo_actions::ActionContext {
                executing_device: None,
                ..context
            },
        });
        // A certified local origin retains its original registered clock and
        // exact person/workspace through an asynchronous directory lookup. Never
        // recapture a replacement origin at dispatch or accept a payload actor.
        let original_time = if let Some(InvocationCaller::Certified { caller, .. }) = &origin {
            let admitted = self.current_action_caller(caller)?;
            // The person the admission certifies, or the one agent it admitted
            // for them (an MCP session their device handed over): never
            // another actor.
            let admitted_actor = match &admitted.agent_id {
                Some(agent) => {
                    actor.actor().member_id()
                        == Some(&tilo_member_types::MemberId::agent(
                            delegated_agent_name(agent),
                            admitted.actor_key.clone(),
                        ))
                }
                None => actor.actor().person_id() == Some(admitted.actor_key.as_str()),
            };
            if caller.workspace != offered.0.route.cluster_id || !admitted_actor {
                return Err("original caller does not match the invocation route or actor".into());
            }
            Some(
                caller
                    .policy_time
                    .as_ref()
                    .ok_or("original policy clock unavailable")?,
            )
        } else if let Some(InvocationCaller::NativePerson {
            workspace,
            certificate,
            time,
            ..
        }) = &origin
        {
            self.current_native_person(workspace, certificate)?;
            if workspace != &offered.0.route.cluster_id
                || actor.actor().person_id()
                    != Some(person_id_for_root(certificate.user_public_key).as_str())
            {
                return Err(
                    "original native person does not match the invocation route or actor".into(),
                );
            }
            Some(time)
        } else if let Some(InvocationCaller::Shortcut(approval)) = &origin {
            // A shortcut's approval reaches only the steps its saver approved.
            self.shortcut_call_owner(
                approval,
                &offered.0.route.cluster_id,
                actor.actor(),
                (
                    (
                        &offered.0.app_id,
                        &offered.1.resource_kind,
                        &offered.1.address.resource,
                        &offered.1.address.action,
                    ),
                    &tilo_actions::remote::InvokeArgument::from_slot(argument),
                ),
            )
            .map_err(|error| error.to_string())?;
            approval.time()
        } else {
            None
        };
        if original_time.is_some() && retained_time.is_some() {
            return Err("duplicate original invocation ownership".into());
        }
        let local_time = if let Some(InvocationCaller::Local { time, .. }) = &origin {
            self.checked_policy_time(time.as_ref())?;
            time.as_ref()
        } else {
            None
        };
        let retained_time = original_time.or(retained_time);
        let policy_time = match retained_time {
            Some(original) => self.checked_policy_time(Some(original))?.0,
            None => match &origin {
                Some(InvocationCaller::Local { .. }) => local_time.cloned(),
                _ => self.registered_policy_time()?,
            },
        };
        let now = self.checked_policy_time(policy_time.as_ref())?.1 / 1_000_000_000;

        if offered.0.app_id == tilo_desktop_model::commands::APP_ID
            && self
                .pending_invocations
                .lock()
                .map_err(|_| "invocation registry unavailable")?
                .values()
                .filter(|pending| pending.peer_id == peer_id)
                .count()
                >= 32
        {
            return Err("desktop invocation capacity exhausted".into());
        }
        // A stream the app has dropped takes nothing: refuse before the
        // journal admits what could never be delivered.
        let sender = self
            .invocation_stream(peer_id)
            .ok_or("the application has no invocation stream")?;
        if offered.0.route.cluster_id.is_empty() {
            return Err("the application is not attached to a workspace".into());
        }
        // What the window published of the action is said for the person at it. What their
        // permissions allow is decided below for this invoker, and what the app's own
        // requirements hold the app decides for them before it runs: neither refuses anyone else
        // here. What the app says of its resource's state holds for every caller.
        if let tilo_actions::Availability::Unavailable { reason, .. } =
            &offered.1.contract.availability
            && !offered.1.contract.availability.for_its_viewer()
        {
            return Err(format!("the application action is unavailable: {reason}").into());
        }
        // What the person allowed an agent session for every later step like
        // one it asked about: decided with the workspace's grants, as an
        // answer granted there is.
        let answers = match session {
            Some(Ok(going)) => going.answers,
            _ => Vec::new(),
        };
        // A record another workspace holds (a person's profile record) is
        // admitted by that workspace, wherever the window showing it is open.
        let held = self.keeping_workspace(peer_id, &offered.1.address.resource);
        // Every check of this admission is decided on one committed sample,
        // so a policy change cannot land between the action check and the
        // record check.
        let (asks, spent, role) = self
            .membership
            .as_ref()
            .ok_or("workspace authority unavailable")?
            .decide_in_workspace(
                held.as_deref().unwrap_or(&offered.0.route.cluster_id),
                |workspace| {
                    let Some(workspace) = workspace else {
                        return Err(if held.is_some() {
                            tilo_actions::shown::NOT_HERE.to_owned()
                        } else {
                            "workspace no longer hosted".to_owned()
                        });
                    };
                    let answered;
                    let workspace = if answers.is_empty() {
                        workspace
                    } else {
                        let mut copy = workspace.clone();
                        copy.policy.grants.extend(answers.iter().cloned());
                        answered = copy;
                        &answered
                    };
                    let admitted = if held.is_some() {
                        actor.admit_kept_elsewhere_in(workspace, now, (&offered.0, &offered.1))
                    } else {
                        actor.admit_published_in(workspace, now, (&offered.0, &offered.1))
                    };
                    // The app's code reads the invoker's role as this device decides it here.
                    admitted.map(|(asks, spent)| (asks, spent, actor.role_in(workspace, now)))
                },
            )??;

        if execution.is_some()
            && !self
                .stable_invocation_subscribers
                .lock()
                .map_err(|_| "application capability unavailable")?
                .contains(&peer_id)
        {
            return Err("application_stable_identity_unavailable".into());
        }
        // A configured but unreadable/corrupt journal disables every new admission.
        let mut journal_guard = self
            .journal
            .lock()
            .map_err(|_| "invocation journal unavailable")?;
        let journal = journal_guard.as_mut().map_err(|error| error.clone())?;
        if owner.verified_actor().is_some() && journal.is_none() {
            return Err("action_evidence_unavailable: admission journal unavailable".into());
        }
        // What this admission is, decided before its ask is looked at: an
        // invocation the caller already had admitted under this id is answered
        // from its record, never asked again.
        let id = self
            .invocation_id
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| "invocation handle space exhausted")?;
        let authoritative = execution
            .as_ref()
            .map(ExecutionScope::invocation)
            .or(match &origin {
                Some(InvocationCaller::NativePerson { invocation, .. }) => Some(*invocation),
                _ => None,
            });
        if requested.is_some_and(|requested| {
            requested.0.is_nil() || authoritative.is_some_and(|held| held != requested)
        }) {
            return Err("requested invocation does not match admitted ownership".into());
        }
        let invocation = requested
            .or(authoritative)
            .unwrap_or_else(|| tilo_actions::InvocationId(uuid::Uuid::from_u128(u128::from(id))));
        let mut receipt_context = tilo_actions::ActionContext::for_resource(
            &offered.1.address.resource,
            &offered.1.resource_kind,
            &offered.1.resource_label,
        )
        .with_app(&offered.0.app_id, &offered.0.app_id)
        .with_described(tilo_actions::Described::new(tilo_actions::Did::verb(
            tilo_actions::ActionKey::new(
                &offered.0.app_id,
                &offered.1.resource_kind,
                &offered.1.address.action,
            ),
            [],
        )));
        let public_context = device_only.then(|| {
            let mut public = receipt_context.clone();
            if let Some(resource) = &mut public.resource {
                resource.label.clear();
            }
            public
        });
        if let Some(ambient) = &context {
            receipt_context = receipt_context.enriched_by(ambient);
        }
        let intent = match journal.as_ref() {
            Some(_) => Some(Self::invocation_intent(
                &offered,
                IntentInputs {
                    peer_id,
                    actor,
                    argument,
                    revision,
                    original_request,
                    receipt_context: &receipt_context,
                    public_context: public_context.as_ref(),
                },
            )),
            _ => None,
        };
        // Only what this connection's own admission decides has a record to
        // answer from here; a peer's or a run's ownership carries its own.
        if let (Some(journal), Some(intent)) = (journal.as_ref(), intent.as_ref())
            && let Some(record) = self.retained_invocation(
                journal,
                &offered.0.route.cluster_id,
                &owner,
                invocation,
                actor,
                now,
            )?
        {
            if !record.admitted_intent_is(intent) {
                return Err("invocation identity reused with different intent".into());
            }
            return Ok(self.retained_answer(&record));
        }
        if device_only && let Some(records) = self.invocations.get() {
            records.keep_on_device(&offered.0.route.cluster_id, &invocation);
        }
        let confirmed = self.asks_first(
            peer_id,
            &offered,
            &super::asks::Asking {
                request: original_request,
                caller,
                argument,
                actor,
                token: confirmation_token,
                pressed: the_persons_press,
            },
            asks,
        )?;
        // Spent now, not once durable: a grant used once never admits twice, even should this
        // admission fail; and of two calls deciding on it at once, only one is admitted.
        if !self.spend_once_grants(&offered.0.route.cluster_id, &spent) {
            return Err(super::asks::Refusal::Error(
                tilo_actions::remote::ActionCallError::NotPermitted,
            ));
        }
        self.took_step(
            caller,
            &offered.0.app_id,
            (&offered.1.action_label, offered.1.contract.step),
            original_request.map_or("", |request| request.target.provider.as_str()),
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let mut admitted = tilo_invocation_journal::Durable::settled();
        let journal_key = if let Some(journal) = journal.as_mut() {
            let key = InvocationKey {
                workspace: offered.0.route.cluster_id.clone(),
                host: journal.host(),
                invocation,
                owner: owner.clone(),
            };
            let intent = intent.ok_or("invocation intent unavailable")?;
            let admission = if owner.verified_actor().is_some() {
                let facts = tilo_invocation_journal::evidence_facts(&key, &intent)?;
                Some(
                    tilo_invocation_journal::action_evidence::mint(facts, &intent).map_err(
                        |why| {
                            format!(
                                "action_evidence_unavailable: host signing identity unavailable: {why}"
                            )
                        },
                    )?,
                )
            } else {
                // Actor-only legacy/system work is never upgraded into a certified person.
                None
            };
            let (fresh, durable) =
                journal.admit_with_evidence(key.clone(), intent, id, admission)?;
            if !fresh {
                // A duplicate racing this admission: answer what the
                // journal now retains instead of admitting it twice.
                let record = journal.lookup(&key)?.ok_or("admitted invocation missing")?;
                return Ok(self.retained_answer(&record));
            }
            admitted = durable;
            Some(key)
        } else {
            None
        };
        drop(journal_guard);
        let receipt_context = public_context.unwrap_or(receipt_context);
        let untrusted = offered.1.contract.carries_untrusted_content();
        // Admitted: an offloadable action may now run on a better-placed
        // device, which the turn asks the route about. The device that runs it
        // is sent this invocation, so it answers the invocation the person
        // made rather than a second one of its own.
        let offload = if device_only {
            None
        } else {
            self.offload_request(
                (&offered.0.route.cluster_id, &offered.0.app_id),
                &offered.1,
                tilo_actions::remote::InvokeRequest {
                    asks: false,
                    invocation,
                    target: tilo_actions::remote::application_action_target(
                        &offered.0.route.cluster_id,
                        &offered.0.app_id,
                        offered.1.address.resource.clone(),
                        offered.1.address.action.clone(),
                    ),
                    argument: tilo_actions::remote::InvokeArgument::from_slot(argument),
                    context: context.clone(),
                    // A device that runs it answers for the confirmation the
                    // person gave here, so a confirmed action is not run there
                    // unconfirmed.
                    confirmation: original_request.and_then(|request| request.confirmation.clone()),
                    revision: revision.map(str::to_owned),
                    on_behalf_of: None,
                    wait_ms: None,
                    appearance: None,
                    signed: None,
                },
            )
        };
        // What it was admitted to reach caps what its effect asks for: its
        // own reach, narrowed by what it continues unless the person
        // confirmed it.
        let own = tilo_action_policy::Reach {
            kind: offered.1.contract.kind,
            privileged: offered.1.contract.need().privileged,
        };
        let reach = match actor.ceiling {
            Some(ceiling) if !confirmed => own.narrowed(ceiling),
            _ => own,
        };
        // The live app can call its window while serving this action. Its ceiling
        // is what this admission actually checked, including a device-local
        // effect that needed only Read. Never forward a caller's claimed kind.
        // A window may reach the page through a root or a nested action too.
        let context = context
            .or_else(|| page_window.then(Default::default))
            .map(|mut context| {
                context.kind = Some(reach.kind.min(actor.need(&offered.1.contract).kind));
                context
            });
        let pending = PendingInvocation {
            reach,
            caller: continuing,
            activity: ActivityTarget::new(
                execution.clone(),
                (actor, caller, context.as_ref()),
                &offered.0,
                &offered.1,
                argument,
                device_only,
            ),
            owner,
            original: OriginalInvocationData::capture(
                super::super::InvocationRequest {
                    wire_id: id,
                    invocation,
                    address: tilo_actions::ActionAddress {
                        resource: offered.1.address.resource.clone(),
                        action: offered.1.address.action.clone(),
                    },
                    argument: argument.map(str::to_string),
                    actor: actor.actor().clone(),
                    presence: invoker::invoker_presence(context.as_ref()),
                },
                offered.0.route.clone(),
                &offered.1,
                origin,
                policy_time.clone(),
                execution.as_ref().map(ExecutionScope::lease),
            ),
            policy_time,
            journal_key,
            peer_id,
            tx,
            update: tilo_actions::InvocationUpdate::Accepted { invocation },
            prepared_effect: Arc::default(),
            read_attempt: original_request.and_then(|request| {
                if request.invocation != invocation
                    || offered.1.kind != tilo_actions::OperationKind::View
                    || request.target.address != offered.1.address
                    || request
                        .revision
                        .as_deref()
                        .is_some_and(|chosen| Some(chosen) != revision)
                {
                    return None;
                }
                self.invocations.get()?.admit_read(
                    request,
                    &offered.0.route.cluster_id,
                    caller?,
                    &offered.1.contract,
                )
            }),
            last_sequence: 0,
            actor: actor.actor().clone(),
            cancellable: offered.1.contract.execution.cancellable(),
            retryable_on_disconnect: matches!(
                offered.1.contract.retry,
                tilo_actions::RetryPolicy::Idempotent
                    | tilo_actions::RetryPolicy::RetryWithInvocationId
            ),
            execution: offered.1.contract.execution.clone(),
            result: offered.1.contract.result.clone(),
            operation_kind: offered.1.kind,
            cluster_id: offered.0.route.cluster_id.clone(),
            device_only,
            context: receipt_context,
            last_activity: tilo_clock::now(),
            cancellation_requested_at: None,
            cancellation_fence: if device_only && confirmed {
                self.page_approval_fence(peer_id, &invocation)
            } else {
                None
            }
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false))),
        };
        let envelope = InvocationEnvelope {
            id,
            invocation,
            resource: offered.1.address.resource,
            action: offered.1.address.action,
            argument: argument.map(str::to_string),
            actor: actor.actor().clone(),
            context,
            role: Some(role),
        };
        Ok(StagedJob {
            admitted,
            start: Admitted::Delivered(Box::new(Delivery {
                id,
                completion: rx,
                pending,
                envelope,
                sender,
                offload,
                untrusted,
            })),
        })
    }
}
