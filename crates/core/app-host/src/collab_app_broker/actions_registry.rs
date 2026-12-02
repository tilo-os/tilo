//! The workspace's action registry, read and called by code: `tilo.actions`'s two verbs,
//! answered here at the dispatch they project.
//!
//! `catalogue` answers the same pages a `CatalogueRequest` answers, narrowed by a word and an
//! app. `call` turns an address (`<app id>/<resource id>#<action>`) into the target the
//! catalogue lists and invokes it as the running invocation's child, with the caller unchanged:
//! the person, or the attested app acting for them. Nothing is elevated; the target's own
//! policy, confirmation and refusal apply. The call has no effect class of its own: the action
//! it names is admitted by that action's own kind, exactly as the app's direct call of it is, and
//! an address that names no action is refused rather than admitted as anything. A `call` that names another of the person's devices
//! is the own-device invocation an app's Rust code makes ([`tilo_action_services::own_device`]),
//! decided there by the grant letting the app drive that device.

use std::sync::Arc;

use super::AppBrokerState;
use super::invocations::by;
use tilo_action_services::workspace_invocations::InvocationBy;

use tilo_action_services::{
    workspace_invocations::Invocation as InvocationRecord, workspace_invocations::InvocationStatus,
};
use tilo_actions::remote::{
    ActionCallError, Caller, CataloguePage, InvocationReceipt, InvokeArgument, InvokeRequest,
    MAX_CATALOGUE_PAGE, Pending, ReceiptStatus, RemoteActionTarget, pending,
};
use tilo_actions::tree::{Address, app_of};
use tilo_actions::{
    ActionKind, ActionOutput, ConfirmationPolicy, InvocationId, ParamType, remote::ACTIONS_PROVIDER,
};

/// The provider a call of `tilo.actions`'s verbs names.
pub(super) const PROVIDER: &str = ACTIONS_PROVIDER;

impl AppBrokerState {
    /// Answer one call of `tilo.actions`: the catalogue it names, or the action at the address
    /// it names.
    ///
    /// `asked` is where the call came from and the invocation it serves: what a call by address
    /// carries on to the action it names, so that action is decided for the app that made it,
    /// on behalf of whoever it serves, as a call the app made directly is.
    pub(super) fn invoke_actions(
        self: &Arc<Self>,
        caller: &Caller,
        asked: Asked<'_>,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        match request.target.address.action.as_str() {
            "catalogue" => Ok(self.actions_catalogue(caller, request)),
            "call" => self.actions_call(caller, asked, request),
            _ => Ok(Pending::ready(Err(ActionCallError::UnknownAction))),
        }
        .unwrap_or_else(|reason| Pending::ready(Err(ActionCallError::InvalidRequest { reason })))
    }

    /// The actions the caller is offered, as the catalogue lists them.
    fn actions_catalogue(
        self: &Arc<Self>,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let arguments = arguments(request);
        let query = arguments
            .get("query")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let app = arguments
            .get("app")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let asked = tilo_actions::remote::CatalogueQuery {
            needle: query,
            max_results: MAX_CATALOGUE_PAGE,
            ..tilo_actions::remote::CatalogueQuery::default()
        };
        let invocation = request.invocation;
        self.action_query(caller, &asked).map(move |page| {
            Ok(completed(
                invocation,
                catalogue_answer(page, app.as_deref()),
            ))
        })
    }

    /// The action at the address the call names, invoked as this invocation's child.
    fn actions_call(
        self: &Arc<Self>,
        caller: &Caller,
        (origin, serving): Asked<'_>,
        request: &InvokeRequest,
    ) -> Result<Pending<Result<InvocationReceipt, ActionCallError>>, String> {
        let arguments = arguments(request);
        let address = arguments
            .get("address")
            .and_then(serde_json::Value::as_str)
            .ok_or("`call` needs the action's address")?;
        let parsed = Address::parse(address).map_err(|why| format!("{address}: {why}"))?;
        let (app, resource, verb) = address_parts(&parsed)
            .ok_or_else(|| format!("{address}: write it as <app id>/<resource id>#<action>"))?;
        let given = arguments
            .get("arguments")
            .and_then(serde_json::Value::as_object)
            .cloned()
            .unwrap_or_default();
        let outer = request.invocation;
        let parent = request.on_behalf_of;
        let context = request.context.clone();
        let started_ms = tilo_clock::unix_now_ms_i64();
        // On another of the person's devices: the one own-device invocation an app's Rust code
        // makes, its target the device's to resolve. This device's catalogue does not list it.
        if let Some(device) = arguments.get("device").and_then(serde_json::Value::as_str) {
            let invocation = tilo_action_services::own_device::Invocation {
                device: device.to_owned(),
                app,
                resource,
                action: verb.clone(),
                arguments: Some(given),
            };
            let inner = child_request(
                (outer, parent, context),
                tilo_action_services::own_device::target(),
                invocation.argument(),
            );
            let who = by(caller);
            // Work that runs elsewhere answers its caller as work here does: once it ended, with
            // its output or why it has none, and stopped there when the caller goes away.
            let receipt = self.action_invoke_with_origin(caller, None, None, None, &inner);
            return Ok(self
                .until_ended(caller.clone(), inner.invocation, receipt)
                .map(move |result| {
                    Ok(answered(
                        outer,
                        started_ms,
                        &verb,
                        &who,
                        refused_there(result),
                    ))
                }));
        }
        // A provider this device registered under the address's app (`tilo.vault`) answers it
        // itself, and decides there whether this caller may: what its listing offers depends on
        // who asks and what the person said, and an action it would ask its person about is
        // offered to nobody, so the catalogue is no way to find it.
        if let Some(named) = self.registered_target(&app, &resource, &verb) {
            let inner = child_request((outer, parent, context), named, InvokeArgument::Json(given));
            let asked = (origin, serving);
            return Ok(self.call_registered(caller, asked, &inner, (outer, started_ms)));
        }
        // The row whose target the address names: what the catalogue lists by the app, the
        // resource and the verb, and whose provider answers it.
        let asked = tilo_actions::remote::CatalogueQuery {
            needle: verb.clone(),
            max_results: MAX_CATALOGUE_PAGE,
            ..tilo_actions::remote::CatalogueQuery::default()
        };
        let state = Arc::clone(self);
        let caller = caller.clone();
        let who = by(&caller);
        let (completer, answer) = pending();
        self.action_query(&caller, &asked).then(move |page| {
            let target = match page {
                Some(Ok(page)) => target_of(&page.rows, &app, &resource, &verb),
                Some(Err(error)) => {
                    completer.complete(Err(error));
                    return;
                }
                None => None,
            };
            let Some(target) = target else {
                completer.complete(Err(nothing_answers(&app, &resource, &verb)));
                return;
            };
            if target.provider == PROVIDER {
                completer.complete(Err(ActionCallError::InvalidRequest {
                    reason: "the registry's own verbs cannot be called through it".to_owned(),
                }));
                return;
            }
            let inner = child_request(
                (outer, parent, context.clone()),
                target,
                InvokeArgument::Json(given.clone()),
            );
            state
                .action_invoke_with_origin(&caller, None, None, None, &inner)
                .then(move |result| {
                    let result = result.unwrap_or(Err(ActionCallError::Unavailable {
                        reason: "the call was not answered".to_owned(),
                    }));
                    completer.complete(Ok(answered(outer, started_ms, &verb, &who, result)));
                });
        });
        Ok(answer)
    }

    /// The action a call of `tilo.actions#call` names by address, where a provider this device
    /// registered under its app publishes it: the call the registry makes in its place
    /// ([`Self::actions_call`]), so the call is judged as that one. `None` for any other call.
    pub(super) fn relayed_target(&self, request: &InvokeRequest) -> Option<RemoteActionTarget> {
        if request.target.provider != PROVIDER || request.target.address.action != "call" {
            return None;
        }
        let arguments = arguments(request);
        let parsed = Address::parse(arguments.get("address")?.as_str()?).ok()?;
        let (app, resource, verb) = address_parts(&parsed)?;
        self.registered_target(&app, &resource, &verb)
    }

    /// The action at `app/resource#verb` where a provider this device registered under `app`
    /// publishes it.
    fn registered_target(
        &self,
        app: &str,
        resource: &str,
        verb: &str,
    ) -> Option<RemoteActionTarget> {
        let named = RemoteActionTarget {
            provider: app.to_owned(),
            address: tilo_actions::ActionAddress::new(resource, verb),
        };
        self.provider_of(&named)
            .is_some_and(|registered| *registered.provider == *app)
            .then_some(named)
    }

    /// `inner`, a call by address of a provider this device registered, made for the registry's
    /// invocation `outer` as the app that called it: such a provider takes the call and answers
    /// once it ends, which for one that asks its person first is after they did, and the code
    /// that called waits for that end.
    fn call_registered(
        self: &Arc<Self>,
        caller: &Caller,
        asked: Asked<'_>,
        inner: &InvokeRequest,
        (outer, started_ms): (InvocationId, i64),
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let who = by(caller);
        let verb = inner.target.address.action.clone();
        let receipt = self.action_invoke_serving(caller, None, asked, inner);
        self.until_ended(caller.clone(), inner.invocation, receipt)
            .map(move |result| Ok(answered(outer, started_ms, &verb, &who, result)))
    }
}

/// Where a call of the registry came from, and the invocation it serves.
pub(super) type Asked<'a> = (
    Option<&'a super::published_invocation::InvocationCaller>,
    Option<Arc<dyn tilo_actions::remote::Serving>>,
);

/// How long a wait on an invocation's end goes without being woken before it looks again.
const FOLLOW_LOOK: std::time::Duration = std::time::Duration::from_secs(1);

impl AppBrokerState {
    /// What `receipt`, the answer to the invocation `invocation` `caller` made, came to once that
    /// invocation ended: its terminal receipt, the output with it, or why it was refused. Where
    /// whoever waits for the answer goes away first, the invocation is cancelled, wherever it
    /// runs.
    pub(super) fn until_ended(
        self: &Arc<Self>,
        caller: Caller,
        invocation: InvocationId,
        receipt: Pending<Result<InvocationReceipt, ActionCallError>>,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let (completer, answer) = pending();
        let state = Arc::clone(self);
        receipt.then(move |receipt| {
            match receipt {
                None => {
                    return completer.complete(Err(ActionCallError::Unavailable {
                        reason: "the call was not answered".to_owned(),
                    }));
                }
                Some(Ok(accepted)) if !accepted.status.is_terminal() => {}
                Some(ended) => return completer.complete(ended),
            }
            let runtime = match tilo_rt::try_part() {
                Ok(runtime) => runtime,
                Err(error) => {
                    return completer.complete(Err(ActionCallError::Unavailable {
                        reason: format!("nothing follows the call to its end: {error}"),
                    }));
                }
            };
            drop(runtime.spawn(async move {
                loop {
                    let change = state.action_next_change_after_now(&caller, &invocation);
                    match state.action_observe(&caller, &invocation) {
                        None => {
                            return completer.complete(Err(ActionCallError::UnknownInvocation));
                        }
                        Some(observed) if observed.update.is_terminal() => {
                            return completer.complete(Ok(observed.receipt()));
                        }
                        Some(_) => {}
                    }
                    let woken = async move {
                        match change {
                            Some(change) => drop(change.await),
                            None => tilo_rt::sleep(FOLLOW_LOOK).await,
                        }
                    };
                    tokio::select! {
                        () = woken => {}
                        () = completer.abandoned() => {
                            state.action_cancel(&caller, &invocation).then(|cancelled| {
                                if let Some(Err(error)) = cancelled {
                                    tracing::warn!(%error, "a call nobody waits for any more did not stop");
                                }
                            });
                            return;
                        }
                    }
                }
            }));
        });
        answer
    }
}

/// `ended`, an own-device invocation's end, with a refusal by the other device told as the
/// refusal it is, in that device's words: it ran nowhere.
fn refused_there(
    ended: Result<InvocationReceipt, ActionCallError>,
) -> Result<InvocationReceipt, ActionCallError> {
    match ended {
        Ok(InvocationReceipt {
            status: ReceiptStatus::Failed { error },
            ..
        }) if error.code == tilo_action_services::own_device::REFUSED => {
            Err(ActionCallError::Refused {
                reason: error.message,
            })
        }
        other => other,
    }
}

/// The call a `call` of the registry makes of `target`: a child of the action that ran the code
/// (`parent`, else the registry's own invocation `outer`), in the same context.
fn child_request(
    (outer, parent, context): (
        InvocationId,
        Option<InvocationId>,
        Option<tilo_actions::ActionContext>,
    ),
    target: RemoteActionTarget,
    argument: InvokeArgument,
) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target,
        argument,
        context,
        confirmation: None,
        revision: None,
        on_behalf_of: parent.or(Some(outer)),
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// Whether `request` is the registry's `call` naming another of the person's devices: the
/// own-device invocation asked by address, which an app's api admits as that invocation.
pub(super) fn names_a_device(request: &InvokeRequest) -> bool {
    request.target.provider == PROVIDER
        && request.target.address.action == "call"
        && arguments(request)
            .get("device")
            .is_some_and(serde_json::Value::is_string)
}

/// The arguments of a call of the registry's verbs.
fn arguments(request: &InvokeRequest) -> serde_json::Map<String, serde_json::Value> {
    match &request.argument {
        InvokeArgument::Json(arguments) => arguments.clone(),
        InvokeArgument::None | InvokeArgument::Text(_) => serde_json::Map::new(),
    }
}

/// The app, the resource and the verb an address names: `<app id>/<resource id>#<action>`.
fn address_parts(parsed: &Address) -> Option<(String, String, String)> {
    let verb = parsed.action.clone()?;
    if parsed.segments.len() < 2 {
        return None;
    }
    let app = app_of(parsed);
    let resource = parsed
        .resource()
        .strip_prefix(&app)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|resource| !resource.is_empty())?
        .to_owned();
    Some((app, resource, verb))
}

/// The target the catalogue's `rows` name for the action `verb` on `resource` of `app`: the
/// provider that answers it and the address it answers at.
fn target_of(
    rows: &[tilo_actions::remote::CatalogueRow],
    app: &str,
    resource: &str,
    verb: &str,
) -> Option<RemoteActionTarget> {
    rows.iter().find_map(|row| {
        let descriptor = row.action.as_ref()?;
        (row.app_id == app
            && descriptor.address.action == verb
            && descriptor.address.resource == resource)
            .then(|| RemoteActionTarget {
                provider: row.provider.clone(),
                address: descriptor.address.clone(),
            })
    })
}

/// Why a call by address found nothing to answer it: the address it looked for, in words a
/// person reads, rather than that no such action is offered anywhere. What the address names is
/// the finding: a package an app does not reach, one this device's host does not keep, or a verb
/// it does not have.
fn nothing_answers(app: &str, resource: &str, verb: &str) -> ActionCallError {
    ActionCallError::Refused {
        reason: format!("{app} offers no {resource}#{verb} here"),
    }
}

/// The receipt answering `invocation` with `value`.
fn completed(invocation: InvocationId, value: serde_json::Value) -> InvocationReceipt {
    InvocationReceipt {
        invocation,
        status: ReceiptStatus::Completed {
            output: ActionOutput {
                value: Some(value),
                resources: Vec::new(),
            },
        },
    }
}

/// What the inner call came to, as the invocation record the caller reads. A call that waits
/// for its person's yes reads as waiting; a denied one is the refusal it is.
fn answered(
    invocation: InvocationId,
    started_ms: i64,
    action: &str,
    who: &InvocationBy,
    result: Result<InvocationReceipt, ActionCallError>,
) -> InvocationReceipt {
    let record = |status: InvocationStatus, output: Option<serde_json::Value>| {
        let now = tilo_clock::unix_now_ms_i64();
        InvocationRecord {
            id: Some(invocation.0.to_string()),
            calls: vec![invocation.0.to_string()],
            status,
            action: Some(action.to_owned()),
            output,
            started_ms,
            ended_ms: (!matches!(
                status,
                InvocationStatus::Waiting | InvocationStatus::Running
            ))
            .then_some(now),
            by: who.clone(),
            remembered: true,
            ..InvocationRecord::default()
        }
    };
    match result {
        Ok(receipt) => match receipt.status {
            ReceiptStatus::Completed { output } => {
                let mut ended = record(InvocationStatus::Ended, output.value);
                ended.made = output.resources;
                completed(invocation, serde_json::to_value(ended).unwrap_or_default())
            }
            ReceiptStatus::Accepted => completed(
                invocation,
                serde_json::to_value(record(InvocationStatus::Running, None)).unwrap_or_default(),
            ),
            ReceiptStatus::Failed { error } => {
                let mut held = record(InvocationStatus::Failed, None);
                held.failure = Some(error.code);
                completed(invocation, serde_json::to_value(held).unwrap_or_default())
            }
            ReceiptStatus::Cancelled { .. } => completed(
                invocation,
                serde_json::to_value(record(InvocationStatus::Cancelled, None)).unwrap_or_default(),
            ),
            ReceiptStatus::Rejected { error } => {
                if matches!(error, ActionCallError::ConfirmationRequired(_)) {
                    completed(
                        invocation,
                        serde_json::to_value(record(InvocationStatus::Waiting, None))
                            .unwrap_or_default(),
                    )
                } else {
                    InvocationReceipt {
                        invocation,
                        status: ReceiptStatus::Rejected { error },
                    }
                }
            }
        },
        Err(ActionCallError::ConfirmationRequired(_)) => completed(
            invocation,
            serde_json::to_value(record(InvocationStatus::Waiting, None)).unwrap_or_default(),
        ),
        Err(error) => InvocationReceipt {
            invocation,
            status: ReceiptStatus::Rejected { error },
        },
    }
}

/// What an action's parameter type is called in the catalogue.
fn param_type_name(ty: ParamType) -> &'static str {
    match ty {
        ParamType::Text | ParamType::DateTime => "text",
        // What is typed into it is kept by no record: a form shows a field that hides it.
        ParamType::Secret => "secret",
        ParamType::Integer => "int",
        ParamType::Number => "float",
        ParamType::Boolean => "bool",
        ParamType::Resource => "resource",
        ParamType::Object => "object",
        ParamType::Array => "list",
    }
}

/// An app's name as a person reads it: its last id segment, in sentence case.
fn app_label(app: &str) -> String {
    tilo_actions::field_type::label_of(app.rsplit('.').next().unwrap_or(app))
}

/// What `actions.catalogue` answers: the actions offered, or why they could not be read, as the
/// `Catalogue` record the language declares. A catalogue that could not be read answers so rather
/// than failing the call, so the code that asked says it in its own words.
fn catalogue_answer(
    page: Result<CataloguePage, ActionCallError>,
    app: Option<&str>,
) -> serde_json::Value {
    let (offers, failure) = match page {
        Ok(page) => (catalogue_offers(page, app), String::new()),
        Err(error) => (Vec::new(), error.to_string()),
    };
    serde_json::json!({ "offers": offers, "failure": failure })
}

/// The rows of `page` this caller is offered, as the `Offered` records code reads, kept to one
/// app's when `app` names it.
fn catalogue_offers(page: CataloguePage, app: Option<&str>) -> Vec<serde_json::Value> {
    page.rows
        .into_iter()
        .filter(|row| app.is_none_or(|app| row.app_id == app))
        .filter_map(|row| {
            let action = row.action?;
            Some(serde_json::json!({
                "address": format!(
                    "{}/{}#{}",
                    row.app_id, action.address.resource, action.address.action
                ),
                "app": row.app_id,
                "app_label": app_label(&row.app_id),
                "label": action.action_label,
                "resource": action.resource_label,
                "resource_kind": row.resource.kind,
                "resource_id": row.resource.id,
                "kind": if action.contract.kind == ActionKind::Read { "read" } else { "effect" },
                "params": action.params.iter().map(|param| serde_json::json!({
                    "name": param.name,
                    "ty": param_type_name(param.ty),
                    "required": param.required,
                    // What a value is beyond its type, when it is more: a file on this
                    // device, or the kind of resource it names.
                    "takes": param.resource_kind().unwrap_or_else(
                        || if param.takes_file() { "file" } else { "" }
                    ),
                })).collect::<Vec<_>>(),
                "confirms": !matches!(action.contract.confirmation, ConfirmationPolicy::None),
            }))
        })
        .collect()
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]
mod tests {
    use super::*;
    use tilo_action_services::workspace_invocations::InvocationBy;

    /// A call by address that nothing answers says so in words: the address it looked for, not
    /// a general refusal that reads as though the registry were empty.
    #[test]
    fn a_call_nothing_answers_names_the_address_it_looked_for() {
        let refusal = nothing_answers("tilo.vault", "vault", "add");
        assert!(
            refusal
                .to_string()
                .contains("tilo.vault offers no vault#add here"),
            "the address looked for is the finding: {refusal}"
        );
    }

    /// An address names the app, the resource and the verb, and nothing names no resource.
    #[test]
    fn an_address_is_the_app_the_resource_and_the_verb() {
        let (app, resource, verb) =
            address_parts(&Address::parse("so.tilo.notes/notes.note:1#write").unwrap()).unwrap();
        assert_eq!(app, "so.tilo.notes");
        assert_eq!(resource, "notes.note:1");
        assert_eq!(verb, "write");
        // A resource nested in another is still the resource.
        let (_, resource, _) =
            address_parts(&Address::parse("so.tilo.notes/nb1/pages/p2#write").unwrap()).unwrap();
        assert_eq!(resource, "nb1/pages/p2");
        assert!(
            address_parts(&Address::parse("so.tilo.notes#write").unwrap()).is_none(),
            "a call names the resource it acts on"
        );
        assert!(address_parts(&Address::parse("so.tilo.notes/notes.note:1").unwrap()).is_none());
    }

    /// A catalogue that could not be read answers its reason where the actions would stand, and
    /// one that was read names no failure: the language's `Catalogue` record.
    #[test]
    fn a_catalogue_says_what_was_offered_or_why_it_could_not_be_read() {
        let failed = catalogue_answer(
            Err(ActionCallError::Unavailable {
                reason: "the registry is off".to_owned(),
            }),
            None,
        );
        assert_eq!(failed["offers"], serde_json::json!([]));
        assert_eq!(
            failed["failure"],
            serde_json::json!("remote actions are unavailable: the registry is off")
        );

        let read = catalogue_answer(Ok(CataloguePage::default()), Some("so.tilo.notes"));
        assert_eq!(read["offers"], serde_json::json!([]));
        assert_eq!(read["failure"], serde_json::json!(""));
    }

    /// A parameter that takes a file on this device says so where code reads it, so an app
    /// offering its actions on a file knows what the value is.
    #[test]
    fn a_parameter_that_takes_a_file_says_so() {
        let action = tilo_actions::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new("shortcuts.shortcut:archive", "run"),
            resource_kind: "shortcuts.shortcut".to_owned(),
            resource_label: "Archive".to_owned(),
            action_label: "Run Archive".to_owned(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::default(),
            kind: tilo_actions::OperationKind::Effect,
            contract: tilo_actions::ActionContract::default(),
            input: tilo_actions::InputSpec::None,
            params: vec![
                tilo_actions::ActionParam::required("file", ParamType::Text, "The file").of_file(),
            ],
            view: None,
        };
        let row = tilo_actions::remote::CatalogueRow {
            provider: "workspace:w1".to_owned(),
            app_id: "so.tilo.shortcuts".to_owned(),
            resource: tilo_actions::remote::CatalogueResource {
                id: "shortcuts.shortcut:archive".to_owned(),
                kind: "shortcuts.shortcut".to_owned(),
                label: "Archive".to_owned(),
                presentation: None,
            },
            action: Some(action),
            ..tilo_actions::remote::CatalogueRow::default()
        };
        let offers = catalogue_offers(
            CataloguePage {
                rows: vec![row],
                ..CataloguePage::default()
            },
            None,
        );
        assert_eq!(offers[0]["params"][0]["takes"], "file");
    }

    /// A call kept as its asked record reads as the invocation that waits; a denied one is the
    /// refusal it is.
    #[test]
    fn a_waiting_call_reads_as_waiting_and_a_denied_one_is_refused() {
        let who = InvocationBy::default();
        let asked = answered(
            InvocationId::new(),
            1,
            "notes.note:1#write",
            &who,
            Ok(InvocationReceipt {
                invocation: InvocationId::new(),
                status: ReceiptStatus::Rejected {
                    error: ActionCallError::ConfirmationRequired(Box::default()),
                },
            }),
        );
        let ReceiptStatus::Completed { output } = asked.status else {
            panic!("a waiting call answers its invocation: {asked:?}");
        };
        assert_eq!(output.value.unwrap()["status"], "waiting");

        let denied = answered(
            InvocationId::new(),
            1,
            "notes.note:1#write",
            &who,
            Ok(InvocationReceipt {
                invocation: InvocationId::new(),
                status: ReceiptStatus::Rejected {
                    error: ActionCallError::NotPermitted,
                },
            }),
        );
        assert!(matches!(denied.status, ReceiptStatus::Rejected { .. }));
    }

    /// A call that made something names it in the record its caller reads, by the address its
    /// answer gave: what a step that made a task opens.
    #[test]
    fn an_ended_call_names_what_it_made() {
        let made = answered(
            InvocationId::new(),
            1,
            "so.tilo.tasks#new_task",
            &InvocationBy::default(),
            Ok(InvocationReceipt {
                invocation: InvocationId::new(),
                status: ReceiptStatus::Completed {
                    output: ActionOutput {
                        value: None,
                        resources: vec!["tl:so.tilo.tasks:root-t/milk".to_owned()],
                    },
                },
            }),
        );
        let ReceiptStatus::Completed { output } = made.status else {
            panic!("an ended call answers its invocation: {made:?}");
        };
        let record = output.value.expect("the invocation's record");
        assert_eq!(record["status"], "ended");
        assert_eq!(
            record["made"],
            serde_json::json!(["tl:so.tilo.tasks:root-t/milk"]),
            "{record}"
        );
    }
}
