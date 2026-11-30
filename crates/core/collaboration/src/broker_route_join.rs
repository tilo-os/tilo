//! A route beside an app's own joins on a task of its own, within a bound:
//! the app's connection goes on while it joins, and a join that fails or
//! passes the bound ends with a reason the app shows.

use super::{
    BridgeState, DocumentRoute, InboundBridge, KeySignal, RouteSpec, SdkCommand, SdkJoinContext,
    SdkRoute, follow_channel_keys, record_sync, spawn_content_stream, spawn_context_stream,
    take_invocations_once_current, tokio_mpsc,
};
use crate::time::Duration;
use tilo_lock::MutexRecover as _;

/// The longest a route beside the app's own may take to join, its first
/// read of the store included, before it ends unjoined with a reason the app
/// shows. The app's own route reports what holds its join up instead
/// ([`super::report_join_hold`]).
#[cfg(not(test))]
pub(super) const ROUTE_JOIN_WAIT: Duration = Duration::from_secs(60);
#[cfg(test)]
pub(super) const ROUTE_JOIN_WAIT: Duration = Duration::from_secs(2);

/// What a route's join running beside the shovel holds of the shovel's own
/// connection and identity.
pub(super) struct JoinInputs {
    pub(super) asks_channel_keys: bool,
    pub(super) key_signals: tokio_mpsc::UnboundedSender<KeySignal>,
    pub(super) client: runtime_collab::CollabClient,
    pub(super) member_kind: &'static str,
    pub(super) inbound_tx: InboundBridge,
}

/// A route's join that ended: the route, or why it did not join.
pub(super) type JoinedRoute = (RouteSpec, Result<SdkRoute, String>);

/// How a route's join ends.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum JoinEnds {
    /// With its first read, within [`ROUTE_JOIN_WAIT`]: a route beside the app's own, whose
    /// broker or first read never answers, ends unjoined rather than waiting forever.
    WithFirstRead,
    /// When the broker answers it, or it fails with the broker's reason: the app's own route,
    /// announced by a `Hello`. Its first read gates the actions it carries instead, and no clock
    /// guesses that an answer is not coming: under load the broker's join, and the workspace's
    /// host behind it, take what they take. While it is pending the broker says what keeps it
    /// waiting, which the owner shows ([`super::report_join_hold`]).
    Announced,
}

/// Join `spec`'s route on its own task, and answer on `joined` with the route or why it did not
/// join, as `ends` says: the app's connection goes on while it joins.
pub(super) fn start_route_join(
    inputs: JoinInputs,
    spec: RouteSpec,
    resource_type: String,
    ends: JoinEnds,
    joined: tokio_mpsc::UnboundedSender<JoinedRoute>,
) {
    tokio::task::spawn_local(async move {
        let context = SdkJoinContext {
            asks_channel_keys: inputs.asks_channel_keys,
            key_signals: &inputs.key_signals,
            client: &inputs.client,
            member_kind: inputs.member_kind,
            inbound_tx: &inputs.inbound_tx,
            first_read: match ends {
                JoinEnds::WithFirstRead => record_sync::FirstRead::Awaited,
                JoinEnds::Announced => record_sync::FirstRead::Followed,
            },
        };
        let join = join_route(&context, &spec, &resource_type);
        let result = match ends {
            JoinEnds::WithFirstRead => match tokio::time::timeout(ROUTE_JOIN_WAIT, join).await {
                Ok(result) => result,
                Err(_) => Err(format!(
                    "{}: the record did not load within {} s",
                    crate::ROUTE_JOIN_FAILED,
                    ROUTE_JOIN_WAIT.as_secs()
                )),
            },
            JoinEnds::Announced => {
                tokio::pin!(join);
                let state = &inputs.inbound_tx.state;
                let key = spec.channel_id();
                let result = tokio::select! {
                    biased;
                    joined = &mut join => joined,
                    () = super::report_join_hold(&inputs.client, &key, state) => {
                        join.await
                    }
                };
                state.set_join_hold(None);
                result
            }
        };
        // The loop that started the join ends only after the last command it took, and the
        // join's answer is no longer wanted then.
        if joined.send((spec, result)).is_err() {
            tracing::debug!("collab: a route joined after its connection ended");
        }
    });
}

/// The route `command` is for, when it waits for that route to join: a command for a route not
/// joined yet starts its join.
pub(super) fn waits_on_route(command: &SdkCommand) -> Option<RouteSpec> {
    match command {
        SdkCommand::ToRoute(spec, _) | SdkCommand::InstallEncryption { spec, .. } => {
            Some(spec.clone())
        }
        SdkCommand::Resources { route, .. } => Some(route.clone()),
        _ => None,
    }
}

/// Answer `command`, which waited for a route that did not join, with why:
/// a write leaves its record unpublished, which the record's owner sends whole once the route opens.
pub(super) fn refuse_unjoined(command: SdkCommand, reason: &str, state: &BridgeState, key: &str) {
    let document = command.document_len().is_some();
    match command {
        SdkCommand::InstallEncryption { reply, .. } => {
            let _ = reply.send(Err(reason.to_owned()));
        }
        SdkCommand::Resources { reply, .. } => {
            let _ = reply.try_send(Err(reason.to_owned()));
        }
        _ => {}
    }
    // That record alone is not shared, and its owner sends it whole once the
    // route opens; the app and its other records carry on.
    if document {
        state.route_unpublished(key.to_owned());
    }
}

/// Join `spec`'s route: the broker's channel, its record read from the device's store, its
/// content's sealing, its record's changes and its streams. The caller keeps the route it
/// answers. A route that awaits its first read does not finish joining until the store answers
/// it; the app's own route is joined before its read, which gates the actions it carries
/// instead.
// Not `Send`: the route state it builds stays on the shovel thread's
// `LocalSet` (see `run_shovel`).
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
pub(super) async fn join_route(
    context: &SdkJoinContext<'_>,
    spec: &RouteSpec,
    resource_type: &str,
) -> Result<SdkRoute, String> {
    let SdkJoinContext {
        asks_channel_keys,
        key_signals,
        client,
        member_kind,
        inbound_tx,
        first_read,
    } = *context;
    let channel_id = spec.channel_id();
    inbound_tx
        .state
        .connection_snapshots
        .lock_recover()
        .remove(&channel_id);
    // Each round trip of the join is marked, so a launch's startup line says which one
    // its wait for the route went to (the route's join has been most of a cold start).
    tilo_startup_metrics::startup_mark("collab-join-start");
    let channel = client.record(&channel_id, resource_type);
    // A cluster-scope route (an empty app id: discovery and presence for every app of the
    // workspace) names no app, so the store refuses any command on it and it has no record of
    // its own: it asks nothing of the store.
    let cluster_route = spec.app_id.is_empty();
    // A chain's head names whichever of the chain's parts is the newest and holds nothing of its
    // own: opening it asks the store for that record, which holds none, and the part arrives on
    // its own route. It keeps no record, no channel keys and no streams of its own, so it asks for
    // no launch binding, and the chain's later parts arrive on their routes.
    let chain_head = spec
        .document
        .as_deref()
        .and_then(collab_types::document::DocumentId::parse)
        .is_some_and(|record| record.is_chain_head());

    // The host decides what this connection holds on a record when it first names one, and the
    // launch binding is a question about that record: asked beside the sealed question it rides
    // the same decision, instead of costing a second round trip after it. The route does not wait
    // for the binding's answer; the snapshot is kept for the reads that ask for it, once it
    // arrives, and only on a route the sealed question let through.
    let (admitted, admitted_rx) = tokio::sync::oneshot::channel();
    if !chain_head {
        let channel = channel.clone();
        let state = inbound_tx.state.clone();
        let (key, route) = (channel_id.clone(), spec.clone());
        tokio::task::spawn_local(async move {
            let Ok(snapshot) = channel.connection_snapshot().await else {
                return;
            };
            if admitted_rx.await != Ok(true) {
                return;
            }
            if snapshot.app_id == route.app_id
                && snapshot.workspace == route.cluster_id.to_string()
                && snapshot.document == route.document.as_deref().unwrap_or("")
            {
                state
                    .connection_snapshots
                    .lock_recover()
                    .insert(key, snapshot);
            }
        });
    }

    // Whether the workspace seals what it keeps: the question the join rests on, so a record the
    // app may not open ends its route here, with the host's reason.
    let sealed = if cluster_route {
        false
    } else {
        match channel.sealed().await {
            Ok(sealed) => sealed,
            Err(error) => {
                let _ = admitted.send(false);
                tracing::warn!(
                    "collab: opening record {channel_id} failed ({error}); route unavailable"
                );
                return Err(format!("{}: {error}", crate::ROUTE_JOIN_FAILED));
            }
        }
    };
    let _ = admitted.send(true);
    tilo_startup_metrics::startup_mark("collab-join-channel");

    if chain_head {
        inbound_tx.state.document_reads.chain_head(&channel_id)?;
        record_sync::ask_head(&channel, spec, inbound_tx).await?;
        tilo_startup_metrics::startup_mark("collab-join-chain-head");
        return Ok(SdkRoute {
            _moderation: None,
            document: DocumentRoute {
                spec: spec.clone(),
                channel,
                frontier: record_sync::Frontier::default(),
                encryption: std::sync::Arc::new(std::sync::Mutex::new(
                    super::super::route_keys::RouteKeys::plain(),
                )),
            },
            _record: None,
        });
    }

    // The record's changes go to the device's store, which seals and signs
    // them; the content the record references is sealed here, under the
    // record channel's keys, so a route of a certified endpoint asks for them.
    //
    // A cluster-scope route (an empty app id: discovery and presence for
    // every app of the workspace, as an agent joins to learn the catalogue)
    // names no app of its own, so the identity service can never grant it
    // keys: it refuses the question, and a route left waiting for an
    // answer it cannot get asks again for the whole life of the
    // connection. It carries no record and stores no content, so it asks for
    // no keys and its timer is never armed for it. Nor does it follow the
    // workspace's changes: each app's own routes carry them.
    let sealed = !cluster_route && sealed;
    let encrypted = asks_channel_keys && !cluster_route && sealed;
    let encryption = std::sync::Arc::new(std::sync::Mutex::new(if encrypted {
        super::super::route_keys::RouteKeys::requested()
    } else {
        super::super::route_keys::RouteKeys::plain()
    }));
    if encrypted {
        follow_channel_keys(channel.clone(), channel_id.clone(), key_signals.clone());
    }
    tilo_startup_metrics::startup_mark("collab-join-window-binding");

    // Every route's record is followed through the device's store: as it opens, the store reads
    // what it holds and the app merges it; from then on each notice of the record changing
    // reads the changes the app lacks. A cluster route names no record and follows none.
    let frontier = record_sync::Frontier::default();
    // The record's context is followed in the background: its subscription is asked for here,
    // before the first read, so a change made while it is out is announced and not lost, and the
    // route is joined without waiting for the store to answer it. Its content is subscribed before
    // the read as well, and is waited for: what the record references is served from it.
    let changed = std::rc::Rc::new(tokio::sync::Notify::new());
    {
        let (channel, inbound_tx) = (channel.clone(), inbound_tx.clone());
        let changed = std::rc::Rc::clone(&changed);
        tokio::task::spawn_local(async move {
            spawn_context_stream(&channel, Some(changed), &inbound_tx).await;
        });
    }
    spawn_content_stream(&channel, spec.clone(), inbound_tx).await;
    let record = if cluster_route {
        inbound_tx.state.document_reads.ready(&channel_id)?;
        None
    } else {
        // A person's route is ready once the window took its first read in, and an action it
        // carries waits for that; an agent's or a service's route carries no document owner to
        // wait for.
        let ready = if member_kind == "person" {
            inbound_tx.state.document_reads.pending(&channel_id)?
        } else {
            inbound_tx.state.document_reads.ready(&channel_id)?;
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))
        };
        match record_sync::join(
            channel.clone(),
            spec.clone(),
            frontier.clone(),
            ready,
            changed,
            inbound_tx.clone(),
            first_read,
        )
        .await
        {
            Ok(follower) => Some(follower),
            Err(error) => {
                inbound_tx
                    .state
                    .document_reads
                    .join_failed(&channel_id, error.clone());
                return Err(format!("{}: {error}", crate::ROUTE_JOIN_FAILED));
            }
        }
    };
    tilo_startup_metrics::startup_mark("collab-join-streams");
    take_invocations_once_current(channel.clone(), spec.clone(), inbound_tx.clone());

    // Each of these queues is optional: without it the channel runs, and the
    // warn the `map_err` closure writes says which feature it lost and why.
    let moderation =
        super::super::external_moderation::register(channel_id.clone(), channel.clone())
            .map_err(|error| {
                tracing::warn!(%error, "collab: external moderation queue unavailable");
                error
            })
            .ok();
    Ok(SdkRoute {
        _moderation: moderation,
        document: DocumentRoute {
            spec: spec.clone(),
            channel,
            frontier,
            encryption,
        },
        _record: record,
    })
}
