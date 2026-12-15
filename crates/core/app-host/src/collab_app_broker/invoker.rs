//! The invoker an application sees is set by the host, never by the caller.
use super::{BrokerActor, ExecutionScope};

/// The invocation context an application worker receives, with its invoker
/// set by the host. A caller cannot make an action look as though it came
/// from someone else by naming them in the envelope: whatever invoker the
/// caller put in `context` is discarded, the actor is the admitted `actor`,
/// and the presence is derived from what the host admitted:
/// - a host-minted execution: its private view, subordinate to its actor;
/// - anyone else: no presence (the actor's default view).
///
/// The invoker names the actor's kind and, for an agent or an app acting
/// for a person, that person, as the admitted `caller` says.
///
/// The application worker keeps the presence only for this exact actor
/// (`tilo_actions::ActionInvoker::delivered`), and the captured original
/// request binds it, so the worker's view of the invoker is exactly this.
pub(super) fn host_set_invoker(
    context: Option<tilo_actions::ActionContext>,
    request: Option<&tilo_actions::remote::InvokeRequest>,
    actor: &BrokerActor,
    caller: Option<&tilo_actions::remote::Caller>,
    execution: Option<&ExecutionScope>,
) -> Result<Option<tilo_actions::ActionContext>, String> {
    let context = invoked_with(context, request, actor, caller, execution)?;
    Ok(approved_by_request(context, request))
}

/// `context` carrying the person's approve the call `request` was sent again with, and no
/// other: an approve a caller wrote into its own context is dropped, so an app's handler
/// reads only the one the asked record handed back with the call.
fn approved_by_request(
    context: Option<tilo_actions::ActionContext>,
    request: Option<&tilo_actions::remote::InvokeRequest>,
) -> Option<tilo_actions::ActionContext> {
    let approval = request
        .and_then(tilo_actions::remote::InvokeRequest::approval)
        .cloned();
    match (context, approval) {
        (None, None) => None,
        (context, approval) => Some(tilo_actions::ActionContext {
            approval,
            ..context.unwrap_or_default()
        }),
    }
}

fn invoked_with(
    context: Option<tilo_actions::ActionContext>,
    request: Option<&tilo_actions::remote::InvokeRequest>,
    actor: &BrokerActor,
    caller: Option<&tilo_actions::remote::Caller>,
    execution: Option<&ExecutionScope>,
) -> Result<Option<tilo_actions::ActionContext>, String> {
    let presence = execution
        .map(|execution| execution.presence(actor))
        .transpose()?;
    // A Shortcut's step is admitted as the person it runs for, and the app is told what it is:
    // the automation acting for them, which every check of the app's reads as nobody at a
    // screen.
    let admitting = caller.filter(|caller| caller.acting().stands_for(actor.actor()));
    // Without a caller, the admitted actor says whom an agent acts for.
    let admitted = admitting.map_or_else(|| actor.shown(), |caller| caller.acting().clone());

    // A person acting for themselves needs no context to say so; anyone else is named with
    // their kind and the person they act for, so what they write is theirs, not that person's.
    // A person whose press went through an app is named all the same, so history reads "you, in
    // it": the person acts, the app is the means.
    if context.is_none() && presence.is_none() && admitted.direct() && admitted.app().is_none() {
        // A caller whose change another device decides keeps the invocation it signed, even
        // when it keeps nothing else.
        return Ok(signed_by_request(None, request));
    }
    let context = context
        .unwrap_or_default()
        .with_host_actor(&admitted, presence);
    let mut context = signed_by_request(Some(context), request).unwrap_or_default();
    // The name the admitting host knows an agent by, never one the request carries, and the
    // rules bounding a Shortcut's run, as its runner set them.
    if let Some(invoker) = context.invoker.take() {
        let mut invoker = invoker.within_shortcut(
            admitting
                .and_then(tilo_actions::remote::Caller::shortcut_grant)
                .map(<[_]>::to_vec),
        );
        invoker.name = admitting
            .and_then(tilo_actions::remote::Caller::agent_name)
            .map(str::to_owned);
        context.invoker = Some(invoker);
    }
    Ok(Some(context))
}

/// `context` carrying the invocation `request` signed, when it carries one: every change the
/// action writes from it keeps what its caller signed, so a holder checks that the caller the
/// change names asked for it, and with which key.
pub(super) fn signed_by_request(
    context: Option<tilo_actions::ActionContext>,
    request: Option<&tilo_actions::remote::InvokeRequest>,
) -> Option<tilo_actions::ActionContext> {
    let Some((invocation, signed)) = request.and_then(|request| {
        tilo_actions::remote::SignedCall::of(request).map(|signed| (request.invocation, signed))
    }) else {
        return context;
    };
    let mut context = context.unwrap_or_default();
    context.signed = Some(Box::new(signed));
    context.source_invocation = Some(invocation);
    Some(context)
}

/// A person's other device when they call into a window that keeps its page here.
/// A call through an app may have shed the transport key, while its original
/// admission still names it. The same person's other devices can be uncapped.
/// An agent's connection has its own session provenance and key.
pub(super) fn page_origin(
    caller: Option<&tilo_actions::remote::Caller>,
    origin: Option<&super::InvocationCaller>,
    here: Option<[u8; 32]>,
) -> Result<Option<tilo_actions::InvokerDevice>, &'static str> {
    let caller = caller.ok_or("The page call has no admitted caller")?;
    if !caller.acting().is_person() {
        return Ok(None);
    }
    let certificate = origin.and_then(super::InvocationCaller::certificate);
    let other = [
        caller.device_public_key().copied(),
        certificate.map(|cert| cert.device_public_key),
    ]
    .into_iter()
    .flatten()
    .find(|key| Some(*key) != here)
    .or_else(|| caller.forwarder().copied());
    let Some(key) = other else {
        return if caller.is_from_another_device() {
            Err("The device that sent the page call could not be identified")
        } else {
            Ok(None)
        };
    };
    let label = certificate
        .filter(|cert| cert.device_public_key == key)
        .map_or("", |cert| cert.device_label.as_str());
    Ok(Some(tilo_actions::InvokerDevice::certified(key, label)))
}

/// Name the verified device of a person's page call or of an agent session.
/// [`host_set_invoker`] has already discarded any device the envelope named.
pub(super) fn working_from(
    mut context: Option<tilo_actions::ActionContext>,
    origin: Option<&tilo_actions::InvokerDevice>,
) -> Option<tilo_actions::ActionContext> {
    if let Some(invoker) = context
        .as_mut()
        .and_then(|context| context.invoker.as_mut())
    {
        invoker.device = origin.cloned();
    }
    context
}

/// `context` saying whether its invoker is the program this device's daemon launched for the
/// connection of `app`, the app the call reaches, on behalf of the person who holds it: `caller`,
/// admitted as `actor`, with the launch attestation the host verified before it took the call.
/// It follows [`host_set_invoker`], which built the invoker afresh, so nothing a caller wrote into
/// its context says so, and a program launched for another app's connection is not this one's.
pub(super) fn holding_connection(
    mut context: Option<tilo_actions::ActionContext>,
    (actor, caller): (&BrokerActor, Option<&tilo_actions::remote::Caller>),
    app: &str,
) -> Option<tilo_actions::ActionContext> {
    if let Some(invoker) = context
        .as_mut()
        .and_then(|context| context.invoker.as_mut())
    {
        invoker.holds_connection = caller.is_some_and(|caller| {
            caller.acting().stands_for(actor.actor()) && caller.launched_for_holder(app)
        });
    }
    context
}

/// The presence a host-set context routes to (see [`host_set_invoker`]).
pub(super) fn invoker_presence(
    context: Option<&tilo_actions::ActionContext>,
) -> Option<tilo_actions::PresenceId> {
    context?.invoker.as_ref()?.presence.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forged() -> tilo_actions::ActionContext {
        tilo_actions::ActionContext::default()
            .with_group("issue:42", "Prepare launch", "issue")
            .with_invoker(
                tilo_actions::ActionInvoker::person("owner")
                    .with_presence(tilo_actions::PresenceId::new("owner-window").unwrap()),
            )
    }

    tilo_test_env::scenario! {
        fn an_invoker_is_recorded_as_who_acts;

        phase a_person_never_gets_a_presence_from_the_envelope;
        {
            let actor = BrokerActor::person("guest");
            let context = host_set_invoker(Some(forged()), None, &actor, None, None)
                .unwrap()
                .unwrap();
            assert_eq!(
                context.invoker,
                Some(tilo_actions::ActionInvoker::person("guest"))
            );
            assert_eq!(invoker_presence(Some(&context)), None);
            assert_eq!(
                tilo_actions::ActionInvoker::delivered(actor.actor(), Some(&context)),
                context.invoker.clone().unwrap(),
                "the worker derives exactly the host-set invoker"
            );
            // No context stays no context: ordinary deliveries are unchanged.
            assert_eq!(host_set_invoker(None, None, &actor, None, None).unwrap(), None);
        }

        phase an_agent_gets_no_presence_from_the_envelope;
        {
            let actor = BrokerActor::agent("alpha", "owner");
            let context = host_set_invoker(Some(forged()), None, &actor, None, None)
                .unwrap()
                .unwrap();
            assert_eq!(
                context.invoker,
                Some(tilo_actions::ActionInvoker::agent("alpha", "owner"))
            );
            assert_eq!(invoker_presence(Some(&context)), None);
            // An agent acting for a person names them, with no caller to say so.
            let started = BrokerActor::agent("alpha", "owner").for_person("owner");
            let context = host_set_invoker(Some(forged()), None, &started, None, None).unwrap();
            let invoker = context.and_then(|context| context.invoker).unwrap();
            assert_eq!(invoker.acting.acted_for_person(), Some("owner"));
            let untasked = tilo_actions::ActionContext::default();
            let context = host_set_invoker(Some(untasked), None, &actor, None, None)
                .unwrap()
                .unwrap();
            assert_eq!(invoker_presence(Some(&context)), None);
        }

        phase an_agent_acting_for_a_person_is_recorded_as_such;
        {
            let caller = tilo_actions::remote::Caller::local_agent("alpha", "owner");
            let actor = BrokerActor::for_caller(&caller);
            let context = host_set_invoker(
                Some(tilo_actions::ActionContext::default()),
                None,
                &actor,
                Some(&caller),
                None,
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                context.invoker,
                Some(
                    tilo_actions::ActionInvoker::agent("alpha", "owner")
                        .acting_for("owner")
                )
            );

            // Asked with no context at all, it is still the agent's, by the name its admission gave
            // it, for the person: what it writes is never taken for theirs.
            let named = caller.named("Helper");
            let context = host_set_invoker(None, None, &actor, Some(&named), None)
                .unwrap()
                .expect("an agent's invocation always names it");
            assert_eq!(
                context.invoker,
                Some(
                    tilo_actions::ActionInvoker::agent("alpha", "owner")
                        .acting_for("owner")
                        .named(Some("Helper".into()))
                )
            );

            // A Shortcut's step is admitted as its person, and the app is told it is the
            // automation acting for them: no check of the app's reads it as the person.
            let step = tilo_actions::remote::Caller::local_person("owner").running_shortcut("morning");
            let actor = BrokerActor::for_caller(&step);
            let context = host_set_invoker(
                Some(tilo_actions::ActionContext::default()),
                None,
                &actor,
                Some(&step),
                None,
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                context.invoker,
                Some(tilo_actions::ActionInvoker::admitted(step.acting()))
            );
            assert_eq!(
                tilo_actions::ActionInvoker::delivered(actor.actor(), Some(&context)),
                context.invoker.clone().unwrap(),
                "the worker derives exactly the host-set invoker"
            );
        }

        phase a_handler_reads_only_the_approve_the_call_came_back_with;
        {
            let approve = |record: &str| {
                tilo_actions::remote::asked::Approval::new(
                    tilo_actions::remote::asked::RecordRef {
                        workspace: "workspace".into(),
                        record: record.into(),
                        device: None,
                    },
                    None,
                )
            };
            let request = |confirmation| tilo_actions::remote::InvokeRequest {
                asks: false,
                on_behalf_of: None,
                invocation: tilo_actions::InvocationId::new(),
                target: tilo_actions::remote::RemoteActionTarget {
                    provider: "200".into(),
                    address: tilo_actions::ActionAddress::new("notes:release", "append"),
                },
                argument: tilo_actions::remote::InvokeArgument::None,
                context: None,
                confirmation,
                revision: None,
                appearance: None,
                wait_ms: None,
                signed: None,
            };
            let actor = BrokerActor::agent("alpha", "owner");
            // An approve the caller wrote into its own context is no approve.
            let written = tilo_actions::ActionContext {
                approval: Some(approve("invocations/forged")),
                ..forged()
            };
            let first = request(None);
            let context = host_set_invoker(Some(written.clone()), Some(&first), &actor, None, None)
                .unwrap()
                .unwrap();
            assert_eq!(context.approval, None, "a caller cannot approve its own call");
            // The call the asked record sent again carries the person's approve, and only that.
            let again = request(Some(tilo_actions::remote::Confirmation::Asked(approve(
                "invocations/asked",
            ))));
            let context = host_set_invoker(Some(written), Some(&again), &actor, None, None)
                .unwrap()
                .unwrap();
            assert_eq!(context.approval, Some(approve("invocations/asked")));
            let context = host_set_invoker(None, Some(&again), &actor, None, None)
                .unwrap()
                .unwrap();
            assert_eq!(context.approval, Some(approve("invocations/asked")));
        }

        phase an_execution_cannot_borrow_another_actor_or_agent_view;
        {
            let caller = tilo_actions::remote::Caller::local_person("owner").in_new_execution();
            let execution =
                ExecutionScope::for_call(&caller, tilo_actions::InvocationId::new()).unwrap();
            for actor in [
                BrokerActor::person("other"),
                BrokerActor::agent("owner", "owner"),
            ] {
                assert!(host_set_invoker(Some(forged()), None, &actor, None, Some(&execution)).is_err());
            }
            let actor = BrokerActor::person("owner");
            let context = host_set_invoker(Some(forged()), None, &actor, None, Some(&execution))
                .unwrap()
                .unwrap();
            assert_eq!(
                invoker_presence(Some(&context)),
                Some(tilo_actions::PresenceId::for_execution(
                    caller.execution_id().unwrap()
                ))
            );
            caller.retire_execution();
            assert!(host_set_invoker(None, None, &actor, None, Some(&execution)).is_err());
        }

        phase an_invoker_is_on_the_device_its_session_names_and_never_on_one_the_envelope_names;
        {
            let laptop = tilo_actions::InvokerDevice::certified([0x5c; 32], "Studio laptop");
            let elsewhere = tilo_actions::InvokerDevice::certified([0x66; 32], "Somewhere else");
            let actor = BrokerActor::agent("alpha", "owner");
            let said = || {
                Some(
                    tilo_actions::ActionContext::default()
                        .with_group("issue:42", "Prepare launch", "issue")
                        .with_invoker(
                            tilo_actions::ActionInvoker::agent("alpha", "owner")
                                .from_device(Some(elsewhere.clone())),
                        ),
                )
            };
            let device = |context: Option<tilo_actions::ActionContext>| {
                context
                    .and_then(|context| context.invoker)
                    .and_then(|invoker| invoker.device)
            };
            // The host's rewrite alone leaves the invoker on no device.
            let hosted = host_set_invoker(said(), None, &actor, None, None).unwrap();
            assert_eq!(device(hosted.clone()), None);
            // The session's own record names the device, whatever the envelope said.
            assert_eq!(
                device(working_from(hosted.clone(), Some(&laptop))),
                Some(laptop)
            );
            // A session of this device's own names none, and an envelope that was
            // not rewritten keeps none either.
            assert_eq!(device(working_from(hosted, None)), None);
            assert_eq!(device(working_from(said(), None)), None);
        }
    }
}
