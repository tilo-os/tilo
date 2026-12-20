//! Providers that publish a live action directory instead of an eager
//! surface: browsing a page of it, resolving a canonical route's provider,
//! and admitting an action its owner re-resolves on the broker's local set.

use std::sync::Arc;

use tilo_action_calls::Reservation;
use tilo_actions::remote::{
    ActionCallError, CONFIRMED_ACTION_NEEDS_REVISION, Caller, CataloguePage, CatalogueProvider,
    CatalogueQuery, CatalogueResource, CatalogueRow, InvocationReceipt, InvokeRequest, Pending,
    pending,
};

use super::super::{
    ActionDirectoryBridgeError, ActionDirectoryBridgeReply, ActionDirectoryBridgeResponse,
    ActionDirectoryRoot, AppBrokerState, InvocationInputs, PublishedSurface,
    published_directory_action, validate_directory_target_input,
};
use super::{Started, check_execution, oversized_argument};
use crate::collab_broker::CrdtRoute;

impl AppBrokerState {
    /// The directory root publishing `peer_id` in a workspace `caller` may
    /// act in, with the actor the caller is admitted as there.
    pub(super) fn directory_root_for(
        &self,
        caller: &Caller,
        peer_id: u64,
    ) -> Option<ActionDirectoryRoot> {
        let workspaces = self.workspace_ids_for(caller);
        self.action_directory_roots()
            .into_iter()
            .find(|root| root.peer_id == peer_id && workspaces.contains(&root.cluster_id))
    }

    pub(super) fn canonical_provider_page(
        &self,
        caller: &Caller,
        query: &CatalogueQuery,
    ) -> Result<CataloguePage, ActionCallError> {
        let route = query
            .canonical_route
            .as_ref()
            .ok_or(ActionCallError::UnknownAction)?;
        if query.max_results != 0
            || query.provider.is_some()
            || query.app_id.is_some()
            || query.view_resource.is_some()
            || query.parent_resource.is_some()
            || !query.needle.is_empty()
            || query.target.is_some()
            || query.action.is_some()
            || query.revision.is_some()
            || !query.cursor.is_empty()
            || query.limits.is_some()
            || query.unavailable_only
        {
            return Err(ActionCallError::InvalidRequest {
                reason: "a canonical route lookup must request only its provider".into(),
            });
        }
        if self
            .decide_for(caller, &route.workspace, |_, _, _| ())
            .is_none()
        {
            return Err(ActionCallError::NotPermitted);
        }
        let mut page = CataloguePage {
            exhausted: true,
            revision: "canonical-route-v1".into(),
            ..CataloguePage::default()
        };
        if let Some((root, token)) = self.canonical_directory(route)? {
            page.providers.push(CatalogueProvider {
                provider: token,
                app_id: root.app_id,
                workspace: root.cluster_id,
                document_id: root.document_id,
                browsable: true,
                live: false,
            });
        }
        Ok(page)
    }

    pub(super) fn query_directory(
        &self,
        caller: &Caller,
        root: &ActionDirectoryRoot,
        query: &CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        // A directory root publishes one application's rows, so a query for
        // another application is answered empty without asking it: nothing
        // it holds could match. The caller's workspace was checked before here.
        if query
            .app_id
            .as_deref()
            .is_some_and(|app| app != root.app_id.as_str())
        {
            return Pending::ready(Ok(CataloguePage {
                exhausted: true,
                ..CataloguePage::default()
            }));
        }
        let actor = self.caller_actor(caller);
        let queue = self.action_directory_request_queue();
        let reply = if let Some(target) = &query.target {
            let Some(revision) = query
                .revision
                .clone()
                .filter(|revision| !revision.is_empty())
            else {
                return Pending::ready(Err(ActionCallError::InvalidRequest {
                    reason: "resolving a target needs the revision it was chosen at".into(),
                }));
            };
            queue.try_resolve_pending(
                actor,
                &root.cluster_id,
                root.peer_id,
                revision,
                &target.resource,
                &target.action,
            )
        } else {
            let limits = query.limits.unwrap_or_default();
            queue.try_query_pending(
                actor,
                &root.cluster_id,
                runtime_collab::ActionDirectoryQuery {
                    peer_id: root.peer_id,
                    revision: query.revision.clone().unwrap_or_default(),
                    cursor: query.cursor.clone(),
                    needle: query.needle.clone(),
                    parent_resource: query.parent_resource.clone().unwrap_or_default(),
                    max_results: u32::try_from(query.page_size()).unwrap_or(1),
                    // The broker clamps every budget to its own maxima.
                    max_bytes: limits.max_bytes.unwrap_or(u32::MAX),
                    max_work: limits.max_work.unwrap_or(u32::MAX),
                    max_depth: limits.max_depth.unwrap_or(u16::MAX),
                    resource_name: query.resource_name.clone().unwrap_or_default(),
                },
            )
        };
        let root = root.clone();
        let caller = caller.clone();
        let unavailable_only = query.unavailable_only;
        match reply {
            Ok(reply) => reply.map(move |reply| {
                check_execution(&caller)?;
                let mut page = directory_page(&root, reply)?;
                // What cannot run now, as the directory answered it: a window's controls bound
                // to an action of this app draw disabled with the reason.
                if unavailable_only {
                    page.rows.retain(|row| {
                        row.action.as_ref().is_some_and(|action| {
                            matches!(
                                action.contract.availability,
                                tilo_actions::Availability::Unavailable { .. }
                            )
                        })
                    });
                }
                Ok(page)
            }),
            Err(error) => Pending::ready(Err(bridge_error(&root.app_id, error))),
        }
    }

    /// The directory publishing `request`'s target, when the action is not
    /// on the provider's eager surface.
    pub(super) fn directory_target(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Option<ActionDirectoryRoot> {
        let peer_id = request.target.provider.parse::<u64>().ok()?;
        let address = &request.target.address;
        let eager = self.publishers.surfaces.lock().is_ok_and(|surfaces| {
            surfaces.get(&peer_id).is_some_and(|surface| {
                surface.live
                    && surface.actions.iter().any(|action| {
                        action.address.resource == address.resource
                            && action.address.action == address.action
                    })
            })
        });
        (!eager)
            .then(|| self.directory_root_for(caller, peer_id))
            .flatten()
    }

    pub(super) fn invoke_directory(
        self: &Arc<Self>,
        caller: &Caller,
        root: ActionDirectoryRoot,
        origin: Option<&super::super::published_invocation::InvocationCaller>,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // A request naming no revision acts on the directory as it is now:
        // its owner resolves it so, in the same turn this broker admits it,
        // instead of the caller first reading the revision across the same
        // two hops.
        let revision = match request.revision.as_deref() {
            None => String::new(),
            Some("") => {
                return Pending::ready(Err(ActionCallError::InvalidRequest {
                    reason:
                        "an empty revision names none; omit it to act on the directory as it is now"
                            .into(),
                }));
            }
            Some(revision) => revision.to_owned(),
        };
        let argument = request.argument.to_slot();
        let address = &request.target.address;
        if let Some(reason) = argument.as_deref().and_then(oversized_argument) {
            return Pending::ready(Err(ActionCallError::InvalidRequest { reason }));
        }
        if validate_directory_target_input(
            &root.cluster_id,
            &revision,
            &address.resource,
            &address.action,
            argument.as_deref(),
        )
        .is_err()
        {
            return Pending::ready(Err(ActionCallError::InvalidRequest {
                reason: "the directory target or argument is malformed".into(),
            }));
        }
        let reservation = self.reserve_invocation(caller, request);
        match reservation {
            Err(error) => return Pending::ready(Err(error)),
            Ok(Reservation::Admitted) => {
                return self.admitted_receipt(caller, request.invocation);
            }
            Ok(Reservation::Reserved) => {}
        }
        let resolved = self.action_directory_request_queue().try_resolve_pending(
            self.caller_actor(caller),
            &root.cluster_id,
            root.peer_id,
            revision,
            &address.resource,
            &address.action,
        );
        let resolved = match resolved {
            Ok(resolved) => resolved,
            Err(error) => {
                if let Ok(mut log) = self.remote_invocations.lock() {
                    log.abandon(&request.invocation);
                }
                return Pending::ready(Err(bridge_error(&root.app_id, error)));
            }
        };
        let (completer, admitted) = pending();
        let state = Arc::clone(self);
        let caller = caller.clone();
        let request = request.clone();
        let origin = origin.cloned();
        // Runs on the broker's local set in the same turn the owner answered,
        // so nothing can change between resolution and admission.
        resolved.then(move |reply| {
            // An action of a record another device hosts runs there: nothing
            // is admitted here, and the host's receipt is the answer.
            if let Some(forward) =
                state.directory_forward(&caller, &root, &request, origin.as_ref(), reply.as_ref())
            {
                if let Ok(mut log) = state.remote_invocations.lock() {
                    log.abandon(&request.invocation);
                }
                super::answer_with(state.send_to_host(&caller, forward), completer);
                return;
            }
            // A caller that stopped waiting (its admission deadline passed)
            // has already been told the action did not start; keep it so.
            let staged = if completer.is_abandoned() {
                Err(ActionCallError::Unavailable {
                    reason: "the caller stopped waiting for admission".into(),
                })
            } else {
                state.start_resolved(
                    &caller,
                    &root,
                    &request,
                    origin.as_ref(),
                    argument.as_deref(),
                    reply,
                )
            };
            // Answered once admitted durably and delivered.
            state
                .finish_started(request.invocation, staged.map(Started::Staged))
                .then(move |receipt| {
                    completer.complete(receipt.unwrap_or_else(|| {
                        Err(ActionCallError::Unavailable {
                            reason: "the admission was dropped".into(),
                        })
                    }));
                });
        });
        admitted
    }

    fn start_resolved(
        &self,
        caller: &Caller,
        root: &ActionDirectoryRoot,
        request: &InvokeRequest,
        origin: Option<&super::super::published_invocation::InvocationCaller>,
        argument: Option<&str>,
        reply: Option<ActionDirectoryBridgeReply>,
    ) -> Result<super::super::StagedJob, ActionCallError> {
        let stale = || ActionCallError::StaleRevision;
        let (row, resolved) = match reply {
            Some(Ok(ActionDirectoryBridgeResponse::Resolution(
                runtime_collab::ActionDirectoryResolution::Found { row, revision },
            ))) => (row, revision),
            Some(Ok(ActionDirectoryBridgeResponse::Resolution(
                runtime_collab::ActionDirectoryResolution::StaleRevision,
            ))) => return Err(stale()),
            Some(Ok(_)) => return Err(ActionCallError::UnknownAction),
            Some(Err(error)) => return Err(bridge_error(&root.app_id, error)),
            None => {
                return Err(ActionCallError::Unavailable {
                    reason: "the action directory went away".into(),
                });
            }
        };
        // The admission is bound to the revision the caller chose the target
        // at or, when it named none, the one its owner resolved it against
        // just now: a host refuses to run it once the directory moved on.
        // An owner that names no revision for an empty one resolved nothing
        // the host could check against later.
        let revision = request.revision.clone().or(resolved).ok_or_else(stale)?;
        let offered =
            published_directory_action(&row).map_err(|_| ActionCallError::UnknownAction)?;
        // A person's confirmation covers the action as they were shown it.
        // Without the revision it was shown at, the broker cannot tell that
        // from the action as it is now, so only reads and plain edits act on
        // the directory as it is now.
        if request.revision.is_none()
            && offered.contract.confirmation_for_argument(argument)
                != tilo_actions::ConfirmationPolicy::None
        {
            return Err(ActionCallError::InvalidRequest {
                reason: CONFIRMED_ACTION_NEEDS_REVISION.into(),
            });
        }
        let actor = self.caller_actor(caller);
        let token = self.confirmation_token(
            root.peer_id,
            &root.app_id,
            &offered,
            argument,
            &actor,
            (
                request.confirmation.as_ref(),
                self.answered_for_person(caller, request.confirmation.as_ref())?,
            ),
        )?;
        let surface = PublishedSurface {
            peer_id: root.peer_id,
            app_id: root.app_id.clone(),
            route: CrdtRoute {
                app_id: root.app_id.clone(),
                cluster_id: root.cluster_id.clone(),
                document_id: root.document_id.clone(),
            },
            actions: vec![offered.clone()],
            live: true,
        };
        let _admission = self
            .admission_lock
            .lock()
            .map_err(|_| ActionCallError::Unavailable {
                reason: "invocation admission unavailable".into(),
            })?;
        if request
            .target
            .provider
            .starts_with(super::super::canonical_route::PROVIDER_PREFIX)
            && self.canonical_token_directory(&request.target.provider)? != *root
        {
            return Err(ActionCallError::UnknownAction);
        }
        self.dispatch_invocation_from_offered_owned(
            root.peer_id,
            (surface, offered),
            InvocationInputs {
                original_request: Some(request),
                caller: Some(caller),
                requested: Some(request.invocation),
                execution: super::super::ExecutionScope::for_call(caller, request.invocation),
                argument,
                actor: &actor,
                confirmation_token: token.as_deref(),
                context: request.context.clone(),
            },
            super::super::AdmissionProvenance {
                revision: Some(&revision),
                origin: origin.cloned(),
                retained_time: None,
            },
        )
        .map_err(super::super::Refusal::into_call_error)
    }
}

/// A directory row, already validated and permission-checked on the local
/// set, as a catalogue row; one that does not convert refuses the page with
/// its reason instead of leaving it a row short.
fn directory_row(
    root: &ActionDirectoryRoot,
    row: &runtime_collab::ActionDirectoryRow,
) -> Result<CatalogueRow, ActionCallError> {
    let action = row
        .action
        .as_ref()
        .map(|_| published_directory_action(row))
        .transpose()
        .map_err(|error| ActionCallError::Unavailable {
            reason: format!(
                "{} published an unusable directory row: {error}",
                root.app_id
            ),
        })?;
    Ok(CatalogueRow {
        offered: None,
        provider: root.peer_id.to_string(),
        app_id: root.app_id.clone(),
        parent_resource: row.parent_resource.clone(),
        resource: CatalogueResource {
            id: row.resource.clone(),
            kind: row.resource_kind.clone(),
            label: row.resource_label.clone(),
            presentation: row.presentation.clone(),
        },
        action,
        has_children: row.has_children,
        visibility: row.visibility.clone(),
        surface: None,
    })
}

fn directory_page(
    root: &ActionDirectoryRoot,
    reply: ActionDirectoryBridgeReply,
) -> Result<CataloguePage, ActionCallError> {
    match reply.map_err(|error| bridge_error(&root.app_id, error))? {
        ActionDirectoryBridgeResponse::Page(page) => Ok(CataloguePage {
            locator: None,
            rows: page
                .rows
                .iter()
                .map(|row| directory_row(root, row))
                .collect::<Result<_, _>>()?,
            revision: page.revision,
            providers: Vec::new(),
            packages: Vec::new(),
            next_cursor: page.next_cursor,
            exhausted: page.exhausted,
            stale_cursor: page.stale_cursor,
            budget_exhausted: page.budget_exhausted,
            unavailable: None,
        }),
        ActionDirectoryBridgeResponse::Resolution(resolution) => {
            let mut page = CataloguePage {
                exhausted: true,
                ..CataloguePage::default()
            };
            match resolution {
                runtime_collab::ActionDirectoryResolution::Found { row, revision } => {
                    page.revision = revision.unwrap_or_default();
                    page.rows.push(directory_row(root, &row)?);
                }
                runtime_collab::ActionDirectoryResolution::StaleRevision => {
                    page.stale_cursor = true;
                }
                runtime_collab::ActionDirectoryResolution::NotFound
                | runtime_collab::ActionDirectoryResolution::Unavailable => {}
            }
            Ok(page)
        }
    }
}

pub(super) fn bridge_error(app: &str, error: ActionDirectoryBridgeError) -> ActionCallError {
    match error {
        ActionDirectoryBridgeError::InvalidRequest => ActionCallError::InvalidRequest {
            reason: "the directory request is malformed".into(),
        },
        ActionDirectoryBridgeError::TimedOut => ActionCallError::Unavailable {
            reason: format!(
                "{app}'s action directory did not answer in time: it is publishing a change, or hung"
            ),
        },
        // The directory's own word, so a refusal is told apart from a
        // republish and from a directory that is not there. A continuation
        // for a page read before a change is the caller's to read again from
        // the first page, which its typed refusal says.
        ActionDirectoryBridgeError::Refused(reason)
            if reason == super::super::directory_pagination::STALE_CONTINUATION =>
        {
            ActionCallError::StaleRevision
        }
        ActionDirectoryBridgeError::Refused(reason) => ActionCallError::Unavailable {
            reason: format!("{app}'s action directory refused the ask: {reason}"),
        },
        ActionDirectoryBridgeError::Busy => ActionCallError::Unavailable {
            reason: format!("{app}'s action directory is busy"),
        },
    }
}
