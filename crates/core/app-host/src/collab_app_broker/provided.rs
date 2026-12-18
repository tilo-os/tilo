//! The providers registered on this device, as its dispatch runs a call of one made here: the
//! steps the host runs itself (pairing a nearby device, administering the person's identities and
//! the devices trusted under them, changing their settings) and every provider the device's
//! embedder registered ([`tilo_workspace_service::workspaces::providers`]).
//!
//! Each is admitted against the workspace's policy under the application its registration names,
//! asks the person first where its contract says so, and is journalled as the person's own call
//! before the provider carries it out ([`ActionProvider::run`]). A provider that reaches this
//! device alone is offered only to a caller on this machine confined to a workspace.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::AppBrokerState;
use crate::off_loop::off_loop;
use tilo_action_calls::Reservation;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Admitted, Caller, InvocationReceipt, InvokeRequest, Outcome,
    Pending, PendingPoll, ReceiptStatus, Serving,
};
use tilo_workspace_service::workspaces::providers::Registered;

/// How a call of a registered provider stands once admitted, before it is taken.
enum RegisteredAdmission {
    /// The same call was taken before: its receipt.
    Taken(InvocationReceipt),
    /// A call to take.
    Call(Box<RegisteredCall>),
    /// The provider describes the action only once its listing answers, which it has not yet:
    /// nothing is reserved, and the call is admitted again with what the listing describes.
    Undescribed,
}

/// A call of a registered provider, admitted and not yet taken.
struct RegisteredCall {
    descriptor: tilo_actions::ActionDescriptor,
    /// The answer the person gave this exact call, consumed.
    approved: bool,
    /// What a step of an agent session does in turn goes through: the session's own api.
    through: Option<Arc<dyn ActionProvider + Send + Sync>>,
    /// Whose authority decides it, and in which workspace.
    decided: Decided,
}

/// What a call of a registered provider is decided as: the caller, the workspace whose policy
/// decides it, and the original admission it is decided against.
#[derive(Clone)]
struct Decided {
    caller: Caller,
    workspace: String,
    origin: Option<super::published_invocation::InvocationCaller>,
    /// Whether the call is an app's of its own provider ([`own_call`]).
    own: bool,
}

impl Decided {
    /// The actor `policy` a call is decided as, as it stands for this call: for an app's call of
    /// its own provider ([`own_call`]), not capped by how far the invocation it continues was
    /// admitted to reach. It is still the caller, by their grants for the app: what they may not
    /// do is refused, and what a rule of theirs asks first is asked.
    fn policy(&self, mut policy: tilo_broker_core::BrokerActor) -> tilo_broker_core::BrokerActor {
        if self.own {
            policy.ceiling = None;
        }
        policy
    }
}

/// Whether the call of `registered` that `serving` is a step of is the app's call of its own
/// provider: the installed app the connection that made it was verified as when the invocation it
/// continues was delivered there ([`tilo_actions::remote::Serving::app`]) is the one the device
/// registered the provider as the own code of ([`Registered::is_own_provider_of`]). Neither the
/// provider's name nor anything the call carries decides it. Its grants decide it under that app
/// ([`deciding_app`]), as any of the app's steps.
fn own_call(registered: &Registered, serving: Option<&Arc<dyn Serving>>) -> bool {
    serving.is_some_and(|serving| registered.is_own_provider_of(serving.app()))
}

/// The workspace a call of `descriptor` on `registered` is decided in, when it is one of the
/// person's device settings: their own workspace keeps them, and their shell never shows it.
/// `None` for every other call, which is decided where the caller is confined.
pub(super) fn device_settings_workspace(
    caller: &Caller,
    registered: &Registered,
    descriptor: &tilo_actions::ActionDescriptor,
) -> Option<String> {
    if !caller.acting().is_person() || caller.is_foreign_device() {
        return None;
    }
    let node = tilo_actions::resource_node(
        &tilo_action_policy::TreePath::root(),
        &registered.app,
        &descriptor.resource_kind,
        descriptor.address.resource.as_str(),
    );
    if !tilo_action_policy::roles::is_device_settings(&node) {
        return None;
    }
    let own = caller
        .acting()
        .person_id()
        .and_then(tilo_action_policy::roles::workspace_of_person)?;
    (caller.workspace() != Some(own.as_str())).then_some(own)
}

/// [`Decided`] for the call of `descriptor` on `registered`: one of the person's device
/// settings is the person's own in their own workspace, whichever workspace stands in front;
/// every other call is decided where the caller is confined.
fn decided(
    caller: &Caller,
    origin: Option<&super::published_invocation::InvocationCaller>,
    registered: &Registered,
    descriptor: &tilo_actions::ActionDescriptor,
    invocation: tilo_actions::InvocationId,
) -> Decided {
    let confined = || Decided {
        caller: caller.clone(),
        workspace: caller.workspace().unwrap_or_default().to_owned(),
        origin: origin.cloned(),
        own: false,
    };
    let Some(own) = device_settings_workspace(caller, registered, descriptor) else {
        return confined();
    };
    // The certificate the caller was admitted with is the person's device's, and the device is
    // current for their own workspace too: what the person's own workspace decides is theirs.
    let kept = origin.and_then(|origin| match origin {
        super::published_invocation::InvocationCaller::Certified {
            caller: original, ..
        } => Some((
            original.admitted.certificate.clone()?,
            original.policy_time.clone()?,
        )),
        super::published_invocation::InvocationCaller::NativePerson {
            certificate, time, ..
        } => Some(((**certificate).clone(), time.clone())),
        super::published_invocation::InvocationCaller::Local { admitted, time, .. } => {
            Some((admitted.certificate.clone()?, time.clone()?))
        }
        // A shortcut's approval is no person's device: their device settings are not its.
        super::published_invocation::InvocationCaller::Shortcut(_) => None,
    });
    let Some((certificate, time)) = kept else {
        return confined();
    };
    Decided {
        caller: caller.clone().in_workspace(own.clone()),
        origin: Some(
            super::published_invocation::InvocationCaller::NativePerson {
                invocation,
                workspace: own.clone(),
                certificate: Box::new(certificate),
                time,
            },
        ),
        workspace: own,
        own: false,
    }
}

/// The app whose grants decide a call of `registered`: for a step an invocation's action
/// declares, the app that invocation was delivered to, whose yes covers it; else the one the
/// provider registered for.
fn deciding_app<'a>(registered: &'a Registered, serving: Option<&'a Arc<dyn Serving>>) -> &'a str {
    serving.map_or(&registered.app, |serving| serving.app())
}

/// How long a provider that answered a call as running is left before it is looked at again,
/// when it cannot say it changed.
const FOLLOW_LOOK: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether `caller` acts under an agent's own key: an MCP client, a turn the agent engine runs, a
/// program a seat's shell handed over as the person's agent. Such a caller reaches the services
/// this device keeps for its person only by a grant naming it on this device
/// ([`AppBrokerState::reaches_this_device`]), wherever it connects from.
pub(super) fn uses_agent_key(caller: &Caller) -> bool {
    caller.acting().is_agent() && caller.device_public_key().is_some()
}

/// Whether `caller`, acting under no agent's key, is the person on this device: a connection
/// this device's socket certified, a program a seat's shell handed over once the person said yes
/// to it there, a shortcut's run this host started on its saver's approval. Transport keys alone
/// never make a caller the person here: network admissions, including the person's other
/// devices, are not this device's socket.
pub(super) fn person_here(
    caller: &Caller,
    origin: Option<&super::published_invocation::InvocationCaller>,
) -> bool {
    if caller.is_foreign_device() || uses_agent_key(caller) {
        return false;
    }
    // A program a seat's shell on this device handed over once the person said yes to it there
    // calls from this device. What that seat's shell serves admits it for that seat alone.
    if caller.handing_seat().is_some() {
        return true;
    }
    // A turn this device's agent engine runs is an agent's, under its key, or nobody's here.
    if caller.is_engine_turn_here() {
        return false;
    }
    // A shortcut's run this host started on its saver's approval, in the workspace it was
    // approved for, by a saver whose own devices are not foreign here.
    if let Some(super::published_invocation::InvocationCaller::Shortcut(approval)) = origin {
        return !approval.certificate().capabilities.foreign
            && caller.workspace() == Some(approval.workspace());
    }
    if caller.device_public_key().is_none()
        && !matches!(
            origin,
            Some(super::published_invocation::InvocationCaller::Certified { .. })
        )
    {
        return match origin {
            Some(super::published_invocation::InvocationCaller::Local { admitted, .. }) => admitted
                .certificate
                .as_ref()
                .is_none_or(|cert| !cert.capabilities.foreign),
            Some(super::published_invocation::InvocationCaller::NativePerson {
                certificate,
                ..
            }) => !certificate.capabilities.foreign,
            Some(
                super::published_invocation::InvocationCaller::Certified { .. }
                | super::published_invocation::InvocationCaller::Shortcut(_),
            ) => false,
            None => true,
        };
    }
    let Some(super::published_invocation::InvocationCaller::Certified {
        caller: original,
        foreign_restriction: false,
    }) = origin
    else {
        return false;
    };
    !original.presentation.is_empty()
        && caller.workspace() == Some(original.workspace.as_str())
        && original
            .admitted
            .certificate
            .as_ref()
            .is_some_and(|certificate| {
                !certificate.capabilities.foreign
                    && caller.user_public_key() == Some(&certificate.user_public_key)
                    && caller.device_public_key() == Some(&certificate.device_public_key)
            })
}

impl AppBrokerState {
    /// Whether the person granted this agent read access to this device.
    /// Device-local search providers also check their specific resource.
    #[must_use]
    pub fn agent_reads_this_device(&self, caller: &Caller) -> bool {
        uses_agent_key(caller)
            && self.reaches_this_device(caller, None, Some(tilo_actions::ActionKind::Read))
    }

    /// Whether `caller` reaches the services this device keeps for its person (its settings, its
    /// session's layout and windows, its terminals): the person here ([`person_here`]), or an
    /// agent the workspace grants this device, for an action of `kind` where one is decided, of
    /// any kind where only whether it reaches the device at all is. Where an agent connects from
    /// grants nothing: an agent on this device with no grant here reaches none of them, and one
    /// with a grant here reaches them from another device too.
    pub(super) fn reaches_this_device(
        &self,
        caller: &Caller,
        origin: Option<&super::published_invocation::InvocationCaller>,
        kind: Option<tilo_actions::ActionKind>,
    ) -> bool {
        if !uses_agent_key(caller) {
            return person_here(caller, origin);
        }
        if caller.is_foreign_device() {
            return false;
        }
        let (Some(workspace), Some(agent), Some(here)) = (
            caller.workspace(),
            caller.acting().member_id().cloned(),
            self.certificate_authority
                .get()
                .and_then(|authority| authority.device()),
        ) else {
            return false;
        };
        // Only this device's person lets an agent onto it: a member's grant for their own agent
        // on someone else's device lets it reach nothing there.
        let Some(owner) = self
            .certificate_authority
            .get()
            .and_then(|authority| authority.person())
        else {
            return false;
        };
        let owner = super::person_id_for_root(owner);
        let grantee = tilo_action_policy::Grantee::Member(agent);
        self.decide_for(caller, workspace, |held, _actor, now| {
            tilo_action_policy::roles::reaches_device(
                &held.policy.grants,
                (held.policy.workspace.as_str(), &grantee, &here),
                Some(owner.as_str()),
                kind,
                &tilo_action_policy::Context::at_secs(now),
            )
        })
        .unwrap_or(false)
    }
}

impl AppBrokerState {
    /// Refuse `caller`'s call `request` of `app`'s action `descriptor`, provided by `registered`,
    /// beyond what it is granted here. Another device driving this one through an app meets the
    /// grant letting that app do it first, at the action's own kind, refused in words. A call the
    /// workspace refuses anyway (`policy_says`) is never asked about. An agent's grant on this
    /// device covers the kinds of action it names: one this device lets look asks its person
    /// before it does any other kind here, kept as their asked record, and runs once they allow
    /// it (`approved`), or unasked where they always allow this action.
    fn refuse_beyond_reach(
        &self,
        caller: &Caller,
        (origin, registered): (
            Option<&super::published_invocation::InvocationCaller>,
            &Registered,
        ),
        confined: &str,
        (app, descriptor, request, approved): (
            &str,
            &tilo_actions::ActionDescriptor,
            &InvokeRequest,
            bool,
        ),
        policy_says: Result<(), ActionCallError>,
    ) -> Result<(), ActionCallError> {
        let kind = descriptor.contract.kind;
        self.refuse_beyond_drive(caller, confined, (app, kind))?;
        if policy_says
            .as_ref()
            .is_err_and(|error| !matches!(error, ActionCallError::ConfirmationRequired(_)))
        {
            return policy_says;
        }
        if !registered.reach.devices()
            && uses_agent_key(caller)
            && !self.reaches_this_device(caller, origin, Some(kind))
        {
            if !self.reaches_this_device(caller, origin, None) {
                return Err(ActionCallError::NotPermitted);
            }
            let facts = super::approval::asked_of(caller, descriptor.clone(), request);
            if !approved && !self.always_lets(caller, confined, request, &facts) {
                return Err(ActionCallError::asks(facts));
            }
        }
        policy_says
    }

    /// Whether this device's person always lets the agent `caller` make the call `request`, asked
    /// with `facts`: the answer their approve and grant of it writes stands in `workspace`.
    fn always_lets(
        &self,
        caller: &Caller,
        workspace: &str,
        request: &InvokeRequest,
        facts: &tilo_actions::remote::asked::AskedFacts,
    ) -> bool {
        let Some(owner) = self
            .certificate_authority
            .get()
            .and_then(|authority| authority.person())
        else {
            return false;
        };
        let owner = super::person_id_for_root(owner);
        let allow = (tilo_action_policy::Answer::Allow, owner.as_str());
        let Ok(always) = tilo_remote_actions::asked::asked_grant(workspace, request, facts, allow)
        else {
            return false;
        };
        self.decide_for(caller, workspace, |held, _actor, now| {
            let at = tilo_action_policy::Context::at_secs(now);
            held.policy.grants.iter().any(|grant| {
                grant.id == always.id
                    && grant.answer == tilo_action_policy::Answer::Allow
                    && grant.granted_by.person_id() == Some(owner.as_str())
                    && grant.is_live(&at)
            })
        })
        .unwrap_or(false)
    }

    /// What the workspace decides of `request`, when it names an action of the caller's own
    /// device that the registered provider `registered` answers: the same verdict the workspace's
    /// admission makes of it, with their own connection answering what the workspace asks of
    /// them, and nothing of it run or approved. `Ok` where it runs unasked, the ask refusal where
    /// the person is asked first, and the refusal where the workspace denies it. `None` for an
    /// action that is no own-device one, which the admission decides as any other.
    pub fn this_device_verdict(
        &self,
        caller: &Caller,
        workspace: &str,
        registered: &Registered,
        request: &InvokeRequest,
    ) -> Option<Result<(), ActionCallError>> {
        let argument = request.argument.to_slot();
        let descriptor = self.services.providers.as_ref()?.descriptor(
            registered,
            caller,
            &request.target.address,
            argument.as_deref(),
        )?;
        if !descriptor.contract.is_own_device() {
            return None;
        }
        Some((|| {
            let (workspace, policy, now) =
                self.current_framework_authority(caller, None, workspace)?;
            // The call's own confirmation is never read here: an ask is answered only by the
            // person's approve of the asked record the admission keeps, which this call is not.
            // An action whose contract asks its person asks here too: the refusal carries what
            // they are asked, and the dispatch keeps the call as their asked record.
            if !Self::confirmed_as_asked(&policy, &descriptor, argument.as_deref(), None, false) {
                return Err(ActionCallError::asks(super::invocation::asked_facts(
                    Some(caller),
                    &descriptor,
                    &descriptor
                        .contract
                        .confirmation_for_argument(argument.as_deref()),
                    argument.as_deref(),
                    &[],
                )));
            }
            self.admit_answer(
                (&workspace, &policy, now),
                deciding_app(registered, None),
                &descriptor,
                (argument.as_deref(), None),
            )
        })())
    }
}

/// The outcome of a call `answers` carried out for `caller`: what its receipt says, followed
/// while it runs until it ends. A stopped call is cancelled at the provider.
fn outcome_of(
    answers: Arc<dyn ActionProvider + Send + Sync>,
    caller: Caller,
    invocation: tilo_actions::InvocationId,
    receipt: Pending<Result<InvocationReceipt, ActionCallError>>,
    stop: Arc<AtomicBool>,
) -> Pending<Outcome> {
    let (completer, outcome) = tilo_actions::remote::pending();
    receipt.then(move |receipt| {
        let status = match receipt {
            None => return,
            Some(Err(error)) => {
                completer.complete(Err(Box::new(refusal(&error))));
                return;
            }
            Some(Ok(receipt)) => receipt.status,
        };
        if let Some(ended) = ended(status) {
            completer.complete(ended);
            return;
        }
        let Ok(runtime) = tilo_rt::try_part() else {
            completer.complete(Err(Box::new(failure(
                "host_step_stopped",
                "nothing follows the call here",
            ))));
            return;
        };
        drop(runtime.spawn(async move {
            let mut cancelled = false;
            loop {
                if stop.load(Ordering::Acquire) && !cancelled {
                    cancelled = true;
                    drop(answers.cancel(&caller, &invocation).await);
                }
                let change = answers.next_change(&caller, &invocation);
                match answers.observe(&caller, &invocation) {
                    None => {
                        completer.complete(Err(Box::new(failure(
                            "host_step_stopped",
                            "the call is no longer known where it ran",
                        ))));
                        return;
                    }
                    Some(state) if state.update.is_terminal() => {
                        completer.complete(match state.update {
                            tilo_actions::InvocationUpdate::Succeeded { output, .. } => Ok(output),
                            tilo_actions::InvocationUpdate::Failed { error, .. } => {
                                Err(Box::new(error))
                            }
                            other => Err(Box::new(failure(
                                "cancelled",
                                &format!("the call ended as {other:?}"),
                            ))),
                        });
                        return;
                    }
                    Some(_) => {}
                }
                match change {
                    Some(change) => drop(change.await),
                    None => tilo_rt::sleep(FOLLOW_LOOK).await,
                }
            }
        }));
    });
    outcome
}

/// How a receipt that is already final ended; `None` for one still running.
fn ended(status: ReceiptStatus) -> Option<Outcome> {
    match status {
        ReceiptStatus::Accepted => None,
        ReceiptStatus::Completed { output } => Some(Ok(output)),
        ReceiptStatus::Failed { error } => Some(Err(Box::new(error))),
        ReceiptStatus::Rejected { error } => Some(Err(Box::new(refusal(&error)))),
        ReceiptStatus::Cancelled { message } => Some(Err(Box::new(failure(
            "cancelled",
            message.as_deref().unwrap_or("the call was cancelled"),
        )))),
    }
}

fn refusal(error: &ActionCallError) -> tilo_actions::ActionFailure {
    tracing::warn!(why = %error, "a provider refused a call it had taken");
    failure("host_step_refused", &error.to_string())
}

fn failure(code: &str, message: &str) -> tilo_actions::ActionFailure {
    tilo_actions::ActionFailure {
        code: code.into(),
        message: message.into(),
        details: None,
        retryable: true,
    }
}

impl AppBrokerState {
    /// The provider registered on this device under `provider`.
    pub(super) fn registered(&self, provider: &str) -> Option<Registered> {
        self.services.providers.as_ref()?.get(provider)
    }

    /// The provider registered on this device answering `target` from here, as the dispatch
    /// takes it: one registered for the app it names publishing its path, else the one it names
    /// ([`tilo_workspace_service::workspaces::providers::Providers::answering`]).
    pub(super) fn answering(
        &self,
        target: &tilo_actions::remote::RemoteActionTarget,
    ) -> Option<Registered> {
        self.services.providers.as_ref()?.answering(
            target,
            tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
        )
    }

    /// The provider registered on this device that a call of `target` from here reaches: the
    /// one answering it, else the one publishing the address it names, as the dispatch finds
    /// them.
    pub(super) fn provider_of(
        &self,
        target: &tilo_actions::remote::RemoteActionTarget,
    ) -> Option<Registered> {
        let providers = self.services.providers.as_ref()?;
        self.answering(target).or_else(|| {
            providers.published(
                target,
                tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
            )
        })
    }

    /// Admit one call of a provider registered on this device for `caller` and hand it to the
    /// provider.
    ///
    /// A provider that reaches this device alone is never offered a remote device, and the caller
    /// must be confined to the workspace its connection was admitted to; whatever its reach, the
    /// workspace's policy decides the call under the application its registration names. An
    /// action whose contract asks first needs the person's own confirmation, or the answer they
    /// gave on their device. A provider that knows whether a call waits for its person's yes only
    /// by looking at it ([`ActionProvider::asks_first`]) is asked before the call is taken, and a
    /// call that waits is refused with what its person is shown, for the dispatch to keep as its
    /// asked record. The invocation answers `Accepted` once taken and records the outcome when
    /// the provider's call ends, which for a pairing approval may be minutes later.
    pub(super) fn invoke_registered(
        self: &Arc<Self>,
        caller: &Caller,
        origin: Option<&super::published_invocation::InvocationCaller>,
        serving: Option<Arc<dyn Serving>>,
        registered: &Registered,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.invoke_described(caller, (origin, serving), registered, request, None)
    }

    /// [`Self::invoke_registered`], with the descriptor of the action it calls where the
    /// provider's listing described it after the call came ([`RegisteredAdmission::Undescribed`]).
    fn invoke_described(
        self: &Arc<Self>,
        caller: &Caller,
        (origin, serving): (
            Option<&super::published_invocation::InvocationCaller>,
            Option<Arc<dyn Serving>>,
        ),
        registered: &Registered,
        request: &InvokeRequest,
        described: Option<tilo_actions::ActionDescriptor>,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let admitted = match self.admit_registered(
            caller,
            (origin, serving.as_ref()),
            registered,
            request,
            described,
        ) {
            Ok(RegisteredAdmission::Call(admitted)) => *admitted,
            Ok(RegisteredAdmission::Taken(receipt)) => return Pending::ready(Ok(receipt)),
            Ok(RegisteredAdmission::Undescribed) => {
                return self.invoke_once_described(caller, (origin, serving), registered, request);
            }
            Err(error) => return Pending::ready(Err(error)),
        };
        self.took_step(
            Some(caller),
            deciding_app(registered, serving.as_ref()),
            (
                &admitted.descriptor.action_label,
                admitted.descriptor.contract.step,
            ),
            &request.target.provider,
        );
        let asking = request.approval().is_none().then(|| {
            registered.answers.asks_first(
                caller,
                request,
                &Admitted {
                    through: admitted.through.clone(),
                    serving: serving.clone(),
                    ..Admitted::default()
                },
            )
        });
        let Some(Some(asking)) = asking else {
            return self.take_registered_off_loop(caller, serving, registered, request, admitted);
        };
        let (state, caller, registered, request) = (
            Arc::clone(self),
            caller.clone(),
            registered.clone(),
            request.clone(),
        );
        let (done, answer) = tilo_actions::remote::pending();
        asking.then(move |asked| match asked {
            Some(Ok(())) => state
                .take_registered_off_loop(&caller, serving, &registered, &request, admitted)
                .then(move |taken| {
                    if let Some(taken) = taken {
                        done.complete(taken);
                    }
                }),
            Some(Err(waits)) => {
                if let Ok(mut log) = state.remote_invocations.lock() {
                    log.abandon(&request.invocation);
                }
                done.complete(Err(waits));
            }
            // The ask was abandoned with the caller that made it: no answer is owed.
            None => {}
        });
        answer
    }

    /// The workspace service checks the member's device as well as their person.
    /// Preserve the device the broker verified for this exact press, only at that
    /// service boundary. Admission, ownership and consent stay on the local call.
    fn pressed_member(
        &self,
        caller: &Caller,
        origin: Option<&super::published_invocation::InvocationCaller>,
        registered: &Registered,
    ) -> Option<Caller> {
        if registered.provider.as_ref() != tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER {
            return None;
        }
        let Some(super::published_invocation::InvocationCaller::Local {
            route,
            admitted,
            pressed: true,
            ..
        }) = origin
        else {
            return None;
        };
        let workspace = &route.cluster_id;
        let app = &route.app_id;
        if app.is_empty()
            || admitted.verified.capped
            || &admitted.caller(workspace).through_app(app.clone()) != caller
        {
            return None;
        }
        // This checks the original clock, worker registration, device and
        // membership again, including when looking up the action's descriptor.
        self.current_framework_authority(caller, origin, workspace)
            .ok()?;
        admitted.certified_owner().ok()?;
        self.current_native_person(workspace, admitted.certificate.as_ref()?)
            .ok()?;
        let mut member = admitted
            .certified_caller(workspace, false)
            .through_app(app.clone());
        // The continuation's reach isn't part of caller equality.
        if let Some(limit) = caller.ceiling() {
            member = member.within(limit);
        }
        (member.acting() == caller.acting()).then_some(member)
    }

    /// Admit `request` once `registered` describes the action it calls, asked for that one
    /// action wherever it publishes it (the check a call makes of its row before it is invoked):
    /// what a provider that reads its listing off the caller's thread answers (a built-in app's
    /// record, which makes its root before it lists it). Unknown where it has no such action.
    fn invoke_once_described(
        self: &Arc<Self>,
        caller: &Caller,
        (origin, serving): (
            Option<&super::published_invocation::InvocationCaller>,
            Option<Arc<dyn Serving>>,
        ),
        registered: &Registered,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let member = self.pressed_member(caller, origin, registered);
        let rows = registered.answers.query(
            member.as_ref().unwrap_or(caller),
            tilo_actions::remote::CatalogueQuery {
                provider: Some(registered.provider.to_string()),
                target: Some(request.target.address.clone()),
                max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
                ..tilo_actions::remote::CatalogueQuery::default()
            },
        );
        let (done, answer) = tilo_actions::remote::pending();
        let (state, caller, origin, registered, request) = (
            Arc::clone(self),
            caller.clone(),
            (origin.cloned(), serving),
            registered.clone(),
            request.clone(),
        );
        rows.then(move |page| {
            let address = &request.target.address;
            let Some(descriptor) = page
                .and_then(Result::ok)
                .into_iter()
                .flat_map(|page| page.rows)
                .filter_map(|row| row.action)
                .find(|action| &action.address == address)
            else {
                done.complete(Err(ActionCallError::UnknownAction));
                return;
            };
            state
                .invoke_described(
                    &caller,
                    (origin.0.as_ref(), origin.1),
                    &registered,
                    &request,
                    Some(descriptor),
                )
                .then(move |answered| {
                    if let Some(answered) = answered {
                        done.complete(answered);
                    }
                });
        });
        answer
    }

    /// Admit one call of a provider registered on this device for `caller`, before it is taken:
    /// what [`Self::take_registered`] goes on with. `described` is the action's descriptor where
    /// the provider's listing gave it after the call came; without it, a provider that describes
    /// the action only once its listing answers leaves the call
    /// [`RegisteredAdmission::Undescribed`].
    fn admit_registered(
        self: &Arc<Self>,
        caller: &Caller,
        (origin, serving): (
            Option<&super::published_invocation::InvocationCaller>,
            Option<&Arc<dyn Serving>>,
        ),
        registered: &Registered,
        request: &InvokeRequest,
        described: Option<tilo_actions::ActionDescriptor>,
    ) -> Result<RegisteredAdmission, ActionCallError> {
        let abandon = |error: ActionCallError| {
            if let Ok(mut log) = self.remote_invocations.lock() {
                log.abandon(&request.invocation);
            }
            error
        };
        let reservation = self.reserve_invocation(caller, request)?;
        if matches!(reservation, Reservation::Admitted) {
            return self
                .remote_job(caller, &request.invocation)
                .map(|job| RegisteredAdmission::Taken(self.receipt_for(request.invocation, job)))
                .ok_or(ActionCallError::UnknownInvocation);
        }
        if !registered.reach.devices() && !self.reaches_this_device(caller, origin, None) {
            return Err(abandon(ActionCallError::UnknownAction));
        }
        // A step an invocation's action declares runs only while that invocation does: its
        // caller still may, its app still holds it, and nobody cancelled it.
        if let Some(serving) = serving {
            serving
                .recheck()
                .map_err(|reason| abandon(ActionCallError::Refused { reason }))?;
        }
        let Some(confined) = caller.workspace() else {
            return Err(abandon(ActionCallError::NotPermitted));
        };
        let argument = request.argument.to_slot();
        let Some(descriptor) = described.or_else(|| {
            self.services.providers.as_ref()?.descriptor(
                registered,
                caller,
                &request.target.address,
                argument.as_deref(),
            )
        }) else {
            // Its listing has not answered yet: asked again once it does, nothing reserved.
            if let Ok(mut log) = self.remote_invocations.lock() {
                log.abandon(&request.invocation);
            }
            return Ok(RegisteredAdmission::Undescribed);
        };
        let app_id = deciding_app(registered, serving);
        let decided = Decided {
            own: own_call(registered, serving),
            ..decided(caller, origin, registered, &descriptor, request.invocation)
        };
        let (workspace, policy, now) = self
            .current_framework_authority(
                &decided.caller,
                decided.origin.as_ref(),
                &decided.workspace,
            )
            .map_err(abandon)?;
        let policy = decided.policy(policy);
        // One answer covers both checks of this exact invocation.
        let approved = super::approval::approved_by_person(caller, request.confirmation.as_ref());
        let session = self
            .step_session(caller, confined, registered, policy.is_agent())
            .map_err(abandon)?;
        // Whom the person lets reach them is their own call to make: an agent, a key or a
        // program acting for them is refused it, never asked, for it would answer for itself.
        if descriptor.contract.person_answers()
            && (!person_here(caller, origin) || caller.handed_program().is_some())
        {
            return Err(abandon(ActionCallError::NotPermitted));
        }
        let policy_says = self
            .framework_policy(
                (&workspace, &policy, now),
                (app_id, &descriptor),
                request.confirmation.as_ref(),
                approved,
                false,
            )
            .map_err(|error| super::approval::stated(caller, &descriptor, request, error));
        // An agent's grant on this device, and an app's letting another device drive this one,
        // each cover the kinds of action they name: one they do not cover is refused now.
        self.refuse_beyond_reach(
            caller,
            (origin, registered),
            confined,
            (app_id, &descriptor, request, approved),
            policy_says,
        )
        .map_err(abandon)?;
        if !Self::confirmed_as_asked(
            &policy,
            &descriptor,
            argument.as_deref(),
            request.confirmation.as_ref(),
            approved,
        ) {
            // The dispatch keeps this refusal as the person's asked record, whichever transport
            // brought the call, so the question names the action as its app publishes it.
            let facts = super::approval::asked_of(caller, descriptor, request);
            return Err(abandon(ActionCallError::asks(facts)));
        }
        // What a step of an agent session does in turn goes through the session's own api.
        let through = match (&session, origin) {
            (Some(_), Some(origin)) => self.agent_session_api(caller, origin.clone()).map(|api| {
                Arc::new(api) as Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>
            }),
            _ => None,
        };
        Ok(RegisteredAdmission::Call(Box::new(RegisteredCall {
            descriptor,
            approved,
            through,
            decided,
        })))
    }

    /// The agent session `caller`'s step of `registered` runs in, if any. An agent takes a step
    /// as any of its steps: on the workspace's grants, in an agent session that still goes. A
    /// step of the session's own, or of an agent session's, is no agent's outside one.
    fn step_session(
        &self,
        caller: &Caller,
        confined: &str,
        registered: &Registered,
        agent: bool,
    ) -> Result<Option<crate::services::GoingSession>, ActionCallError> {
        match self.agent_session_of(Some(caller), confined) {
            Some(Err(reason)) => Err(ActionCallError::Refused { reason }),
            None if registered.reach.in_sessions() && agent => Err(ActionCallError::Refused {
                reason: "a session step is an agent session's: this agent works in none".into(),
            }),
            Some(Ok(session)) => Ok(Some(session)),
            None => Ok(None),
        }
    }

    /// [`Self::take_registered`] on a thread that may block: admitting the call waits for the
    /// journal's write, and the broker's loop waited with it — every answer of the daemon behind
    /// one fsync that the disk took seconds over (a shell's call stuck, the loop's turn not
    /// moved). Called from the loop or a link thread, it hands the call to the blocking pool.
    fn take_registered_off_loop(
        self: &Arc<Self>,
        caller: &Caller,
        serving: Option<Arc<dyn Serving>>,
        registered: &Registered,
        request: &InvokeRequest,
        call: RegisteredCall,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let (state, caller, registered, request) = (
            Arc::clone(self),
            caller.clone(),
            registered.clone(),
            request.clone(),
        );
        off_loop(move || {
            Pending::ready(state.take_registered(&caller, serving, &registered, &request, call))
        })
    }

    /// Take one call [`Self::admit_registered`] admitted, and hand it to its provider.
    #[allow(
        clippy::too_many_lines,
        reason = "one call's admission, effect and answer in a single auditable sequence"
    )]
    fn take_registered(
        self: &Arc<Self>,
        caller: &Caller,
        serving: Option<Arc<dyn Serving>>,
        registered: &Registered,
        request: &InvokeRequest,
        call: RegisteredCall,
    ) -> Result<InvocationReceipt, ActionCallError> {
        let RegisteredCall {
            descriptor,
            approved,
            through,
            decided,
        } = call;
        let abandon = |error: ActionCallError| {
            if let Ok(mut log) = self.remote_invocations.lock() {
                log.abandon(&request.invocation);
            }
            error
        };
        if caller.workspace().is_none() {
            return Err(abandon(ActionCallError::NotPermitted));
        }
        let argument = request.argument.to_slot();
        let app_id = deciding_app(registered, serving.as_ref());
        let admitted = self
            .admit_host_action(
                &decided.caller,
                decided.origin.as_ref(),
                super::host_action_admission::HostActionAdmission {
                    workspace: &decided.workspace,
                    app_id,
                    descriptor: &descriptor,
                    request,
                },
            )
            .map_err(abandon)?;
        let id = admitted.id;
        if let Ok(mut log) = self.remote_invocations.lock() {
            log.complete(&request.invocation, id);
        }
        // Signing and journalling may block. Resolve original ownership and the committed policy
        // again for the effect, not the pre-admission actor.
        self.framework_effect_ready(&admitted, || {
            let (workspace, policy, now) = self.current_framework_authority(
                &decided.caller,
                decided.origin.as_ref(),
                &decided.workspace,
            )?;
            let policy = decided.policy(policy);
            if !Self::confirmed_as_asked(
                &policy,
                &descriptor,
                argument.as_deref(),
                request.confirmation.as_ref(),
                approved,
            ) {
                return Err(ActionCallError::confirmation_required());
            }
            self.admit_answer(
                (&workspace, &policy, now),
                app_id,
                &descriptor,
                (argument.as_deref(), request.confirmation.as_ref()),
            )?;
            Ok(())
        })?;
        let member = self.pressed_member(caller, decided.origin.as_ref(), registered);
        let caller = member.as_ref().unwrap_or(caller);
        // A call whose contract declares it cancellable may be asked to stop while it runs: its
        // caller's cancel sets this flag, and the call stops and answers as cancelled.
        // The invocation it continues waits on it, so that invocation can be stopped too: its
        // cancel reaches this step, whatever its own contract declared.
        let stop = Arc::new(AtomicBool::new(false));
        if descriptor.contract.execution.cancellable()
            && let Ok(mut stops) = self.host_step_stops.lock()
        {
            stops.insert(
                id,
                super::HostStepStop {
                    stop: Arc::clone(&stop),
                    owner: admitted.owner.clone(),
                    key: super::JobKey {
                        app: app_id.to_owned(),
                        workspace: decided.workspace.clone(),
                        invocation: request.invocation,
                    },
                    continues: serving.as_deref().map(super::JobKey::of),
                    // The provider carries the call out, maybe in another process (a session
                    // serving it over its link): the flag reaches it only as the call's cancel.
                    elsewhere: Some({
                        let (answers, caller, invocation) = (
                            Arc::clone(&registered.answers),
                            caller.clone(),
                            request.invocation,
                        );
                        Arc::new(move || drop(answers.cancel(&caller, &invocation)))
                    }),
                },
            );
        }
        if descriptor.contract.is_live() {
            let view = match registered.answers.watch(caller, request) {
                Ok(view) => view,
                Err(reason) => {
                    self.complete_host_action(
                        &admitted,
                        host_step_failure(request.invocation, "host_step_refused", &reason),
                    )?;
                    return Err(ActionCallError::Refused { reason });
                }
            };
            let following = super::live_views::Following {
                caller: decided.caller.clone(),
                origin: decided.origin.clone(),
                own: decided.own,
                workspace: decided.workspace,
                app_id: app_id.to_string(),
                descriptor,
                approved,
            };
            self.follow_live_view(admitted, following, view)
                .map_err(|reason| ActionCallError::Refused { reason })?;
            return Ok(self.receipt_for(request.invocation, id));
        }
        let progress = {
            let (state, id, invocation, owner) = (
                Arc::downgrade(self),
                admitted.id,
                admitted.invocation,
                admitted.owner.clone(),
            );
            Arc::new(move |phase: &str, done: Option<u64>, total: Option<u64>| {
                if let Some(state) = state.upgrade() {
                    state.host_step_progress((id, invocation, &owner), phase, done, total);
                }
            })
        };
        let mut receipt = registered.answers.run(
            caller,
            request.clone(),
            Admitted {
                through,
                stop: Arc::clone(&stop),
                serving,
                progress,
            },
        );
        // A call this provider runs on goes on after `Accepted`: its observation and
        // cancellation reach the provider itself, not the record this dispatch keeps of it.
        let receipt = match receipt.poll_ready() {
            // A provider that refuses the call before it runs it is answered as a refusal, as
            // the dispatch's own admission and a live action's refusal are: the caller is told
            // so, and the record of the call ends failed. Only a call already taken fails.
            PendingPoll::Ready(Err(refused)) => {
                tracing::warn!(
                    provider = %request.target.provider,
                    action = %request.target.address.action,
                    why = %refused,
                    "a provider refused a call before running it"
                );
                self.complete_host_action(
                    &admitted,
                    host_step_failure(
                        request.invocation,
                        "host_step_refused",
                        &refused.to_string(),
                    ),
                )?;
                return Err(refused);
            }
            PendingPoll::Ready(receipt) => {
                if receipt
                    .as_ref()
                    .is_ok_and(|receipt| matches!(&receipt.status, ReceiptStatus::Accepted))
                    && let Some(providers) = &self.services.providers
                {
                    providers.took(request.invocation, &registered.provider);
                }
                Pending::ready(receipt)
            }
            PendingPoll::Waiting => receipt,
            PendingPoll::Abandoned => Pending::ready(Err(ActionCallError::Unanswered)),
        };
        let started = outcome_of(
            Arc::clone(&registered.answers),
            caller.clone(),
            request.invocation,
            receipt,
            Arc::clone(&stop),
        );
        self.follow_admitted_host_step(admitted, started, stop);
        Ok(self.receipt_for(request.invocation, id))
    }

    /// How far host step `id`, which `owner` asked for and which still runs, got: whoever
    /// follows it reads `phase`, and `done` of `total`, until it ends.
    fn host_step_progress(
        &self,
        (id, invocation, owner): (u64, tilo_actions::InvocationId, &super::InvocationOwner),
        phase: &str,
        done: Option<u64>,
        total: Option<u64>,
    ) {
        let Ok(mut completed) = self.completed_invocations.lock() else {
            return;
        };
        let sequence = match completed.get(&id) {
            Some((kept, update)) if kept == owner && !update.is_terminal() => match update {
                tilo_actions::InvocationUpdate::Progress { sequence, .. } => {
                    sequence.saturating_add(1)
                }
                _ => 1,
            },
            Some(_) => return,
            None => 1,
        };
        completed.insert(
            id,
            (
                owner.clone(),
                tilo_actions::InvocationUpdate::Progress {
                    invocation,
                    sequence,
                    phase: phase.to_owned(),
                    completed: done,
                    total,
                    message: None,
                },
            ),
        );
        drop(completed);
        self.invocation_changed();
    }

    /// Ask cancellable host step `id` to stop, if it is one: whether it was. The step's caller
    /// cancelled it, and it answers as cancelled when it stops.
    pub(super) fn stop_host_step(&self, id: u64) -> bool {
        let stop = self.host_step_stops.lock().ok().and_then(|stops| {
            stops
                .get(&id)
                .map(|step| (Arc::clone(&step.stop), step.elsewhere.clone()))
        });
        stop.is_some_and(|(stop, elsewhere)| {
            stop.store(true, std::sync::atomic::Ordering::Release);
            if let Some(elsewhere) = elsewhere {
                elsewhere();
            }
            true
        })
    }

    /// Follow an already durable admission without replacing its caller or UUID. `stop` is the
    /// flag its caller's cancel sets, for a cancellable step: a step that stopped answers as
    /// cancelled whatever its service said.
    pub(super) fn follow_admitted_host_step(
        self: &Arc<Self>,
        admitted: super::host_action_admission::AdmittedHostAction,
        started: Pending<Outcome>,
        stop: Arc<std::sync::atomic::AtomicBool>,
    ) {
        let state = Arc::clone(self);
        started.then(move |outcome| {
            let invocation = admitted.invocation;
            let uncertain = outcome.is_none();
            let stopped = stop.load(std::sync::atomic::Ordering::Acquire);
            // What a stopped step said of why, where it said anything.
            let said = outcome
                .as_ref()
                .and_then(|ended| ended.as_ref().err())
                .map(|error| error.message.clone());
            let update = match outcome {
                _ if stopped => tilo_actions::InvocationUpdate::Cancelled {
                    invocation,
                    message: said,
                },
                Some(Ok(output)) => {
                    tilo_actions::InvocationUpdate::Succeeded { invocation, output }
                }
                Some(Err(error)) => tilo_actions::InvocationUpdate::Failed {
                    invocation,
                    error: *error,
                },
                None => host_step_failure(
                    invocation,
                    "host_step_stopped",
                    "the host step stopped without an answer",
                ),
            };
            let completed = if uncertain && !stopped {
                state.complete_uncertain_host_action(&admitted, update)
            } else {
                state.complete_host_action(&admitted, update)
            };
            if let Err(error) = completed {
                tracing::warn!(?error, "could not persist host step completion");
            }
        });
    }
}

fn host_step_failure(
    invocation: tilo_actions::InvocationId,
    code: &str,
    message: &str,
) -> tilo_actions::InvocationUpdate {
    tilo_actions::InvocationUpdate::Failed {
        invocation,
        error: tilo_actions::ActionFailure {
            code: code.into(),
            message: message.into(),
            details: None,
            retryable: true,
        },
    }
}

#[cfg(test)]
pub(crate) mod signed_test_support {
    use super::super::{
        AppBrokerState, DurableInvocation, FanoutState, InvocationKey, PeerPublisher,
        person_id_for_root, published_invocation::InvocationCaller,
    };
    use crate::collab_app_broker::tests::presentation;
    use crate::services::ProcessServices;
    use crate::test_support::{Workspace, WorkspaceTree};
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use tilo_actions::remote::{ActionCallError, Caller, InvocationReceipt, InvokeRequest};

    struct NativeOwnerReceipts {
        owner: Arc<tilo_peer_state::owner::DeviceWorkspaces>,
        workspace: String,
    }

    impl tilo_broker_core::workspace_commits::WorkspaceCommits for NativeOwnerReceipts {
        fn projects_workspace(&self, _: tilo_desktop_model::WorkspaceId) -> bool {
            true
        }

        fn health(&self) -> Result<(), String> {
            let workspace = tilo_desktop_model::WorkspaceId::parse(&self.workspace).unwrap();
            self.owner.with_current(workspace, |_| Ok(()))
        }

        fn effect(
            &self,
            workspace: String,
            redacted: Vec<u8>,
        ) -> tilo_broker_core::workspace_commits::EffectFuture {
            let owner = self.owner.clone();
            Box::pin(async move {
                let workspace = tilo_desktop_model::WorkspaceId::parse(&workspace)
                    .ok_or_else(|| "invalid workspace".to_owned())?;
                let (device, receipt) = owner.with_current(workspace, |view| {
                    let receipt: tilo_actions::receipt::WorkspaceEffectReceipt =
                        serde_json::from_slice(&redacted).map_err(|error| error.to_string())?;
                    Ok((view.device().clone(), receipt))
                })?;
                owner.record_effect(workspace, &device, &receipt, tilo_clock::wall())
            })
        }
    }

    pub(crate) struct Authority {
        certificate: tilo_user_identity::DeviceCert,
        pub revoked: AtomicBool,
        /// This host runs on another computer than the one its certificate is: the device whose
        /// person it serves is not the one this host is.
        pub elsewhere: AtomicBool,
        time: Mutex<crate::policy_clock::PolicyTime>,
        replace_time_on_authorize: Mutex<Option<crate::policy_clock::PolicyTime>>,
    }

    impl Authority {
        pub fn replace_time_on_authorize(&self, time: crate::policy_clock::PolicyTime) {
            *self.replace_time_on_authorize.lock().unwrap() = Some(time);
        }
    }

    impl crate::certificate_authority::CertificateAuthority for Authority {
        fn policy_time(&self) -> Result<Option<crate::policy_clock::PolicyTime>, String> {
            Ok(Some(self.time.lock().unwrap().clone()))
        }

        fn authorize(
            &self,
            _workspace: uuid::Uuid,
            certificate: &tilo_user_identity::DeviceCert,
        ) -> Result<(), String> {
            let replacement = self.replace_time_on_authorize.lock().unwrap().take();
            if let Some(time) = replacement {
                *self.time.lock().unwrap() = time;
            }
            if self.revoked.load(Ordering::SeqCst) || certificate != &self.certificate {
                return Err("device is no longer enrolled".into());
            }
            tilo_user_identity::verify_device_cert(certificate).map_err(|error| error.to_string())
        }

        fn device(&self) -> Option<[u8; 32]> {
            (!self.elsewhere.load(Ordering::SeqCst)).then_some(self.certificate.device_public_key)
        }

        fn person(&self) -> Option<[u8; 32]> {
            Some(self.certificate.user_public_key)
        }
    }

    pub(crate) struct Fixture {
        pub state: Arc<AppBrokerState>,
        pub caller: Caller,
        pub origin: InvocationCaller,
        pub authority: Arc<Authority>,
        pub workspace: String,
        pub tree: crate::test_support::WorkspaceTreeHandle,
        certified_host: Option<Arc<dyn tilo_actions::remote::ActionProvider>>,
        _fanout: Arc<FanoutState>,
        /// The device's key and environment, kept for as long as this lives.
        home: crate::test_support::ProvisionedHome,
        clock: crate::policy_clock::OwnerPolicyClock,
        policy_origin: crate::policy_clock::PolicyOrigin,
    }

    impl Fixture {
        pub fn new_policy_origin(&self) -> crate::policy_clock::PolicyOrigin {
            self.clock.new_origin()
        }

        pub fn retire_policy_origin(&self) {
            self.policy_origin.invalidate();
        }

        /// The fixture in the process's shared test workspace, or, when `fresh`, in a
        /// workspace of its own that no other fixture in the process opened.
        pub fn new(services: ProcessServices, fresh: bool) -> Self {
            let home = crate::test_support::ProvisionedHome::new();
            let (key, certificate) =
                tilo_identity::trusted_device::current(crate::test_support::FIXTURE_WORKSPACE)
                    .unwrap();
            let owner = Arc::new(
                tilo_peer_state::owner::open_file(&home.root().join("native.json")).unwrap(),
            );
            // A fixture in a workspace of its own founds one: a workspace no other fixture in
            // this process opened, which its host therefore signs nothing for.
            let named = if fresh {
                tilo_desktop_model::WorkspaceId::new().to_string()
            } else {
                crate::test_support::FIXTURE_WORKSPACE.to_owned()
            };
            tilo_peer_state::owner::testing::add_interactive_device_in(
                &owner,
                &key,
                &certificate,
                &named,
            )
            .unwrap();
            let mut workspace = Workspace::new(
                tilo_desktop_model::WorkspaceId::parse(&named).unwrap(),
                "Host actions",
            );
            let workspace_id = workspace.id().to_string();
            let publisher = PeerPublisher::with_commits(Arc::new(NativeOwnerReceipts {
                owner,
                workspace: workspace_id.clone(),
            }));
            let person = person_id_for_root(certificate.user_public_key);
            workspace.policy.set_owner(person.clone());
            let mut tree = WorkspaceTree::default();
            tree.workspaces.push(workspace);
            let tree = tree.shared();
            let clock = crate::policy_clock::OwnerPolicyClock::new().unwrap();
            let policy_origin = clock.new_origin();
            let authority = Arc::new(Authority {
                certificate: certificate.clone(),
                revoked: AtomicBool::new(false),
                elsewhere: AtomicBool::new(false),
                time: Mutex::new(policy_origin.capture().unwrap()),
                replace_time_on_authorize: Mutex::new(None),
            });
            let config = crate::NativePeerBrokerConfig {
                journal_root: home.root().join("journal"),
                certificate_authority: authority.clone(),
            };
            let fanout = Arc::new(FanoutState::new());
            let (state, _) = AppBrokerState::new_configured(
                &fanout,
                publisher,
                // A fresh fixture's host has opened nothing: its tree is handed as it is, never
                // through the authority that serves (and so opens) a fixture's workspaces.
                Some(if fresh {
                    Arc::new(tree.clone()) as crate::services::WorkspaceAuthorityHandle
                } else {
                    tree.authority()
                }),
                None,
                Some(&config),
                services,
            );
            let verified = state
                .verify_action_caller(
                    &workspace_id,
                    &presentation(&workspace_id, &certificate, &key),
                )
                .unwrap();
            let origin = InvocationCaller::Local {
                route: super::super::CrdtRoute::cluster(&workspace_id),
                admitted: Box::new(verified.admitted),
                time: state.registered_policy_time().unwrap(),
                pressed: false,
            };
            Self {
                state,
                caller: Caller::local_person(person).in_workspace(workspace_id.clone()),
                origin,
                authority,
                workspace: workspace_id,
                tree,
                certified_host: None,
                _fanout: fanout,
                home,
                clock,
                policy_origin,
            }
        }

        pub fn new_certified(services: ProcessServices) -> Self {
            Self::certified(services, false)
        }

        pub fn new_certified_foreign(services: ProcessServices) -> Self {
            Self::certified(services, true)
        }

        /// The certified fixture, its caller foreign when `foreign`: what
        /// [`Self::new_certified_foreign`] and [`Self::new_certified`] make for a test that
        /// iterates both.
        pub(crate) fn certified(services: ProcessServices, foreign: bool) -> Self {
            let mut fixture = Self::new(services, false);
            let (key, certificate) =
                tilo_identity::trusted_device::current(&fixture.workspace).unwrap();
            // The evidence this fixture's broker keeps is signed as the device it acts as.
            tilo_invocation_journal::serve_as(certificate.clone(), Arc::new(key.clone()));
            tilo_invocation_journal::opened(&fixture.workspace);
            let presentation = presentation(&fixture.workspace, &certificate, &key);
            fixture.caller =
                Caller::authenticated(certificate.user_public_key, certificate.device_public_key)
                    .in_workspace(&fixture.workspace)
                    .from_foreign_device(foreign)
                    .in_new_execution();
            fixture.certified_host = Some(
                fixture
                    .state
                    .certified_local_action_provider(&fixture.caller, &presentation, false)
                    .unwrap(),
            );
            fixture.origin = InvocationCaller::Certified {
                caller: Box::new(
                    fixture
                        .state
                        .verify_action_caller(&fixture.workspace, &presentation)
                        .unwrap(),
                ),
                foreign_restriction: foreign,
            };
            fixture
        }

        fn owner(&self) -> super::super::InvocationOwner {
            match &self.origin {
                InvocationCaller::Certified { caller, .. } => caller.owner().unwrap(),
                InvocationCaller::Local { admitted, .. } => {
                    let certificate = admitted.certificate.as_ref().unwrap();
                    super::super::InvocationOwner::AuthenticatedLocal {
                        root: certificate.user_public_key,
                        device: certificate.device_public_key,
                        agent: None,
                    }
                }
                InvocationCaller::NativePerson { .. } | InvocationCaller::Shortcut(_) => {
                    panic!("authenticated ownership")
                }
            }
        }

        pub fn invoke(
            &self,
            request: &InvokeRequest,
        ) -> Result<InvocationReceipt, ActionCallError> {
            let pending = match &self.certified_host {
                Some(host) => host.invoke(&self.caller, request.clone()),
                None => self.state.action_invoke_with_origin(
                    &self.caller,
                    None,
                    None,
                    Some(&self.origin),
                    request,
                ),
            };
            pending
                .wait_timeout(tilo_test_env::hang_bound())
                .ok()
                .flatten()
                .expect("host admission answers immediately")
        }

        pub fn query(&self, provider: &str) -> tilo_actions::remote::CataloguePage {
            let query = tilo_actions::remote::CatalogueQuery {
                provider: Some(provider.into()),
                ..Default::default()
            };
            let pending = match &self.certified_host {
                Some(host) => host.query(&self.caller, query),
                None => {
                    self.state
                        .action_query_with_origin(&self.caller, Some(&self.origin), &query)
                }
            };
            pending
                .wait_timeout(tilo_test_env::hang_bound())
                .ok()
                .flatten()
                .expect("catalogue answers immediately")
                .expect("the certified caller may query")
        }

        #[allow(
            clippy::significant_drop_tightening,
            reason = "the test keeps its fixture and guards alive through its assertions"
        )]
        pub fn admission_check(&self, request: &InvokeRequest) -> Box<dyn Fn() + Send> {
            let key = InvocationKey {
                workspace: self.workspace.clone(),
                host: self.state.invocation_host().unwrap(),
                owner: self.owner(),
                invocation: request.invocation,
            };
            let state = Arc::downgrade(&self.state);
            Box::new(move || {
                let state = state.upgrade().expect("host is live at dispatch");
                let guard = state.journal.lock().unwrap();
                let journal = guard.as_ref().unwrap().as_ref().unwrap();
                let record = journal
                    .lookup(&key)
                    .unwrap()
                    .expect("durable before dispatch");
                assert!(record.admission.is_some(), "signed before dispatch");
                assert!(record.terminal.is_none(), "not yet completed");
                assert!(
                    matches!(record.update, tilo_actions::InvocationUpdate::Accepted { invocation } if invocation == key.invocation)
                );
            })
        }

        #[allow(
            clippy::significant_drop_tightening,
            reason = "the test keeps its fixture and guards alive through its assertions"
        )]
        pub fn record(&self, request: &InvokeRequest) -> DurableInvocation {
            let guard = self.state.journal.lock().unwrap();
            let journal = guard.as_ref().unwrap().as_ref().unwrap();
            journal
                .lookup(&InvocationKey {
                    workspace: self.workspace.clone(),
                    host: journal.host(),
                    owner: self.owner(),
                    invocation: request.invocation,
                })
                .unwrap()
                .expect("durable host admission")
        }

        pub fn fail_next_barrier(&self) {
            self.state
                .journal
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .as_mut()
                .unwrap()
                .fail_at = Some(tilo_invocation_journal::BarrierFailure::File);
        }

        pub fn reopen_journal(&self) {
            let mut guard = self.state.journal.lock().unwrap();
            drop(guard.as_mut().unwrap().take());
            *guard = Ok(Some(
                super::super::InvocationJournal::open(&self.home.root().join("journal")).unwrap(),
            ));
        }

        pub fn assert_signed(&self, request: &InvokeRequest, terminal: bool) -> DurableInvocation {
            assert!(
                tilo_invocation_journal::serves_a_signer(),
                "no host names what signs this process's receipts"
            );
            let record = self.record(request);
            let admission = record.admission.as_ref().expect("signed admission");
            let receipt = admission.public_receipt();
            tilo_invocation_journal::action_evidence::verify(receipt, &receipt.facts).unwrap();
            assert_eq!(receipt.facts.invocation, request.invocation);
            assert_eq!(receipt.facts.workspace, self.workspace);
            assert_eq!(receipt.facts.resource, request.target.address.resource);
            assert_eq!(receipt.facts.action, request.target.address.action);
            assert!(record.admitted_request_is(&serde_json::to_value(request).unwrap()));
            if terminal {
                tilo_invocation_journal::action_evidence::verify_terminal(
                    record.terminal.as_ref().expect("signed terminal"),
                    receipt,
                )
                .unwrap();
            } else {
                assert!(record.terminal.is_none(), "admission is not execution");
            }
            record
        }
    }
}

#[cfg(test)]
mod identity_admin_tests {
    use super::super::AppBrokerState;
    use super::super::action_provider::RowScope;
    use crate::test_support::{Grants as _, Workspace, WorkspaceId, WorkspaceTree};
    use std::sync::{Arc, Mutex};
    use tilo_actions::remote::admitted::top_level;
    use tilo_actions::remote::{
        ActionCallError, ActionProvider, Admitted, Caller, Completer, Confirmation, InvokeArgument,
        InvokeRequest, Outcome, Pending, RemoteActionMessage, pending,
    };
    use tilo_server_protocol::device_tickets;
    use tilo_workspace_service::workspaces::providers::{Providers, Reach};

    /// The host's identity store, in its place: it records each step it was
    /// asked to start and answers when the test completes it.
    #[derive(Default)]
    struct Host {
        started: Mutex<Vec<(String, tilo_actions::Actor, String)>>,
        answers: Mutex<Vec<Completer<Outcome>>>,
        admission_check: Mutex<Option<Box<dyn Fn() + Send>>>,
    }

    /// `host` registered on this device as the identity store's provider.
    fn providers(host: Arc<Host>) -> Providers {
        let providers = Providers::default();
        providers.provide(
            device_tickets::PROVIDER,
            "so.tilo.settings",
            Reach::ThisDevice,
            host as Arc<dyn ActionProvider + Send + Sync>,
        );
        providers
    }

    fn contract(step: &str) -> tilo_actions::ActionContract {
        match step {
            device_tickets::IDENTITIES => tilo_actions::ActionContract::view(),
            _ => tilo_actions::ActionContract {
                kind: tilo_actions::ActionKind::Outside,
                risk: tilo_actions::RiskLevel::Privileged,
                confirmation: tilo_actions::ConfirmationPolicy::Confirm,
                ..tilo_actions::ActionContract::default()
            },
        }
    }

    impl tilo_actions::remote::Admits for Host {
        const PROVIDER: &'static str = device_tickets::PROVIDER;
        const APP: &'static str = "so.tilo.settings";

        fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
            top_level(Host::descriptors())
        }

        fn start(
            &self,
            caller: &Caller,
            request: &InvokeRequest,
            _admitted: &Admitted,
        ) -> Result<Pending<Outcome>, String> {
            if let Some(check) = self.admission_check.lock().unwrap().as_ref() {
                check();
            }
            let workspace = caller
                .workspace()
                .ok_or("the step was asked in no workspace")?;
            self.started.lock().unwrap().push((
                workspace.to_owned(),
                tilo_broker_core::BrokerActor::for_caller(caller)
                    .actor()
                    .clone(),
                request.target.address.action.clone(),
            ));
            let (answer, pending) = pending();
            self.answers.lock().unwrap().push(answer);
            Ok(pending)
        }
    }

    impl Host {
        fn descriptors() -> Vec<tilo_actions::ActionDescriptor> {
            device_tickets::IDENTITY_STEPS
                .into_iter()
                .map(|step| tilo_actions::ActionDescriptor {
                    did: None,
                    state: tilo_actions::ActionState::default(),
                    semantic_identity: None,
                    address: tilo_actions::ActionAddress::new(device_tickets::RESOURCE, step),
                    resource_kind: device_tickets::RESOURCE.into(),
                    resource_label: "Identities".into(),
                    action_label: step.into(),
                    keywords: Vec::new(),
                    icon: None,
                    description: None,
                    locus: tilo_actions::ExecutionLocus::default(),
                    kind: tilo_actions::OperationKind::Effect,
                    contract: contract(step),
                    input: tilo_actions::InputSpec::None,
                    params: Vec::new(),
                    view: None,
                })
                .collect()
        }
    }

    fn broker(host: Arc<Host>) -> (Arc<AppBrokerState>, String, String) {
        let owner = hex::encode([41; 32]);
        let mut workspace = Workspace::new(WorkspaceId::from_u128(9), "Identities");
        workspace.policy.set_owner(owner.clone());
        let workspace_id = workspace.id().to_string();
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let (state, _bridge_rx) = AppBrokerState::test_state(
            Some(tree.shared().authority()),
            crate::services::ProcessServices {
                providers: Some(providers(host)),
                ..Default::default()
            },
        );
        (state, owner, workspace_id)
    }

    /// A native host's device, which never certifies anyone here.
    struct NoDevice;

    /// The device a host runs on, of `person`: the one it is now, which a test moves.
    struct ThisDevice {
        device: Mutex<[u8; 32]>,
        person: [u8; 32],
    }

    impl crate::certificate_authority::CertificateAuthority for ThisDevice {
        fn authorize(
            &self,
            _workspace: uuid::Uuid,
            _certificate: &tilo_user_identity::DeviceCert,
        ) -> Result<(), String> {
            Ok(())
        }

        fn device(&self) -> Option<[u8; 32]> {
            Some(*self.device.lock().unwrap())
        }

        fn person(&self) -> Option<[u8; 32]> {
            Some(self.person)
        }
    }

    impl crate::services::LocalPersonServices for NoDevice {
        fn certificate(
            &self,
            _workspace: &str,
            _person: &str,
        ) -> Result<tilo_user_identity::DeviceCert, String> {
            Err("no device in this test".into())
        }
    }

    tilo_test_env::scenario! {
        #[allow(
            clippy::significant_drop_tightening,
            reason = "the test keeps its fixture and guards alive through its assertions"
        )]
        fn host_steps_admit_only_certified_local_ownership;

        phase a_keyless_agent_or_person_takes_no_host_step_on_a_native_host;
        // On a native host (one with the person's device), neither an agent nor a
        // person that carries no retained ownership takes a host step: an agent
        // takes one only inside an agent session, a person only through the
        // device. Neither is taken as an actor-only caller.
        {
            let host = Arc::new(Host::default());
            let owner = hex::encode([41; 32]);
            let mut workspace = Workspace::new(WorkspaceId::from_u128(9), "Identities");
            workspace.policy.set_owner(owner.clone());
            workspace.allow_agent("planner", crate::test_support::KindSet::READ);
            let workspace_id = workspace.id().to_string();
            let mut tree = WorkspaceTree::default();
            tree.workspaces.push(workspace);
            let (state, _bridge_rx) = AppBrokerState::test_state(
                Some(tree.shared().authority()),
                crate::services::ProcessServices {
                    providers: Some(providers(host.clone())),
                    local_person: Some(Arc::new(NoDevice)),
                    ..Default::default()
                },
            );
            let agent = Caller::local_agent("planner", owner.clone()).in_workspace(workspace_id.clone());
            assert!(
                invoked(&state, &agent, &request(device_tickets::IDENTITIES, None)).is_err(),
                "an agent outside any run takes no host step"
            );
            let person = Caller::local_person(owner).in_workspace(workspace_id);
            assert!(
                invoked(&state, &person, &request(device_tickets::IDENTITIES, None)).is_err(),
                "a person reaches a native host's steps only with the device's ownership"
            );
            assert!(host.started.lock().unwrap().is_empty());
        }

        phase a_turn_reaches_this_devices_steps_only_by_its_grant_here_and_only_as_granted;
        // A step only this device's callers reach is reached by an agent its person granted
        // this device, and decided by the agent's grants like anyone's. Running here grants
        // nothing: a turn this device's engine runs finds none of the steps while its grant
        // names another device.
        {
            use tilo_user_identity::{AgentScope, DeviceCapabilities};
            let host = Arc::new(Host::default());
            let root = ed25519_dalek::SigningKey::from_bytes(&[5; 32]);
            let person = root.verifying_key().to_bytes();
            let owner = hex::encode(person);
            let id = WorkspaceId::from_u128(9);
            let mut workspace = Workspace::new(id, "Identities");
            workspace.policy.set_owner(owner.clone());
            // Its person lets it read, and refuses it what changes things outside the workspace.
            let planner = crate::test_support::Grantee::agent("planner", owner.as_str());
            let everywhere = crate::test_support::TreePath::root();
            workspace.allow(planner.clone(), &everywhere, crate::test_support::KindSet::READ);
            workspace.deny(planner, &everywhere, crate::test_support::KindSet::OUTSIDE);
            let workspace_id = workspace.id().to_string();
            // Its person let it reach one of their devices, not the one this host runs on yet.
            let granted_device = [12; 32];
            workspace.policy.grants.push(tilo_action_policy::roles::agent_device_grant(
                &workspace_id,
                ("planner", owner.as_str()),
                &granted_device,
                tilo_action_policy::Answer::Allow,
                owner.as_str(),
            ));
            let mut tree = WorkspaceTree::default();
            tree.workspaces.push(workspace);
            let (state, _bridge_rx) = AppBrokerState::test_state(
                Some(tree.shared().authority()),
                crate::services::ProcessServices {
                    providers: Some(providers(host.clone())),
                    agents: Some(Arc::new(
                        crate::test_support::KeptAgents::default()
                            .listing(&workspace_id, ("planner", owner.as_str())),
                    )),
                    ..Default::default()
                },
            );
            let this_device = Arc::new(ThisDevice {
                device: Mutex::new([13; 32]),
                person,
            });
            assert!(
                state
                    .certificate_authority
                    .set(Arc::clone(&this_device) as _)
                    .is_ok(),
                "the host's device is set once"
            );
            // The journal that keeps who asked each of the device's steps.
            let kept = tempfile::tempdir().unwrap();
            *state.journal.lock().unwrap() = Ok(Some(
                tilo_invocation_journal::InvocationJournal::open(&kept.path().join("journal"))
                    .unwrap(),
            ));
            // The agent's own key, certified by its person for this workspace, signs each of
            // its calls as the engine signs them.
            let now = tilo_clock::unix_now_ns();
            let key = ed25519_dalek::SigningKey::from_bytes(&[6; 32]);
            let mut grant = tilo_user_identity::DeviceCert {
                user_public_key: person,
                device_public_key: key.verifying_key().to_bytes(),
                device_label: "Planner".into(),
                capabilities: DeviceCapabilities::agent_grant(AgentScope::agent_in(
                    *uuid::Uuid::parse_str(&id.to_string()).unwrap().as_bytes(),
                    "planner",
                )),
                issued_at_ns: now - 1_000_000_000,
                expires_at_ns: Some(now + 3_600_000_000_000),
                signature: [0; 64],
                issuer: None,
            };
            tilo_user_identity::sign_device_cert(&mut grant, &root).unwrap();
            let signed = |step: &str| {
                let mut asked = request(step, None);
                let signature = tilo_server_protocol::invocation::sign_invocation_now(
                    &workspace_id,
                    &asked,
                    &grant,
                    &key,
                    now,
                );
                asked.signed = Some(Box::new(signature.unwrap()));
                asked
            };
            // The turn's calls name its session, and go while its run does.
            let here = Caller::delegated_agent("planner", person, grant.device_public_key)
                .in_workspace(workspace_id.clone())
                .on_roster(1, person)
                .in_agent_session("agent-session:host-turn")
                .in_new_execution()
                .in_engine_turn_here();
            let unfound = invoked(&state, &here, &signed(device_tickets::IDENTITIES));
            assert!(
                matches!(unfound, Err(ActionCallError::UnknownAction)),
                "a turn running here, granted another device, finds none of its steps: {unfound:?}"
            );
            *this_device.device.lock().unwrap() = granted_device;
            let refused = invoked(&state, &here, &signed(device_tickets::REMOVE_IDENTITY));
            assert!(
                matches!(
                    refused,
                    Err(ActionCallError::NotPermitted | ActionCallError::Refused { .. })
                ),
                "a turn running here is refused a step its agent's grants don't cover: {refused:?}"
            );
            assert!(
                host.started.lock().unwrap().is_empty(),
                "neither call started a step"
            );
            let read = invoked(&state, &here, &signed(device_tickets::IDENTITIES));
            assert!(read.is_ok(), "a turn running here takes the step its agent may: {read:?}");
            let started = host.started.lock().unwrap().clone();
            assert!(
                matches!(started.as_slice(), [(_, actor, step)]
                    if step == device_tickets::IDENTITIES
                        && actor.agent_id() == Some("planner")),
                "the step is the agent's own, not its person's: {started:?}"
            );
            // Once the turn ended, a call in its name is refused, and starts nothing.
            here.execution_lease().unwrap().close();
            let after = invoked(&state, &here, &signed(device_tickets::IDENTITIES));
            assert!(after.is_err(), "a call of a turn that ended is refused: {after:?}");
            assert_eq!(host.started.lock().unwrap().len(), 1, "nothing more started");
        }

        phase a_host_service_is_listed_when_only_publishers_are_asked;
        // Asking only who publishes (`max_results: 0`, how an agent's paths
        // find an app) lists the host's own services beside apps' windows, and
        // builds no row; asking a service for its rows still gets them.
        {
            let host = Arc::new(Host::default());
            let (state, owner, workspace) = broker(host);
            let caller = Caller::local_person(owner).in_workspace(workspace.clone());
            let ask = |query: tilo_actions::remote::CatalogueQuery| {
                state
                    .action_query(&caller, &query)
                    .wait_timeout(tilo_test_env::hang_bound())
                    .ok()
                    .flatten()
                    .expect("the catalogue answers at once")
                    .expect("the workspace's owner may ask")
            };
            let publishers = ask(tilo_actions::remote::CatalogueQuery {
                max_results: 0,
                ..Default::default()
            });
            assert!(publishers.rows.is_empty(), "{:?}", publishers.rows);
            assert!(
                publishers.providers.iter().any(|provider| {
                    provider.provider == device_tickets::PROVIDER
                        && provider.app_id == "so.tilo.settings"
                        && provider.workspace == workspace
                        && provider.browsable
                }),
                "{:?}",
                publishers.providers
            );
            let rows = ask(tilo_actions::remote::CatalogueQuery {
                provider: Some(device_tickets::PROVIDER.into()),
                ..Default::default()
            });
            assert!(
                rows.rows
                    .iter()
                    .any(|row| row.provider == device_tickets::PROVIDER),
                "{:?}",
                rows.rows
            );
        }

        phase certified_host_steps_admit_only_nonforeign_local_ownership;
        {
            for foreign in [false, true] {
                let service = Arc::new(Host::default());
                let services = crate::services::ProcessServices {
                    providers: Some(providers(service.clone())),
                    ..Default::default()
                };
                let f = super::signed_test_support::Fixture::certified(services, foreign);
                let mut asked = request(device_tickets::REMOVE_IDENTITY, Some(crate::collab_app_broker::person_approved("workspace", tilo_actions::InvocationId::new())));
                assert_eq!(
                    f.query(&asked.target.provider).rows.is_empty(),
                    foreign,
                    "only the retained local api offers host steps"
                );
                assert!(
                    f.state
                        .eager_catalogue(
                            &f.caller,
                            super::super::action_provider::RowScope::Provider(&asked.target.provider),
                        )
                        .0
                        .is_empty(),
                    "transport keys alone do not offer local host steps"
                );
                if foreign {
                    assert!(f.invoke(&asked).is_err());
                    assert!(service.started.lock().unwrap().is_empty());
                    continue;
                }
                assert!(
                    invoked(&f.state, &f.caller, &asked).is_err(),
                    "device keys without certified local ownership are not a local api"
                );
                assert!(service.started.lock().unwrap().is_empty());
                *service.admission_check.lock().unwrap() = Some(f.admission_check(&asked));
                f.invoke(&asked).unwrap();
                f.assert_signed(&asked, false);
                assert_eq!(service.started.lock().unwrap().len(), 1);
                service
                    .answers
                    .lock()
                    .unwrap()
                    .pop()
                    .unwrap()
                    .complete(Ok(tilo_actions::ActionOutput::default()));
                f.assert_signed(&asked, true);
                f.invoke(&asked).unwrap();
                assert_eq!(service.started.lock().unwrap().len(), 1);
                f.authority
                    .revoked
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                asked.invocation = tilo_actions::InvocationId::new();
                assert!(f.invoke(&asked).is_err());
                drop(f);
                assert_eq!(service.started.lock().unwrap().len(), 1);
            }
        }

        phase host_steps_recheck_live_authority_after_blocked_durable_admission;
        {
            use std::sync::{atomic::Ordering, mpsc};
            use tilo_actions::InvocationUpdate;

            for certified in [false, true] {
                for change in [
                    "unchanged",
                    "certificate",
                    "execution",
                    "permission",
                    "time",
                ] {
                    let host = Arc::new(Host::default());
                    let services = crate::services::ProcessServices {
                        providers: Some(providers(host.clone())),
                        ..Default::default()
                    };
                    let mut f = if certified {
                        super::signed_test_support::Fixture::new_certified(services)
                    } else {
                        super::signed_test_support::Fixture::new(services, false)
                    };
                    f.caller = f.caller.clone().in_new_execution();
                    let asked = request(device_tickets::REMOVE_IDENTITY, Some(crate::collab_app_broker::person_approved("workspace", tilo_actions::InvocationId::new())));
                    let (entered, blocked) = mpsc::sync_channel(0);
                    let (release, resume) = mpsc::sync_channel(0);
                    f.state
                        .journal
                        .lock()
                        .unwrap()
                        .as_mut()
                        .unwrap()
                        .as_mut()
                        .unwrap()
                        .after_admission = Some(Box::new(move || {
                        entered.send(()).unwrap();
                        resume.recv_timeout(tilo_test_env::hang_bound()).unwrap();
                    }));
                    let result = std::thread::scope(|scope| {
                        let state = f.state.clone();
                        let caller = f.caller.clone();
                        let origin = f.origin.clone();
                        let steps = host.clone();
                        let asked = &asked;
                        let worker = scope.spawn(move || {
                            let registered = tilo_workspace_service::workspaces::providers::Registered {
                                provider: device_tickets::PROVIDER.into(),
                                app: "so.tilo.settings".into(),
                                reach: Reach::ThisDevice,
                                answers: steps as Arc<dyn ActionProvider + Send + Sync>,
                                published: Vec::new(),
                                placed_for: None,
                                in_workspace: None,
                                own_of: None,
                                served: None,
                                replaceable: false,
                            };
                            state
                                .invoke_registered(&caller, Some(&origin), None, &registered, asked)
                                .wait_timeout(tilo_test_env::hang_bound())
                                .ok()
                                .flatten()
                                .expect("the call is answered")
                        });
                        blocked.recv_timeout(tilo_test_env::hang_bound()).unwrap();
                        // The journal writer holds a signed admission but has not
                        // returned a dispatch permit. Change authority in that gap.
                        match change {
                            "certificate" => f.authority.revoked.store(true, Ordering::SeqCst),
                            "execution" => f.caller.retire_execution(),
                            "time" => f.retire_policy_origin(),
                            "permission" => f.tree.write().workspaces[0].policy.set_owner("someone-else"),
                            _ => {}
                        }
                        release.send(()).unwrap();
                        worker.join().unwrap()
                    });
                    if change == "unchanged" {
                        result.expect("unchanged ownership must still start");
                        assert_eq!(host.started.lock().unwrap().len(), 1);
                        host.answers
                            .lock()
                            .unwrap()
                            .pop()
                            .unwrap()
                            .complete(Ok(tilo_actions::ActionOutput::default()));
                        let record = f.assert_signed(&asked, true);
                        assert!(matches!(record.update, InvocationUpdate::Succeeded { .. }));
                    } else {
                        assert!(result.is_err(), "{certified}/{change}");
                        assert!(
                            host.started.lock().unwrap().is_empty(),
                            "{certified}/{change}"
                        );
                        let record = f.assert_signed(&asked, true);
                        assert!(!record.uncertain);
                        assert!(
                            matches!(record.update, InvocationUpdate::Failed { ref error, .. }
                            if error.code == "host_action_refused")
                        );
                    }
                }
            }
        }
    }

    fn request(step: &str, confirmation: Option<Confirmation>) -> InvokeRequest {
        InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation: tilo_actions::InvocationId::new(),
            target: device_tickets::target(step),
            argument: InvokeArgument::None,
            context: None,
            confirmation,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    fn invoked(
        state: &Arc<AppBrokerState>,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<tilo_actions::remote::InvocationReceipt, ActionCallError> {
        state
            .action_invoke(caller, None, None, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("admission answers at once")
    }

    tilo_test_env::scenario! {
        #[allow(
            clippy::significant_drop_tightening,
            reason = "the test keeps its fixture and guards alive through its assertions"
        )]
        fn identity_admin_is_signed_journaled_and_fail_closed;

        phase identity_admin_signs_before_start_and_retains_the_original_uuid;
        {
            let host = Arc::new(Host::default());
            let f = super::signed_test_support::Fixture::new(crate::services::ProcessServices {
                providers: Some(providers(host.clone())),
                ..Default::default()
            }, false);
            let asked = request(device_tickets::REMOVE_IDENTITY, Some(crate::collab_app_broker::person_approved("workspace", tilo_actions::InvocationId::new())));
            *host.admission_check.lock().unwrap() = Some(f.admission_check(&asked));
            let receipt = f.invoke(&asked).unwrap();
            let accepted = f.assert_signed(&asked, false);
            assert_eq!(receipt.invocation, asked.invocation);
            assert!(
                matches!(accepted.update, tilo_actions::InvocationUpdate::Accepted { invocation } if invocation == asked.invocation)
            );
            let repeated = f.invoke(&asked).unwrap();
            assert_eq!(receipt, repeated);
            assert_eq!(host.started.lock().unwrap().len(), 1);
            let mut changed = asked.clone();
            changed.argument = InvokeArgument::Text("another identity".into());
            assert!(
                f.invoke(&changed).is_err(),
                "changed retry cannot start another step"
            );
            host.answers
                .lock()
                .unwrap()
                .pop()
                .unwrap()
                .complete(Ok(tilo_actions::ActionOutput::default()));
            let completed = f.assert_signed(&asked, true);
            assert!(
                matches!(completed.update, tilo_actions::InvocationUpdate::Succeeded { invocation, .. } if invocation == asked.invocation)
            );
            assert_eq!(completed.admission, accepted.admission);
            f.reopen_journal();
            assert_eq!(f.assert_signed(&asked, true), completed);
        }

        phase identity_admin_persists_failed_and_dropped_host_outcomes;
        {
            for dropped in [false, true] {
                let host = Arc::new(Host::default());
                let f = super::signed_test_support::Fixture::new(crate::services::ProcessServices {
                    providers: Some(providers(host.clone())),
                    ..Default::default()
                }, false);
                let asked = request(device_tickets::REMOVE_IDENTITY, Some(crate::collab_app_broker::person_approved("workspace", tilo_actions::InvocationId::new())));
                f.invoke(&asked).unwrap();
                // The service has accepted the effect; losing its answer does not
                // prove that the effect failed or make it safe to repeat.
                assert_eq!(host.started.lock().unwrap().len(), 1);
                let answer = host.answers.lock().unwrap().pop().unwrap();
                if dropped {
                    drop(answer);
                } else {
                    answer.complete(Err(Box::new(tilo_actions::ActionFailure {
                        code: "identity_busy".into(),
                        message: "the identity is in use".into(),
                        details: None,
                        retryable: true,
                    })));
                }
                let completed = f.assert_signed(&asked, true);
                assert!(
                    matches!(completed.update, tilo_actions::InvocationUpdate::Failed { invocation, .. } if invocation == asked.invocation)
                );
                assert_eq!(completed.uncertain, dropped);
                assert_eq!(
                    completed.terminal.as_ref().unwrap().category,
                    if dropped {
                        tilo_invocation_journal::action_evidence::TerminalCategory::Uncertain
                    } else {
                        tilo_invocation_journal::action_evidence::TerminalCategory::Failed
                    }
                );
                f.reopen_journal();
                assert_eq!(f.assert_signed(&asked, true), completed);
                f.invoke(&asked).unwrap();
                assert_eq!(host.started.lock().unwrap().len(), 1);
            }
        }

        phase identity_admin_admission_and_completion_barriers_are_fail_closed;
        {
            for admission_failure in [false, true] {
                let host = Arc::new(Host::default());
                let f = super::signed_test_support::Fixture::new(crate::services::ProcessServices {
                    providers: Some(providers(host.clone())),
                    ..Default::default()
                }, false);
                let asked = request(device_tickets::REMOVE_IDENTITY, Some(crate::collab_app_broker::person_approved("workspace", tilo_actions::InvocationId::new())));
                if admission_failure {
                    f.fail_next_barrier();
                    assert!(f.invoke(&asked).is_err());
                    assert!(host.started.lock().unwrap().is_empty());
                    assert!(f.state.remote_job(&f.caller, &asked.invocation).is_none());
                } else {
                    let receipt = f.invoke(&asked).unwrap();
                    let job = f.state.remote_job(&f.caller, &receipt.invocation).unwrap();
                    f.fail_next_barrier();
                    host.answers
                        .lock()
                        .unwrap()
                        .pop()
                        .unwrap()
                        .complete(Ok(tilo_actions::ActionOutput::default()));
                    assert!(
                        matches!(f.state.invocation_status(job), Some(
                        tilo_actions::InvocationUpdate::Accepted { invocation }
                    ) if invocation == asked.invocation),
                        "failed durability must not publish success"
                    );
                }
            }
        }

        phase identity_admin_refuses_revoked_ownership_and_missing_signer_before_start;
        {
            for revoked in [false, true] {
                let host = Arc::new(Host::default());
                // A workspace of this fixture's own: no host opened it, so it signs nothing.
                let f = super::signed_test_support::Fixture::new(
                    crate::services::ProcessServices {
                        providers: Some(providers(host.clone())),
                        ..Default::default()
                    },
                    true,
                );
                if revoked {
                    f.authority
                        .revoked
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                }
                let asked = request(device_tickets::REMOVE_IDENTITY, Some(crate::collab_app_broker::person_approved("workspace", tilo_actions::InvocationId::new())));
                assert!(f.invoke(&asked).is_err());
                assert!(host.started.lock().unwrap().is_empty());
                assert!(f.state.remote_job(&f.caller, &asked.invocation).is_none());
            }
        }

        phase identity_admin_is_offered_to_settings_as_its_person_and_removal_asks_first;
        {
            let host = Arc::new(Host::default());
            let (state, owner, workspace) = broker(Arc::clone(&host));
            let person = Caller::local_person(owner.clone()).in_workspace(workspace.clone());

            let rows = state
                .eager_catalogue(&person, RowScope::Provider(device_tickets::PROVIDER))
                .0;
            assert_eq!(
                rows.len(),
                device_tickets::IDENTITY_STEPS.len(),
                "every step is offered to the person here"
            );
            assert!(rows.iter().all(
                |row| row.app_id == "so.tilo.settings" && row.provider == device_tickets::PROVIDER
            ));

            // Settings reaches the steps as the person using it, without
            // declaring `[actions] invoke`; another app does not.
            let list = RemoteActionMessage::Invoke(request(device_tickets::IDENTITIES, None));
            assert_eq!(
                state
                    .app_api(&person, "so.tilo.settings", &list)
                    .map(|caller| caller.acting().clone())
                    .ok(),
                Some(person.acting().clone())
            );
            assert!(state.app_api(&person, "so.tilo.notes", &list).is_err());

            for step in [
                device_tickets::USE_IDENTITY,
                device_tickets::REMOVE_IDENTITY,
                device_tickets::PROTECT_IDENTITY,
            ] {
                assert_eq!(
                    invoked(&state, &person, &request(step, None)),
                    Err(ActionCallError::asks(
                        tilo_actions::remote::asked::AskedFacts {
                            on: Some("Identities".into()),
                            name: step.into(),
                            verb: step.into(),
                            destructive: true,
                            plural: Some("Identities".into()),
                            kind: device_tickets::RESOURCE.into(),
                            effect: Some(tilo_actions::ActionKind::Outside),
                            ..tilo_actions::remote::asked::AskedFacts::default()
                        }
                    )),
                    "{step} needs the person's confirmation, and says what it would do"
                );
            }
            assert!(host.started.lock().unwrap().is_empty(), "nothing started");

            // Listing asks nothing: the person sees their own identities.
            invoked(&state, &person, &request(device_tickets::IDENTITIES, None)).expect("listed");
            host.started.lock().unwrap().clear();
            host.answers.lock().unwrap().clear();

            let receipt = invoked(
                &state,
                &person,
                &request(device_tickets::REMOVE_IDENTITY, Some(crate::collab_app_broker::person_approved("workspace", tilo_actions::InvocationId::new()))),
            )
            .expect("admitted");
            assert_eq!(
                *host.started.lock().unwrap(),
                [(
                    workspace,
                    tilo_actions::MemberId::person(owner).into(),
                    device_tickets::REMOVE_IDENTITY.to_owned()
                )]
            );
            let job = state
                .remote_job(&person, &receipt.invocation)
                .expect("the invocation has a job");
            assert!(matches!(
                state.invocation_status(job),
                Some(tilo_actions::InvocationUpdate::Accepted { .. })
            ));
            let answer = host.answers.lock().unwrap().pop().expect("started");
            answer.complete(Ok(tilo_actions::ActionOutput {
                value: Some(serde_json::json!({"removed": "work"})),
                resources: Vec::new(),
            }));
            assert!(matches!(
                state.invocation_status(job),
                Some(tilo_actions::InvocationUpdate::Succeeded { .. })
            ));
        }

        phase identity_admin_is_refused_to_strangers_remote_devices_and_unconfined_callers;
        {
            let host = Arc::new(Host::default());
            let (state, owner, workspace) = broker(Arc::clone(&host));

            // A person the workspace's policy grants nothing is offered no step that
            // changes the identity, and the broker refuses one before the host
            // hears of it.
            let stranger = Caller::local_person(hex::encode([7; 32])).in_workspace(workspace.clone());
            let offered = state
                .eager_catalogue(&stranger, RowScope::Provider(device_tickets::PROVIDER))
                .0;
            assert!(
                offered.iter().all(|row| row
                    .action
                    .as_ref()
                    .is_some_and(
                        |descriptor| descriptor.contract.risk != tilo_actions::RiskLevel::Privileged
                    )),
                "{offered:?}"
            );
            for step in [
                device_tickets::USE_IDENTITY,
                device_tickets::PROTECT_IDENTITY,
                device_tickets::REMOVE_IDENTITY,
            ] {
                assert!(
                    invoked(
                        &state,
                        &stranger,
                        &request(step, Some(crate::collab_app_broker::person_approved("workspace", tilo_actions::InvocationId::new())))
                    )
                    .is_err(),
                    "{step} is refused to a stranger"
                );
            }

            // A remote device, or a caller confined to no workspace, is never offered
            // this machine's identity store.
            let remote = Caller::authenticated([41; 32], [42; 32]).in_workspace(workspace);
            assert!(
                state
                    .eager_catalogue(&remote, RowScope::Provider(device_tickets::PROVIDER))
                    .0
                    .is_empty()
            );
            assert!(invoked(&state, &remote, &request(device_tickets::IDENTITIES, None)).is_err());
            let unconfined = Caller::local_person(owner);
            assert!(invoked(&state, &unconfined, &request(device_tickets::IDENTITIES, None)).is_err());
            assert!(host.started.lock().unwrap().is_empty(), "nothing started");
        }
    }
}

/// An agent's key acts with no more than its person holds now: its own run, admitted on the key
/// ([`super::AgentsPerson::Key`]), is decided on every call by its person's role as it stands, so
/// a right the person loses mid-run is the agent's no more on its next call.
#[cfg(test)]
mod agent_key_cap_tests {
    use super::signed_test_support::Fixture;
    use crate::test_support::{Grantee, Grants as _, KindSet};
    use std::sync::Arc;
    use tilo_actions::remote::{
        ActionProvider as _, Admits, Admitted, Caller, InvokeRequest, Outcome, Pending,
        RemoteActionTarget, admitted::top_level,
    };
    use tilo_workspace_service::workspaces::providers::{Providers, Reach};

    const APP: &str = "so.example.notes";
    const RESOURCE: &str = "notes:plan";

    /// A notes provider with one undoable edit: what an editor may run and a viewer may not.
    struct Notes;

    impl Admits for Notes {
        const PROVIDER: &'static str = APP;
        const APP: &'static str = APP;

        fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
            top_level(vec![tilo_actions::ActionDescriptor {
                did: None,
                state: tilo_actions::ActionState::default(),
                semantic_identity: None,
                address: tilo_actions::ActionAddress::new(RESOURCE, "edit"),
                resource_kind: "notes.note".into(),
                resource_label: "Plan".into(),
                action_label: "Edit".into(),
                keywords: Vec::new(),
                icon: None,
                description: None,
                locus: tilo_actions::ExecutionLocus::default(),
                kind: tilo_actions::OperationKind::Document,
                contract: tilo_actions::ActionContract {
                    kind: tilo_actions::ActionKind::Undoable,
                    ..tilo_actions::ActionContract::default()
                },
                input: tilo_actions::InputSpec::None,
                params: Vec::new(),
                view: None,
            }])
        }

        fn start(
            &self,
            _caller: &Caller,
            _request: &InvokeRequest,
            _admitted: &Admitted,
        ) -> Result<Pending<Outcome>, String> {
            Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())))
        }
    }

    fn edit() -> InvokeRequest {
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: APP.into(),
                address: tilo_actions::ActionAddress::new(RESOURCE, "edit"),
            },
            serde_json::Map::new(),
        )
    }

    #[test]
    fn a_key_agent_loses_a_right_its_person_loses_mid_run() {
        let ada_root = ed25519_dalek::SigningKey::from_bytes(&[48; 32]);
        let ada = super::super::person_id_for_root(ada_root.verifying_key().to_bytes());
        let (_key, certificate) = tilo_workspace_service::workspaces::fixtures::device_cert(
            &ada_root,
            "Ada's backend",
            tilo_user_identity::DeviceCapabilities::agent_grant(
                tilo_user_identity::AgentScope::AllWorkspaces,
            ),
        );
        let agent = tilo_member_types::key_agent_id(&certificate.device_public_key);
        let providers = Providers::default();
        providers.provide(
            APP,
            APP,
            Reach::Devices,
            Arc::new(Notes) as Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
        );
        let f = Fixture::new(
            crate::services::ProcessServices {
                providers: Some(providers),
                agents: Some(Arc::new(
                    crate::test_support::KeptAgents::default()
                        .listing(crate::test_support::FIXTURE_WORKSPACE, (&agent, &ada)),
                )),
                ..Default::default()
            },
            false,
        );
        {
            let mut tree = f.tree.write();
            let workspace = &mut tree.workspaces[0];
            workspace
                .policy
                .add_member(ada.clone(), tilo_action_policy::Role::Editor);
            workspace.allow(
                Grantee::agent(agent.clone(), ada.clone()),
                &crate::test_support::TreePath::root(),
                KindSet::READ_UNDOABLE,
            );
            drop(tree);
        }
        // The key's caller, as the link that verified it names it: the agent, for Ada.
        let caller = Caller::delegated_agent(
            agent.clone(),
            certificate.user_public_key,
            certificate.device_public_key,
        )
        .in_workspace(&f.workspace)
        .from_foreign_device(true)
        .in_new_execution();
        // A caller on another key than the certificate names is no run of it.
        let other = ed25519_dalek::SigningKey::from_bytes(&[61; 32]);
        let stranger = Caller::delegated_agent(
            agent.clone(),
            certificate.user_public_key,
            other.verifying_key().to_bytes(),
        )
        .in_workspace(&f.workspace)
        .from_foreign_device(true)
        .in_new_execution();
        assert_eq!(
            f.state
                .certified_agent_run(
                    &stranger,
                    super::super::AgentsPerson::Key(&certificate),
                    (&agent, Some(&certificate)),
                )
                .err()
                .as_deref(),
            Some("caller is not the agent its link verified"),
            "a key that is not the certificate's is refused"
        );
        let run = f
            .state
            .certified_agent_run(
                &caller,
                super::super::AgentsPerson::Key(&certificate),
                (&agent, Some(&certificate)),
            )
            .expect("the key's own run is admitted as its agent");
        let call = || {
            run.invoke(&caller, edit())
                .wait_timeout(tilo_test_env::hang_bound())
                .ok()
                .flatten()
                .expect("answered at once")
        };
        call().expect("an editor's agent edits the note");

        f.tree.write().workspaces[0]
            .policy
            .add_member(ada, tilo_action_policy::Role::Viewer);
        let refused = call().expect_err("a viewer's agent edits nothing");
        assert!(
            matches!(refused, tilo_actions::remote::ActionCallError::NotPermitted),
            "refused as its person now is: {refused:?}"
        );
    }

    /// A workspace's record that lists the agent `scout` for whoever runs it.
    struct Scout;

    impl crate::services::AgentRoster for Scout {
        fn listed(&self, _: &str) -> Vec<crate::services::ListedAgent> {
            Vec::new()
        }

        fn lists(&self, _: &str, agent: &tilo_member_types::MemberId) -> bool {
            agent.as_agent().is_some_and(|(id, _)| id == "scout")
        }
    }

    /// `Notes` as this device's provider of the app.
    fn notes() -> Providers {
        let providers = Providers::default();
        providers.provide(
            APP,
            APP,
            Reach::Devices,
            Arc::new(Notes) as Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
        );
        providers
    }

    /// `call` once, answered at once.
    fn answered(
        run: &Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
        caller: &Caller,
    ) -> Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>
    {
        run.invoke(caller, edit())
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("answered at once")
    }

    /// An agent the person's own device runs for them, on their admission, holds no more than
    /// they hold now either: demoted mid-run, they take the agent's right with them.
    #[test]
    fn a_device_agent_loses_a_right_its_person_loses_mid_run() {
        let services = crate::services::ProcessServices {
            providers: Some(notes()),
            ..Default::default()
        };
        let f = Fixture::new_certified(crate::services::ProcessServices {
            agents: Some(Arc::new(Scout)),
            ..services
        });
        let person = f.caller.acting().person_id().unwrap().to_owned();
        {
            let mut tree = f.tree.write();
            let policy = &mut tree.workspaces[0].policy;
            // Another person owns the workspace: this device's person is an editor there.
            policy.set_owner(hex::encode([60; 32]));
            policy.add_member(person.clone(), tilo_action_policy::Role::Editor);
            tree.workspaces[0].allow(
                Grantee::agent("scout", person.clone()),
                &crate::test_support::TreePath::root(),
                KindSet::READ_UNDOABLE,
            );
        }
        let (key, certificate) = tilo_identity::trusted_device::current(&f.workspace).unwrap();
        let presentation =
            crate::collab_app_broker::tests::presentation(&f.workspace, &certificate, &key);
        let run = f
            .state
            .certified_agent_run(&f.caller, presentation.as_slice(), ("scout", None))
            .expect("the person's agent is admitted on their admission");
        let agent = Caller::delegated_agent(
            "scout",
            certificate.user_public_key,
            certificate.device_public_key,
        )
        .in_workspace(&f.workspace)
        .in_new_execution();
        answered(&run, &agent).expect("an editor's agent edits the note");

        f.tree.write().workspaces[0]
            .policy
            .add_member(person, tilo_action_policy::Role::Viewer);
        let refused = answered(&run, &agent).expect_err("a viewer's agent edits nothing");
        assert!(
            matches!(refused, tilo_actions::remote::ActionCallError::NotPermitted),
            "refused as its person now is: {refused:?}"
        );
    }

    /// A page opened with an agent's grant as its evidence acts as no person: the grant is the
    /// agent's, and a call made with it is never its person's.
    #[test]
    fn a_view_opened_with_an_agents_grant_never_acts_as_its_person() {
        let f = Fixture::new(crate::services::ProcessServices::default(), false);
        let root = ed25519_dalek::SigningKey::from_bytes(&[49; 32]);
        let person = super::super::person_id_for_root(root.verifying_key().to_bytes());
        f.tree.write().workspaces[0]
            .policy
            .add_member(person, tilo_action_policy::Role::Editor);
        let (_key, grant) = tilo_workspace_service::workspaces::fixtures::device_cert(
            &root,
            "Their backend",
            tilo_user_identity::DeviceCapabilities::agent_grant(
                tilo_user_identity::AgentScope::AllWorkspaces,
            ),
        );
        let opened = Caller::authenticated(grant.user_public_key, grant.device_public_key)
            .in_workspace(&f.workspace);
        assert_eq!(
            f.state
                .certified_origin(&opened, &grant, false)
                .err()
                .as_deref(),
            Some("an agent's key acts in its agent's own run, never as its person"),
        );
    }

    /// A fixture whose workspace has Ada (root `[50; 32]`) as an editor and lists `agents` of
    /// hers, with a key `capabilities` of hers certified for, on its own device key.
    fn ada_with(
        agents: &[&str],
        capabilities: impl FnOnce([u8; 16]) -> tilo_user_identity::DeviceCapabilities,
    ) -> (Fixture, String, tilo_user_identity::DeviceCert) {
        let root = ed25519_dalek::SigningKey::from_bytes(&[50; 32]);
        let ada = super::super::person_id_for_root(root.verifying_key().to_bytes());
        let workspace = *uuid::Uuid::parse_str(crate::test_support::FIXTURE_WORKSPACE)
            .unwrap()
            .as_bytes();
        let (_key, certificate) = tilo_workspace_service::workspaces::fixtures::device_cert(
            &root,
            "Ada's key",
            capabilities(workspace),
        );
        let key_agent = tilo_member_types::key_agent_id(&certificate.device_public_key);
        let listed = agents
            .iter()
            .map(|agent| {
                if *agent == "key" {
                    key_agent.as_str()
                } else {
                    agent
                }
            })
            .fold(crate::test_support::KeptAgents::default(), |kept, agent| {
                kept.listing(crate::test_support::FIXTURE_WORKSPACE, (agent, &ada))
            });
        let f = Fixture::new(
            crate::services::ProcessServices {
                agents: Some(Arc::new(listed)),
                ..Default::default()
            },
            false,
        );
        f.tree.write().workspaces[0]
            .policy
            .add_member(ada.clone(), tilo_action_policy::Role::Editor);
        (f, ada, certificate)
    }

    /// A press signed on a page with an agent's key is that agent's, acting for its person, never
    /// the person's own; one whose agent the workspace does not list is refused.
    #[test]
    fn a_press_signed_with_an_agents_key_is_the_agents() {
        let (f, ada, certificate) = ada_with(&["key"], |workspace| {
            tilo_user_identity::DeviceCapabilities::agent_grant(
                tilo_user_identity::AgentScope::Workspace(workspace),
            )
        });
        let agent = tilo_member_types::key_agent_id(&certificate.device_public_key);
        let (caller, _) = f
            .state
            .signed_press(&f.workspace, APP, (&certificate, None))
            .expect("the agent's press is admitted");
        assert_eq!(caller.acting().agent_id(), Some(agent.as_str()));
        assert_eq!(caller.acting().acted_for_person(), Some(ada.as_str()));
        assert_eq!(
            caller.acting().person_id(),
            None,
            "never the person's own press"
        );

        let (unlisted, _, certificate) = ada_with(&[], |workspace| {
            tilo_user_identity::DeviceCapabilities::agent_grant(
                tilo_user_identity::AgentScope::Workspace(workspace),
            )
        });
        assert!(
            unlisted
                .state
                .signed_press(&unlisted.workspace, APP, (&certificate, None))
                .is_err(),
            "an agent the workspace does not list presses nothing"
        );
    }

    /// A key its person made for their own programs whose grant names an agent is that agent on
    /// every route: its press is the agent's, and it never stands as its person.
    #[test]
    fn a_server_key_naming_an_agent_is_the_agent() {
        let (f, ada, certificate) = ada_with(&["scout"], |workspace| {
            tilo_user_identity::DeviceCapabilities::own_key_grant(
                tilo_user_identity::AgentScope::agent_in(workspace, "scout"),
            )
        });
        let (caller, _) = f
            .state
            .signed_press(&f.workspace, APP, (&certificate, None))
            .expect("the agent's press is admitted");
        assert_eq!(caller.acting().agent_id(), Some("scout"));
        assert_eq!(caller.acting().acted_for_person(), Some(ada.as_str()));
        let opened =
            Caller::authenticated(certificate.user_public_key, certificate.device_public_key)
                .in_workspace(&f.workspace);
        assert_eq!(
            f.state
                .certified_origin(&opened, &certificate, false)
                .err()
                .as_deref(),
            Some("an agent's key acts in its agent's own run, never as its person"),
        );
    }

    /// A key its person made for their own programs that names no agent acts as them: its press
    /// and its link's run are theirs.
    #[test]
    fn a_plain_server_key_acts_as_its_person() {
        let (f, ada, certificate) = ada_with(&[], |workspace| {
            tilo_user_identity::DeviceCapabilities::own_key_grant(
                tilo_user_identity::AgentScope::Workspace(workspace),
            )
        });
        let (caller, _) = f
            .state
            .signed_press(&f.workspace, APP, (&certificate, None))
            .expect("the person's press is admitted");
        assert_eq!(caller.acting().person_id(), Some(ada.as_str()));
        assert_eq!(caller.acting().agent_id(), None);
        let opened =
            Caller::authenticated(certificate.user_public_key, certificate.device_public_key)
                .in_workspace(&f.workspace);
        f.state
            .certified_origin(&opened, &certificate, false)
            .expect("the person's own key acts as them");
    }
}

#[cfg(test)]
mod settings_documents_tests {
    use super::super::AppBrokerState;
    use crate::test_support::{
        Grantee, Grants as _, KindSet, Workspace, WorkspaceId, WorkspaceTree,
    };
    use std::sync::{Arc, Mutex};
    use tilo_action_policy::edits::{FIELD_EDIT_TAG, Weaker, weakening_tag};
    use tilo_actions::remote::admitted::top_level;
    use tilo_actions::remote::{
        ActionCallError, ActionProvider, Admitted, Caller, CatalogueQuery, Confirmation,
        InvokeArgument, InvokeRequest, Outcome, Pending, RemoteActionTarget, settings_resources,
    };
    use tilo_workspace_service::workspaces::providers::{Providers, Reach};

    const APP: &str = tilo_app_id::apps::SETTINGS;
    const RESOURCE: &str = "settings:power";

    /// The session's settings, in its place: one section whose lock delay
    /// weakens the lock when longer or never.
    struct Host {
        minutes: Mutex<u32>,
    }

    impl Host {
        fn descriptor(&self, privileged: bool) -> tilo_actions::ActionDescriptor {
            let now = self.minutes.lock().unwrap().to_string();
            tilo_actions::ActionDescriptor {
                did: None,
                state: tilo_actions::ActionState::default(),
                semantic_identity: None,
                address: tilo_actions::ActionAddress::new(RESOURCE, "field-edit"),
                resource_kind: "settings.power".into(),
                resource_label: "Power".into(),
                action_label: "Edit".into(),
                keywords: Vec::new(),
                icon: None,
                description: None,
                locus: tilo_actions::ExecutionLocus::default(),
                kind: tilo_actions::OperationKind::Document,
                contract: tilo_actions::ActionContract {
                    kind: tilo_actions::ActionKind::Undoable,
                    risk: if privileged {
                        tilo_actions::RiskLevel::Privileged
                    } else {
                        tilo_actions::RiskLevel::Low
                    },
                    tags: vec![
                        FIELD_EDIT_TAG.into(),
                        tilo_actions::ARGUMENT_RISK_TAG.into(),
                        weakening_tag(
                            "lock_minutes",
                            Some(&now),
                            Weaker::Higher { weakest: Some(0) },
                        ),
                    ],
                    ..tilo_actions::ActionContract::default()
                },
                input: tilo_actions::InputSpec::None,
                params: Vec::new(),
                view: None,
            }
        }
    }

    impl tilo_actions::remote::Admits for Host {
        const PROVIDER: &'static str = settings_resources::PROVIDER;
        const APP: &'static str = APP;

        fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
            top_level(self.descriptors())
        }

        fn start(
            &self,
            _caller: &Caller,
            request: &InvokeRequest,
            _admitted: &Admitted,
        ) -> Result<Pending<Outcome>, String> {
            let started = request.argument.to_slot();
            let json = started
                .as_deref()
                .and_then(|text| text.strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX))
                .ok_or("no edit")?;
            let arguments: serde_json::Value =
                serde_json::from_str(json).map_err(|error| error.to_string())?;
            let minutes = arguments["edit"]["value"].as_u64().ok_or("no value")?;
            *self.minutes.lock().unwrap() = u32::try_from(minutes).map_err(|e| e.to_string())?;
            Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())))
        }

        fn described(
            &self,
            address: &tilo_actions::ActionAddress,
            argument: Option<&str>,
        ) -> Option<tilo_actions::ActionDescriptor> {
            let weakens = self
                .descriptor(false)
                .contract
                .confirmation_for_argument(argument)
                != tilo_actions::ConfirmationPolicy::None;
            Some(self.descriptor(weakens)).filter(|descriptor| &descriptor.address == address)
        }
    }

    impl Host {
        fn descriptors(&self) -> Vec<tilo_actions::ActionDescriptor> {
            vec![self.descriptor(false)]
        }
    }

    /// `host` registered on this device as the person's settings provider.
    fn providers(host: Arc<Host>) -> Providers {
        let providers = Providers::default();
        providers.provide(
            settings_resources::PROVIDER,
            APP,
            Reach::ThisDevice,
            host as Arc<dyn ActionProvider + Send + Sync>,
        );
        providers
    }

    /// The settings provider as a device's section arrives from it.
    fn device_providers(host: Arc<DeviceHost>) -> Providers {
        let providers = Providers::default();
        providers.provide(
            settings_resources::PROVIDER,
            APP,
            Reach::ThisDevice,
            host as Arc<dyn ActionProvider + Send + Sync>,
        );
        providers
    }

    fn lock_after(minutes: u32, confirmation: Option<Confirmation>) -> InvokeRequest {
        InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: settings_resources::PROVIDER.into(),
                address: tilo_actions::ActionAddress::new(RESOURCE, "field-edit"),
            },
            argument: InvokeArgument::Json(
                serde_json::from_value(serde_json::json!({
                    "edit": { "path": [{ "field": "lock_minutes" }], "op": "set", "value": minutes }
                }))
                .unwrap(),
            ),
            context: None,
            confirmation,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    fn invoked(
        state: &Arc<AppBrokerState>,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<tilo_actions::remote::InvocationReceipt, ActionCallError> {
        state
            .action_invoke(caller, None, None, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("admission answers at once")
    }

    /// With no window of Settings, the session changes the person's
    /// settings: a change that weakens the lock asks the person first, and
    /// an agent's needs their own answer; a stricter one asks nothing.
    #[test]
    fn a_setting_that_weakens_asks_the_person_and_an_agent_needs_their_answer() {
        let host = Arc::new(Host {
            minutes: Mutex::new(5),
        });
        let owner = hex::encode([41; 32]);
        let mut workspace = Workspace::new(WorkspaceId::from_u128(9), "Settings");
        workspace.policy.set_owner(owner.clone());
        workspace.allow_agent("scribe", KindSet::READ);
        workspace.allow_app(Grantee::agent("scribe", owner.clone()), APP, KindSet::ALL);
        let workspace_id = workspace.id().to_string();
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let (state, _bridge_rx) = AppBrokerState::test_state(
            Some(tree.shared().authority()),
            crate::services::ProcessServices {
                providers: Some(providers(host.clone())),
                ..Default::default()
            },
        );
        let person = Caller::local_person(owner.clone()).in_workspace(workspace_id.clone());
        let agent = Caller::local_person(owner)
            .delegated_to("scribe")
            .in_workspace(workspace_id);
        let minutes = || *host.minutes.lock().unwrap();

        invoked(&state, &person, &lock_after(1, None)).expect("locking sooner asks nothing");
        assert_eq!(minutes(), 1);
        assert_eq!(
            invoked(&state, &person, &lock_after(0, None)),
            Err(ActionCallError::asks(
                tilo_actions::remote::asked::AskedFacts {
                    on: Some("Power".into()),
                    name: "Edit".into(),
                    verb: "Edit".into(),
                    plural: Some("Powers".into()),
                    kind: "settings.power".into(),
                    effect: Some(tilo_actions::ActionKind::Undoable),
                    ..tilo_actions::remote::asked::AskedFacts::default()
                }
            )),
            "never locking asks first, saying what it would change"
        );
        assert_eq!(minutes(), 1);
        invoked(
            &state,
            &person,
            &lock_after(
                10,
                Some(crate::collab_app_broker::person_approved(
                    "workspace",
                    tilo_actions::InvocationId::new(),
                )),
            ),
        )
        .expect("the person confirmed it");
        assert_eq!(minutes(), 10);

        invoked(&state, &agent, &lock_after(5, None)).expect("the agent locks sooner");
        assert_eq!(minutes(), 5);
        for confirmation in [None, Some(Confirmation::Operated)] {
            assert!(
                invoked(&state, &agent, &lock_after(0, confirmation)).is_err(),
                "an agent's own confirmation is no answer of the person's"
            );
        }
        assert_eq!(minutes(), 5, "nothing weakened");
    }

    /// A device's setting, as the service publishes it: its own section address.
    const DEVICE: &str = "abababababababababababababababababababababababababababababababab";

    fn device_section() -> String {
        format!("devices/{DEVICE}/settings/power")
    }

    /// The settings provider as a device's section arrives from it: one setter.
    struct DeviceHost;

    impl tilo_actions::remote::Admits for DeviceHost {
        const PROVIDER: &'static str = settings_resources::PROVIDER;
        const APP: &'static str = APP;

        fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
            top_level(vec![tilo_actions::ActionDescriptor {
                did: None,
                state: tilo_actions::ActionState::default(),
                semantic_identity: None,
                address: tilo_actions::ActionAddress::new(device_section(), "set-lock-minutes"),
                resource_kind: "settings.power".into(),
                resource_label: "Power".into(),
                action_label: "Lock sooner".into(),
                keywords: Vec::new(),
                icon: None,
                description: None,
                locus: tilo_actions::ExecutionLocus::default(),
                kind: tilo_actions::OperationKind::Document,
                contract: tilo_actions::ActionContract {
                    kind: tilo_actions::ActionKind::Undoable,
                    ..tilo_actions::ActionContract::default()
                },
                input: tilo_actions::InputSpec::None,
                params: Vec::new(),
                view: None,
            }])
        }

        fn start(
            &self,
            _caller: &Caller,
            _request: &InvokeRequest,
            _admitted: &Admitted,
        ) -> Result<Pending<Outcome>, String> {
            Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())))
        }
    }

    /// A workspace with an owner, and `person` a member: where a person's shell stands.
    fn studio(person: &str) -> Workspace {
        let mut workspace = Workspace::new(WorkspaceId::from_u128(9), "Studio");
        workspace.policy.set_owner(hex::encode([42; 32]));
        workspace
            .policy
            .add_member(person, tilo_action_policy::Role::Editor);
        workspace
    }

    /// The person's own workspace, which keeps their device's sections.
    fn theirs(person: &str) -> Workspace {
        let own = tilo_action_policy::roles::workspace_of_person(person)
            .expect("a person's own workspace");
        let mut workspace =
            Workspace::new(WorkspaceId::parse(&own).expect("a workspace id"), "Mine");
        workspace.policy.set_owner(person.to_owned());
        workspace
    }

    /// A device's setting is offered in its person's own workspace, never by the workspace in
    /// front: the same row is listed once the workspace that keeps it is held here.
    #[test]
    fn a_devices_settings_are_listed_where_their_person_keeps_them() {
        let person = hex::encode([41; 32]);
        let query = CatalogueQuery {
            provider: Some(settings_resources::PROVIDER.into()),
            max_results: 1024,
            ..CatalogueQuery::default()
        };
        let offered = |workspaces: Vec<Workspace>| {
            let tree = WorkspaceTree {
                desktop: tilo_desktop_model::Layout {
                    workspaces,
                    ..tilo_desktop_model::Layout::default()
                },
                ..WorkspaceTree::default()
            };
            let (state, _bridge_rx) = AppBrokerState::test_state(
                Some(tree.shared().authority()),
                crate::services::ProcessServices {
                    providers: Some(device_providers(Arc::new(DeviceHost))),
                    ..Default::default()
                },
            );
            let caller =
                Caller::local_person(person.clone()).in_workspace(studio(&person).id().to_string());
            let page = state
                .action_query(&caller, &query)
                .wait_timeout(tilo_test_env::hang_bound())
                .ok()
                .flatten()
                .expect("the catalogue answers")
                .expect("the catalogue lists the settings");
            page.rows
                .iter()
                .filter_map(|row| row.action.as_ref())
                .any(|action| action.address.resource == device_section())
        };
        assert!(
            !offered(vec![studio(&person)]),
            "the workspace in front cannot offer a device's settings"
        );
        assert!(
            offered(vec![studio(&person), theirs(&person)]),
            "the person's own workspace offers their device's settings"
        );
    }
}

#[cfg(test)]
mod this_device_verdict_tests {
    use super::super::AppBrokerState;
    use crate::test_support::{
        Answer, Grantee, KindSet, Role, Workspace, WorkspaceId, WorkspaceTree,
    };
    use std::sync::Arc;
    use tilo_actions::remote::{
        ActionCallError, Admits, Admitted, Caller, InvokeArgument, InvokeRequest, Outcome, Pending,
        RemoteActionTarget, admitted::top_level,
    };
    use tilo_workspace_service::workspaces::providers::{Providers, Reach, Registered};

    /// The provider the device's package cache answers as.
    const PROVIDER: &str = "so.tilo.packages";
    /// A member of the workspace, on a connection that is their own.
    const MEMBER: &str = "member-person";

    /// The resource `install-dev` is published on for a device.
    fn resource() -> String {
        format!("devices/{}/packages", hex::encode([7u8; 32]))
    }

    fn descriptor() -> tilo_actions::ActionDescriptor {
        let mut contract = tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Outside,
            ..tilo_actions::ActionContract::default()
        };
        contract
            .tags
            .push(tilo_actions::OWN_DEVICE_SCOPE.to_owned());
        tilo_actions::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new(resource(), "install-dev"),
            resource_kind: "devices.packages".into(),
            resource_label: "Packages".into(),
            action_label: "install-dev".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::default(),
            kind: tilo_actions::OperationKind::Effect,
            contract,
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        }
    }

    /// A device action that nothing runs in these tests: only its verdict is asked.
    struct Cache;

    impl Admits for Cache {
        const PROVIDER: &'static str = PROVIDER;
        const APP: &'static str = PROVIDER;

        fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
            top_level(vec![descriptor()])
        }

        fn described(
            &self,
            address: &tilo_actions::ActionAddress,
            _argument: Option<&str>,
        ) -> Option<tilo_actions::ActionDescriptor> {
            (address == &descriptor().address).then(descriptor)
        }

        fn start(
            &self,
            _caller: &Caller,
            _request: &InvokeRequest,
            _admitted: &Admitted,
        ) -> Result<Pending<Outcome>, String> {
            Err("nothing runs in this test".into())
        }
    }

    #[test]
    fn only_the_pressed_app_can_present_its_current_members_device() {
        use super::super::published_invocation::InvocationCaller;
        use tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER;

        let mut f = super::signed_test_support::Fixture::new(
            crate::services::ProcessServices::default(),
            false,
        );
        let mut service = registered();
        service.provider = Arc::from(WORKSPACE_GOVERNANCE_PROVIDER);
        let app = "so.example.notes";
        let limit = tilo_action_policy::Reach {
            kind: tilo_actions::ActionKind::Read,
            privileged: false,
        };
        let via = f.caller.clone().through_app(app).within(limit);
        let InvocationCaller::Local {
            route, admitted, ..
        } = &mut f.origin
        else {
            unreachable!()
        };
        *route = super::super::CrdtRoute::app(app, &f.workspace);
        admitted.worker_registration = Some(super::super::PrivateWorkerRegistration {
            identity: uuid::Uuid::new_v4(),
            route: route.clone(),
            certificate: admitted.certificate.clone().unwrap(),
        });
        f.state
            .host_workers
            .lock()
            .unwrap()
            .insert(7, route.clone(), *admitted.clone());
        assert!(
            f.state
                .pressed_member(&via, Some(&f.origin), &service)
                .is_none()
        );

        let InvocationCaller::Local { pressed, .. } = &mut f.origin else {
            unreachable!()
        };
        *pressed = true;
        let member = f
            .state
            .pressed_member(&via, Some(&f.origin), &service)
            .unwrap();
        assert_eq!(member.ceiling(), Some(limit));
        assert_eq!(member.acting(), via.acting());
        assert_eq!(member.workspace(), via.workspace());
        assert!(member.device_public_key().is_some());
        let other = f.caller.clone().through_app("so.example.other");
        assert!(
            f.state
                .pressed_member(&other, Some(&f.origin), &service)
                .is_none()
        );
        assert!(
            f.state
                .pressed_member(&via, Some(&f.origin), &registered())
                .is_none()
        );
        f.state.host_workers.lock().unwrap().remove(7);
        assert!(
            f.state
                .pressed_member(&via, Some(&f.origin), &service)
                .is_none()
        );
    }

    fn registered() -> Registered {
        Registered {
            provider: Arc::from(PROVIDER),
            app: Arc::from(PROVIDER),
            reach: Reach::ThisDevice,
            answers: Arc::new(Cache),
            published: Vec::new(),
            placed_for: None,
            in_workspace: None,
            own_of: None,
            served: None,
            replaceable: false,
        }
    }

    /// A workspace `owner` owns, `MEMBER` belongs to, where `rule` answers for the member at the
    /// device action.
    fn member_workspace(
        rule: Option<Answer>,
    ) -> (Arc<AppBrokerState>, WorkspaceId, String, String) {
        let owner = hex::encode([61u8; 32]);
        let mut workspace = Workspace::new(WorkspaceId::from_u128(61), "Packages");
        workspace.policy.set_owner(owner.clone());
        workspace.policy.add_member(MEMBER, Role::Editor);
        let workspace_id = workspace.id().to_string();
        // A path below the workspace, as the fixture's grants take it.
        let node = tilo_actions::action_node(
            &crate::test_support::TreePath::root(),
            PROVIDER,
            "devices.packages",
            &resource(),
            None,
            "install-dev",
        );
        if let Some(rule) = rule {
            use crate::test_support::Grants as _;
            workspace.answer(Grantee::person(MEMBER), &node, KindSet::ALL, rule);
        }
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let providers = Providers::default();
        let cache: Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync> = Arc::new(Cache);
        providers.provide(PROVIDER, PROVIDER, Reach::ThisDevice, cache);
        let (state, _bridge_rx) = AppBrokerState::test_state(
            Some(tree.shared().authority()),
            crate::services::ProcessServices {
                providers: Some(providers),
                ..Default::default()
            },
        );
        (state, WorkspaceId::from_u128(61), workspace_id, owner)
    }

    fn request() -> InvokeRequest {
        InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(resource(), "install-dev"),
            },
            argument: InvokeArgument::Json(serde_json::Map::new()),
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    /// The person on their own device's connection asks the device to install a development
    /// build: the workspace's rules decide it as they decide it at admission, and a rule set for
    /// the person is consulted.
    #[test]
    fn an_this_device_action_is_asked_or_denied_by_the_workspace_rules() {
        // No rule for the workspace's owner: it runs.
        let (state, id, workspace, owner) = member_workspace(None);
        let caller = Caller::own_person(owner).in_workspace(&workspace);
        assert!(
            state
                .this_device_verdict(&caller, &workspace, &registered(), &request())
                .expect("an own-device action")
                .is_ok(),
            "with no rule set, an own-device action of the person's runs"
        );

        // The member, on a connection of their own: their rule decides.
        for (rule, expected) in [
            (Answer::Ask, "confirmation_required"),
            (Answer::Deny, "not_permitted"),
        ] {
            let (state, same, workspace, _) = member_workspace(Some(rule));
            assert_eq!(same, id, "the same workspace");
            let caller = Caller::own_person(MEMBER).in_workspace(&workspace);
            let refused = state
                .this_device_verdict(&caller, &workspace, &registered(), &request())
                .expect("an own-device action")
                .expect_err("a rule the person set decides their action");
            let answered = if matches!(&refused, ActionCallError::ConfirmationRequired(_)) {
                "confirmation_required"
            } else if matches!(&refused, ActionCallError::NotPermitted) {
                "not_permitted"
            } else {
                panic!("{rule:?} answered {refused:?}, expected {expected}")
            };
            assert_eq!(answered, expected, "{rule:?} answered {refused:?}");
        }
    }
}

/// An app's call of its own provider, in a step of an invocation delivered to it: admitted on the
/// yes that invocation was given, never beyond what the app's grants let its caller do, and only
/// for the provider the device registered as that very app's own.
#[cfg(test)]
mod own_provider_tests {
    use super::super::AppBrokerState;
    use super::RegisteredAdmission;
    use crate::test_support::{
        Answer, Grantee, KindSet, Role, Workspace, WorkspaceId, WorkspaceTree,
    };
    use std::sync::Arc;
    use tilo_actions::remote::{
        ActionCallError, ActionProvider, Admits, Admitted, Caller, InvokeArgument, InvokeRequest,
        Outcome, Pending, RemoteActionTarget, Serving, admitted::top_level,
    };
    use tilo_workspace_service::workspaces::providers::{Providers, Reach};

    /// The app whose invocation calls the provider.
    const APP: &str = "so.example.mover";
    /// Another installed app.
    const OTHER: &str = "so.example.other";
    /// The provider's name: the app's, as a device names the provider it runs for an app.
    const PROVIDER: &str = APP;
    /// A member of the workspace, who started the app's invocation.
    const MEMBER: &str = "member-person";

    fn resource() -> String {
        format!("devices/{}/mover", hex::encode([9u8; 32]))
    }

    /// `start`: it reaches outside the workspace, further than the app's own invocation, which
    /// changes a record of the app's, was admitted to reach.
    fn descriptor() -> tilo_actions::ActionDescriptor {
        tilo_actions::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new(resource(), "start"),
            resource_kind: "devices.mover".into(),
            resource_label: "Mover".into(),
            action_label: "start".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::default(),
            kind: tilo_actions::OperationKind::Effect,
            contract: tilo_actions::ActionContract {
                kind: tilo_actions::ActionKind::Outside,
                ..tilo_actions::ActionContract::default()
            },
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        }
    }

    /// The provider: only its admission is asked here.
    struct Mover;

    impl Admits for Mover {
        const PROVIDER: &'static str = PROVIDER;
        const APP: &'static str = APP;

        fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
            top_level(vec![descriptor()])
        }

        fn described(
            &self,
            address: &tilo_actions::ActionAddress,
            _argument: Option<&str>,
        ) -> Option<tilo_actions::ActionDescriptor> {
            (address == &descriptor().address).then(descriptor)
        }

        fn start(
            &self,
            _caller: &Caller,
            _request: &InvokeRequest,
            _admitted: &Admitted,
        ) -> Result<Pending<Outcome>, String> {
            Err("only admission is asked in these tests".into())
        }
    }

    /// The app's invocation of its own `start` on a record of its own, delivered to the
    /// connection the app was verified as `app` on.
    struct Delivered {
        app: &'static str,
        workspace: String,
        address: tilo_actions::ActionAddress,
        contract: tilo_actions::ActionContract,
    }

    impl Serving for Delivered {
        fn invocation(&self) -> tilo_actions::InvocationId {
            tilo_actions::InvocationId(uuid::Uuid::nil())
        }
        fn app(&self) -> &str {
            self.app
        }
        fn workspace(&self) -> &str {
            &self.workspace
        }
        fn record(&self) -> &'static str {
            "record"
        }
        fn address(&self) -> &tilo_actions::ActionAddress {
            &self.address
        }
        fn kind(&self) -> tilo_actions::OperationKind {
            tilo_actions::OperationKind::Effect
        }
        fn contract(&self) -> &tilo_actions::ActionContract {
            &self.contract
        }
        fn argument(&self) -> Option<&str> {
            None
        }
        fn resource_identity(&self) -> Result<&tilo_actions::ResourceSemanticIdentity, String> {
            Err("none in this test".into())
        }
        fn recheck(&self) -> Result<(), String> {
            Ok(())
        }
    }

    /// How the provider is registered on the device.
    enum Registration {
        /// As the own provider of `package`.
        OwnOf(&'static str),
        /// As a provider of the device's, the own provider of no app.
        Device,
        /// As a program serves one over its connection under the app's id, as the person's shell
        /// serves Settings' models and accounts: decided by the app's grants, its own provider
        /// all the same never.
        Served,
    }

    /// A broker whose workspace `MEMBER` belongs to, `rule` answering for them at the provider's
    /// `start` under the app, and the provider registered as `registration` says.
    fn broker(registration: &Registration, rule: Answer) -> (Arc<AppBrokerState>, String) {
        let mut workspace = Workspace::new(WorkspaceId::from_u128(71), "Mover");
        workspace.policy.set_owner(hex::encode([71u8; 32]));
        workspace.policy.add_member(MEMBER, Role::Editor);
        let workspace_id = workspace.id().to_string();
        let node = tilo_actions::action_node(
            &crate::test_support::TreePath::root(),
            APP,
            "devices.mover",
            &resource(),
            None,
            "start",
        );
        {
            use crate::test_support::Grants as _;
            workspace.answer(Grantee::person(MEMBER), &node, KindSet::ALL, rule);
        }
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let providers = Providers::default();
        let mover: Arc<dyn ActionProvider + Send + Sync> = Arc::new(Mover);
        match registration {
            Registration::OwnOf(package) => {
                providers.provide_own(PROVIDER, package, Reach::Devices, mover);
            }
            Registration::Device => providers.provide(PROVIDER, APP, Reach::Devices, mover),
            Registration::Served => providers
                .serve(PROVIDER, APP, Reach::Devices, mover)
                .expect("the program serves the provider"),
        }
        let (state, _bridge_rx) = AppBrokerState::test_state(
            Some(tree.shared().authority()),
            crate::services::ProcessServices {
                providers: Some(providers),
                ..Default::default()
            },
        );
        (state, workspace_id)
    }

    /// The member's call of the provider's `start` as a step of the invocation of the app
    /// verified as `serving_app` (none when `None`), which changed a record and so reaches no
    /// further than that without their yes: admitted, or why not.
    #[allow(
        clippy::panic_in_result_fn,
        reason = "the refusal is the answer under test; any other outcome fails the test"
    )]
    fn admitted(
        registration: &Registration,
        rule: Answer,
        serving_app: Option<&'static str>,
    ) -> Result<(), ActionCallError> {
        let (state, workspace) = broker(registration, rule);
        let caller =
            Caller::own_person(MEMBER)
                .in_workspace(&workspace)
                .within(tilo_action_policy::Reach {
                    kind: tilo_actions::ActionKind::Undoable,
                    privileged: false,
                });
        let serving = serving_app.map(|app| {
            Arc::new(Delivered {
                app,
                workspace: workspace.clone(),
                address: tilo_actions::ActionAddress::new("record", "start"),
                contract: tilo_actions::ActionContract {
                    kind: tilo_actions::ActionKind::Undoable,
                    ..tilo_actions::ActionContract::default()
                },
            }) as Arc<dyn Serving>
        });
        let registered = state
            .registered(PROVIDER)
            .expect("the provider is registered");
        let request = InvokeRequest {
            asks: false,
            on_behalf_of: Some(tilo_actions::InvocationId::new()),
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(resource(), "start"),
            },
            argument: InvokeArgument::Json(serde_json::Map::new()),
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        match state.admit_registered(
            &caller,
            (None, serving.as_ref()),
            &registered,
            &request,
            None,
        )? {
            RegisteredAdmission::Call(call) => {
                assert!(call.decided.own, "admitted as the app's own call");
                Ok(())
            }
            RegisteredAdmission::Taken(_) => panic!("a fresh call was taken before"),
            RegisteredAdmission::Undescribed => panic!("the provider describes `start`"),
        }
    }

    fn asks(answer: &Result<(), ActionCallError>) -> bool {
        matches!(answer, Err(ActionCallError::ConfirmationRequired(_)))
    }

    #[test]
    fn an_apps_call_of_its_own_provider_is_admitted_on_its_invocations_yes() {
        assert_eq!(
            admitted(&Registration::OwnOf(APP), Answer::Allow, Some(APP)),
            Ok(()),
            "the app's own provider runs as the step of the invocation the member asked for"
        );
    }

    #[test]
    fn a_provider_the_app_does_not_own_still_asks() {
        // A provider of the device's, decided under the app's grants but no app's own code.
        let answer = admitted(&Registration::Device, Answer::Allow, Some(APP));
        assert!(asks(&answer), "{answer:?}");
        // The app's own provider, reached by a call that is no step of the app's invocation.
        let answer = admitted(&Registration::OwnOf(APP), Answer::Allow, None);
        assert!(asks(&answer), "{answer:?}");
    }

    #[test]
    fn a_provider_a_program_serves_under_the_apps_id_is_capped_as_any_call() {
        // The step of an invocation admitted to change a record reaches no further than that
        // without the member's yes, though the provider is decided under the app's grants.
        let answer = admitted(&Registration::Served, Answer::Allow, Some(APP));
        assert!(asks(&answer), "{answer:?}");
    }

    #[test]
    fn another_package_with_the_same_provider_is_not_the_apps_own() {
        // Another package registered the provider under the app's name and interface: the app's
        // call of it is not its own.
        let answer = admitted(&Registration::OwnOf(OTHER), Answer::Allow, Some(APP));
        assert!(asks(&answer), "{answer:?}");
        // Nor is the other package's provider the own of an app verified as something else.
        let answer = admitted(&Registration::OwnOf(APP), Answer::Allow, Some(OTHER));
        assert!(asks(&answer), "{answer:?}");
    }

    #[test]
    fn an_own_provider_call_goes_no_further_than_the_apps_grants() {
        assert_eq!(
            admitted(&Registration::OwnOf(APP), Answer::Deny, Some(APP)),
            Err(ActionCallError::NotPermitted),
            "what the member may not do through the app is refused"
        );
        let answer = admitted(&Registration::OwnOf(APP), Answer::Ask, Some(APP));
        assert!(
            asks(&answer),
            "what the member's own rule asks first is asked: {answer:?}"
        );
    }
}

#[cfg(test)]
mod registered_ask_tests {
    use super::super::AppBrokerState;
    use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree};
    use std::sync::Arc;
    use tilo_actions::remote::{
        ActionCallError, Admits, Admitted, Caller, InvokeArgument, InvokeRequest, Outcome, Pending,
        RemoteActionTarget,
    };
    use tilo_workspace_service::workspaces::providers::{Providers, Reach};

    /// The provider the session's own services answer the device's dispatch under.
    const PROVIDER: &str = "session.services";
    /// The saved network the call forgets.
    const RESOURCE: &str = "saved-network:uuid-home";

    fn descriptor() -> tilo_actions::ActionDescriptor {
        tilo_actions::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new(RESOURCE, "forget"),
            resource_kind: "so.tilo.connectivity.saved-network".into(),
            resource_label: "Saved network".into(),
            action_label: "Forget the network".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::default(),
            kind: tilo_actions::OperationKind::Effect,
            contract: tilo_actions::ActionContract {
                kind: tilo_actions::ActionKind::Outside,
                risk: tilo_actions::RiskLevel::Destructive,
                confirmation: tilo_actions::ConfirmationPolicy::Confirm,
                ..tilo_actions::ActionContract::default()
            },
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        }
    }

    /// A provider that declares the action and runs nothing: the call is refused for want of the
    /// person's yes before it starts.
    struct Forgets;

    impl Admits for Forgets {
        const PROVIDER: &'static str = PROVIDER;
        const APP: &'static str = crate::shell::SHELL_APP;

        fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
            // A network's own row, as the reading publishes it under the resource holding it.
            vec![tilo_actions::api::PlacedAction {
                parent: "network".to_owned(),
                has_children: false,
                presentation: None,
                action: descriptor(),
            }]
        }

        fn start(
            &self,
            _caller: &Caller,
            _request: &InvokeRequest,
            _admitted: &Admitted,
        ) -> Result<Pending<Outcome>, String> {
            Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())))
        }
    }

    /// A provider registered on the device refuses a call its contract asks first: the question
    /// its person is shown names the action by the label it declared, never by the action's id.
    #[test]
    fn a_registered_providers_ask_names_the_action_by_its_declared_label() {
        let person = hex::encode([41u8; 32]);
        let mut workspace = Workspace::new(WorkspaceId::from_u128(41), "Home");
        workspace.policy.set_owner(person.clone());
        let workspace_id = workspace.id().to_string();
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let providers = Providers::default();
        providers.provide(
            PROVIDER,
            crate::shell::SHELL_APP,
            Reach::ThisDevice,
            Arc::new(Forgets),
        );
        let state = AppBrokerState::test_state_only(
            Some(tree.shared().authority()),
            crate::services::ProcessServices {
                providers: Some(providers),
                ..Default::default()
            },
        );
        let caller = Caller::local_person(person).in_workspace(&workspace_id);
        let request = InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(RESOURCE, "forget"),
            },
            argument: InvokeArgument::None,
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let answered = state
            .action_invoke(&caller, None, None, &request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the dispatch answers");
        let Err(ActionCallError::ConfirmationRequired(facts)) = answered else {
            panic!("it waits for the person: {answered:?}");
        };
        assert_eq!(facts.verb, "Forget the network", "{facts:?}");
        assert_eq!(facts.on.as_deref(), Some("Saved network"), "{facts:?}");
        assert!(facts.destructive, "{facts:?}");
    }
}
