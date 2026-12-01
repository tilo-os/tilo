//! The broker transport: the `runtime-collab` client on a worker thread (the
//! "shovel") whose `LocalSet` keeps every route's state. The owner reaches it
//! over bounded queues ([`CollabTransport::submit`] / [`CollabTransport::drain`]).
//! Overload never closes the bridge: durable commands wait in the owner's
//! ordered spill, documents defer (`Busy`) or are refused (`TooLarge`), and
//! presence waits there with only its newest word per key.
#![allow(
    clippy::disallowed_methods,
    reason = "native host runner: the shovel thread bridges a blocking socket"
)]

#[cfg(test)]
use super::channel_key;
use super::{
    ActionDirectoryRequest, Backend, CollabEvent, CollabRequest, CollabTransport,
    CollaborationManager, DocumentMutation, DocumentPublicationError, DocumentPublicationReceipt,
    PresencePayload, PrimaryRouteState, RouteSpec, TransportCommand, TransportError,
    TransportStatus, Uuid, auto_hello_env, mpsc,
};

#[path = "broker_bytes.rs"]
mod bytes;
#[path = "refused_answer.rs"]
mod refused_answer;
use bytes::{command_bytes, event_diagnostics, remote_action_round_trip};
#[cfg(all(unix, any(test, feature = "test-support")))]
#[path = "broker_fixtures.rs"]
mod fixtures;
#[path = "broker_published.rs"]
mod published;
pub use published::SessionResource;
#[path = "inbound_bridge.rs"]
mod inbound_bridge;
#[path = "route_reads.rs"]
pub(super) mod route_reads;
use inbound_bridge::InboundBridge;
#[path = "broker_key_fetch.rs"]
mod key_fetch;
#[path = "broker_key_schedule.rs"]
mod key_schedule;
#[path = "record_sync.rs"]
mod record_sync;
#[path = "broker_route_join.rs"]
mod route_join;
use key_fetch::{
    FetchedKeys, KeyFetch, KeyQuery, certified_channel_keys, endpoint_channel_keys,
    update_route_keys,
};
use key_schedule::{KeyRound, KeySchedule, KeySignal};
#[cfg(test)]
use route_join::ROUTE_JOIN_WAIT;
use route_join::{
    JoinEnds, JoinInputs, JoinedRoute, refuse_unjoined, start_route_join, waits_on_route,
};
#[path = "native_initial.rs"]
pub mod native_initial;
#[cfg(feature = "native")]
#[path = "broker_native_join.rs"]
mod native_join;
#[cfg(feature = "native")]
pub use native_join::NativeJoin;

use crate::time::Duration;
use runtime_portal::RawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread;
use tilo_lock::MutexRecover as _;
use tokio::sync::mpsc as tokio_mpsc;
use tokio::task::LocalSet;

/// Backpressure a slow UI rather than let a cross-thread queue grow unbounded.
const ACTION_DIRECTORY_REQUEST_QUEUE: usize = 64;

/// Commands waiting behind a slow broker. Capped by count, not bytes: the
/// protocol already bounds every payload.
const SDK_COMMAND_QUEUE: usize = 256;
/// Events waiting behind a busy event loop.
const SDK_EVENT_QUEUE: usize = 256;
/// Retained payload budget per cross-thread queue, independent of the count
/// cap because one document snapshot or argument may be large.
const SDK_COMMAND_QUEUE_BYTES: usize = 4 * 1024 * 1024;
const SDK_EVENT_QUEUE_BYTES: usize = 4 * 1024 * 1024;
/// Document budgets, apart from control traffic so one large edit neither
/// starves nor fails action results. Outbound documents report
/// [`TransportError::Busy`], inbound ones wait for the owner to drain.
const SDK_DOCUMENT_COMMAND_BYTES: usize =
    collab_types::MAX_DOCUMENT_TRANSFER_BYTES + SDK_COMMAND_QUEUE_BYTES;
const SDK_DOCUMENT_EVENT_BYTES: usize =
    collab_types::MAX_DOCUMENT_TRANSFER_BYTES + SDK_EVENT_QUEUE_BYTES;
/// Re-check interval while an inbound document event waits for budget.
const SDK_DOCUMENT_EVENT_RETRY: Duration = Duration::from_millis(250);

/// The transport's outbound queue as the process reaches it from outside: the
/// session's published resources ([`SessionResource`]), the store commands of
/// the records it holds beside its windows' and the device commands (the
/// display control).
static PUBLISHED_COMMAND_BRIDGE: ProcessBridge = ProcessBridge::new();

/// The outbound queues of the process's transports, oldest first: the
/// process's own connection is the one it made first (its launch's, or the
/// one a process that is its own launcher made for itself), and a transport an
/// instance joins later in the same process for another app never takes its
/// place. While that one runs, what the process sends goes on it; once it has
/// ended, on the oldest that still runs.
struct ProcessBridge(std::sync::Mutex<Vec<tokio_mpsc::WeakSender<QueuedSdkCommand>>>);

impl ProcessBridge {
    const fn new() -> Self {
        Self(std::sync::Mutex::new(Vec::new()))
    }

    /// Have `outbound` carry what the process sends once every transport made
    /// before it has ended.
    fn register(&self, outbound: tokio_mpsc::WeakSender<QueuedSdkCommand>) {
        let mut held = self.0.lock_recover();
        held.retain(|sender| sender.strong_count() > 0);
        held.push(outbound);
    }

    /// The queue of the oldest transport that still runs.
    fn sender(&self) -> Option<tokio_mpsc::Sender<QueuedSdkCommand>> {
        let mut held = self.0.lock_recover();
        held.retain(|sender| sender.strong_count() > 0);
        held.iter().find_map(tokio_mpsc::WeakSender::upgrade)
    }
}

/// How long a store command waits for its workspace's answer.
const RESOURCE_COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the store may take over an app's resource command before the connection says which
/// one it was: a command still unanswered is found by its id along the way.
const SLOW_RESOURCE_COMMAND: crate::time::Duration = crate::time::Duration::from_secs(1);

/// Send `command`, in the store's encoding (`collab_types::store::wire::Command`), to the
/// workspace's one store on the route `app_id` joined to workspace `cluster`, joining it first
/// when it has not: the store commands a window's own record goes by, for the records the process
/// holds beside its windows'. The answer comes on the returned receiver.
///
/// # Errors
/// The process has no connection to the workspace.
pub fn resource_command(
    app_id: &str,
    cluster: uuid::Uuid,
    command: Vec<u8>,
) -> Result<mpsc::Receiver<Result<Vec<u8>, String>>, String> {
    let sender = PUBLISHED_COMMAND_BRIDGE
        .sender()
        .ok_or_else(|| "this process has no workspace connection".to_owned())?;
    let (reply, received) = mpsc::sync_channel(1);
    if !enqueue_sdk_command(
        &sender,
        SdkCommand::Resources {
            route: RouteSpec::app(app_id, cluster),
            command,
            reply,
        },
        &BridgeState::new(),
    ) {
        return Err("the workspace connection is unavailable".into());
    }
    Ok(received)
}

/// Whether this process has a workspace connection a store command can go on.
#[must_use]
pub fn has_resource_connection() -> bool {
    PUBLISHED_COMMAND_BRIDGE.sender().is_some()
}

static DISPLAY_COMMAND_BUDGET: std::sync::OnceLock<BridgeState> = std::sync::OnceLock::new();

/// Ask the native host to inspect or change its display transaction. Call off
/// the frame thread; the existing bridge and response wait remain bounded.
pub fn display_control(
    command: Vec<u8>,
    origin: runtime_collab::settings::DisplayOrigin,
) -> Result<Vec<u8>, String> {
    if command.len() > 64 * 1024 {
        return Err("The display request exceeds its wire bound.".into());
    }
    let sender = PUBLISHED_COMMAND_BRIDGE
        .sender()
        .ok_or("Displays need the certified collaboration service.")?;
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    if !enqueue_sdk_command(
        &sender,
        SdkCommand::DisplayControl {
            origin,
            command,
            reply: reply_tx,
        },
        DISPLAY_COMMAND_BUDGET.get_or_init(BridgeState::new),
    ) {
        return Err("The display request queue is unavailable.".into());
    }
    reply_rx
        .recv_timeout(Duration::from_secs(4))
        .map_err(|_| "The display service did not respond.".to_string())?
}

/// What the owner thread asks of one of the session's published resources.
pub(super) enum PublishedCommand {
    /// Follow a resource's reading, handing each to `readings` (always the
    /// newest: a reading that arrives before the owner took the one before
    /// it replaces it) and the one the watch begins at to `first`, waking
    /// whatever view `wake` holds.
    Watch {
        resource: Arc<str>,
        readings: Arc<std::sync::Mutex<Option<crate::PublishedReading>>>,
        wake: Arc<std::sync::Mutex<Option<tilo_rt::wake::WakeHandle>>>,
        first: mpsc::SyncSender<crate::PublishedReading>,
        cancel: tokio::sync::watch::Receiver<()>,
    },
    /// Take an action of one, answering the action API's verdict.
    Invoke {
        resource: Arc<str>,
        action: String,
        arguments: serde_json::Map<String, serde_json::Value>,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
}

/// Serve one [`PublishedCommand`] on the shovel, where the session's
/// services are reached.
async fn published_command(client: &runtime_collab::CollabClient, command: PublishedCommand) {
    let services = client.services();
    match command {
        PublishedCommand::Watch {
            resource,
            readings,
            wake,
            first,
            mut cancel,
        } => {
            let stream = match services.watch(&resource).await {
                Ok(stream) => stream,
                Err(error) => {
                    let _ =
                        first.try_send(crate::PublishedReading::Failed(published_error(&error)));
                    return;
                }
            };
            tokio::task::spawn_local(async move {
                let mut first = Some(first);
                loop {
                    let reading = tokio::select! {
                        // The owner dropped its handle: the watch ends with it.
                        _ = cancel.changed() => return,
                        reading = stream.read() => reading,
                    };
                    let (delivery, ended) = match reading {
                        Ok(reading) => match reading.reading {
                            Some(reading) => (crate::PublishedReading::Reading(reading), false),
                            // No service is up for it yet; one may be at a
                            // later revision, so the watch stays on. Nothing
                            // is known of the resource, which is not the same
                            // as its having failed to read.
                            None => (crate::PublishedReading::Pending, false),
                        },
                        Err(error) => (
                            crate::PublishedReading::Failed(published_error(&error)),
                            true,
                        ),
                    };
                    if let Some(answer) = first.take() {
                        let _ = answer.try_send(delivery.clone());
                    }
                    *readings
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(delivery);
                    let view = wake
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clone();
                    if let Some(view) = view {
                        view.wake();
                    }
                    if ended {
                        return;
                    }
                }
            });
        }
        PublishedCommand::Invoke {
            resource,
            action,
            arguments,
            reply,
        } => {
            let result = match services.invoke(&resource, &action, &arguments).await {
                Ok(runtime_collab::wire::Receipt::Refused { message, .. }) => Err(message),
                Ok(_taken) => Ok(()),
                Err(error) => Err(published_error(&error)),
            };
            let _ = reply.send(result);
        }
    }
}

/// Why a call on the session's services failed, as the app reports it.
fn published_error(error: &runtime_portal::NotAvailable) -> String {
    error.to_string()
}

/// What an app is told when the session did not answer for an account's password in time.
const ACCOUNT_SECRET_UNANSWERED: &str = "This device did not answer in time. Try again.";

/// What an app is told when the session did not answer `command`: an account's password kept or
/// released is refused with the session's reason, which is written for the person; Browser's
/// website sessions say only that the account did not open.
fn service_session_refusal(
    command: &runtime_collab::BrowserServiceSessionCommand,
    error: runtime_portal::NotAvailable,
) -> String {
    tracing::warn!(%error, "the session refused a service-session request");
    match error {
        runtime_portal::NotAvailable::Refused(reason) if command.account_secret() => reason,
        _ if command.account_secret() => ACCOUNT_SECRET_UNANSWERED.to_owned(),
        _ => "This account could not be opened".to_owned(),
    }
}

/// Have the connected transport's worker send the app's unsent settings
/// writes ([`super::channel_settings`]). Without a connected transport they
/// wait for the primary route, whose join sends them.
pub(super) fn flush_settings() {
    let Some(sender) = PUBLISHED_COMMAND_BRIDGE.sender() else {
        return;
    };
    let _ = enqueue_sdk_command(&sender, SdkCommand::FlushSettings, &BridgeState::new());
}

/// Have the connected transport's worker send the app's live activity
/// ([`super::channel_live_activity`]). Without a connected transport it waits
/// for the primary route, whose join sends it.
pub(super) fn flush_live_activity() {
    let Some(sender) = PUBLISHED_COMMAND_BRIDGE.sender() else {
        return;
    };
    let _ = enqueue_sdk_command(&sender, SdkCommand::FlushLiveActivity, &BridgeState::new());
}

/// Owned mpsc pair + shovel-thread handle for SDK mode. Both directions are
/// bounded. Durable overflow waits in the owner's spill rather than losing
/// an action or invocation transition or disabling the bridge; a document
/// change that does not fit is reported to its sender instead, never
/// dropped.
///
/// Dropping the manager drops `outbound_tx`; the shovel thread's
/// `.recv()` then yields `None` and the thread exits. `_thread` is kept
/// only so the `JoinHandle` isn't detached.
pub(super) struct BrokerTransport {
    outbound_tx: tokio_mpsc::Sender<QueuedSdkCommand>,
    inbound_rx: tokio_mpsc::Receiver<QueuedCollabEvent>,
    // Native read turns remain held through the owner's event batch.
    document_turns: Vec<tokio::sync::OwnedSemaphorePermit>,
    /// The document owner each invocation in the drained batch arrived for.
    invocation_owners: std::collections::BTreeMap<u64, route_reads::DeliveryOwner>,
    state: BridgeState,
    /// The receiver stays on the application's owner thread.  RPC servers
    /// own only the cloneable sender, so a host's ask cannot touch
    /// widgets directly.
    action_directory_rx: mpsc::Receiver<ActionDirectoryRequest>,
    action_directory_tx: mpsc::SyncSender<ActionDirectoryRequest>,
    /// Reply slot of the latest [`TransportCommand::ConfirmPrimaryRoute`],
    /// answered by the shovel once it has processed every earlier command.
    pending_primary: Option<mpsc::Receiver<Result<RouteSpec, String>>>,
    /// The shovel dropped a primary-route reply unanswered: it has exited.
    worker_stopped: bool,
    /// Every invocation stream ended after [`CollabTransport::stop_invocations`],
    /// and the owner has taken every invocation they handed over.
    invocations_stopped: bool,
    /// Durable commands the bounded queue had no room for, in submission
    /// order. They wait here for the shovel to catch up instead of
    /// disabling collaboration; see [`Self::enqueue`].
    spill: std::collections::VecDeque<SdkCommand>,
    /// A queue slot held back for the next publication barrier. The owner
    /// usually waits on a receipt on its own thread, so a barrier parked in
    /// [`Self::spill`], which only the owner moves, could never be answered.
    /// Nothing else is admitted while the slot is spent, so a barrier that
    /// finds it spent has no document mutation ahead of it that
    /// [`Self::queued_barrier`] does not already cover.
    barrier_slot: Option<tokio_mpsc::OwnedPermit<QueuedSdkCommand>>,
    /// The barrier that last spent [`Self::barrier_slot`], while queued.
    queued_barrier: std::sync::Weak<BarrierReplies>,
    _thread: Option<thread::JoinHandle<()>>,
}

#[cfg(any(test, feature = "test-support"))]
#[cfg(unix)]
pub struct NativeHistoryInvocationFixture {
    pub manager: CollaborationManager,
    pub refresh: Box<dyn Fn(Vec<u8>, tokio::sync::oneshot::Receiver<()>)>,
    pub invoke: Box<dyn Fn(u64, Uuid)>,
    pub received: Box<dyn Fn() -> usize>,
    pub execution: Box<dyn Fn(Result<bool, String>)>,
    pub terminals: Box<dyn Fn() -> usize>,
    pub updates: Box<dyn Fn() -> Vec<(u64, tilo_actions::InvocationUpdate)>>,
    pub thread: thread::JoinHandle<()>,
}

impl BrokerTransport {
    /// The tid of the thread serving this connection's broker, once it runs:
    /// what a test holding the connection idle counts the wakes of.
    #[cfg(all(test, unix))]
    pub(super) fn shovel_tid(&self) -> Option<i32> {
        self.state.shovel_tid()
    }

    /// Hand a command to the shovel. A full bounded queue is backpressure,
    /// never a reason to disable collaboration: a durable command that does
    /// not fit waits in [`Self::spill`] (in order, with a newer action
    /// surface replacing an older one) and is sent as the shovel frees room.
    /// Presence waits there too, a newer word under the same key taking the
    /// place of the one waiting, so where someone is ends up said even when
    /// their typing filled the queue. Document changes report `Busy`.
    fn enqueue(&mut self, command: SdkCommand) -> Result<(), TransportError> {
        self.flush_spill();
        if !self.spill.is_empty() || !self.reserve_barrier_slot() {
            // Everything behind a parked command stays behind it, and
            // nothing goes ahead of the next barrier's slot.
            if command.document_len().is_some() {
                self.state.command_bytes.arm_budget_wake();
                return Err(TransportError::Busy);
            }
            self.park(command);
            return Ok(());
        }
        match admit_sdk_command(&self.outbound_tx, command, &self.state) {
            Ok(()) => Ok(()),
            Err(Refused {
                command: Some(command),
                ..
            }) => {
                self.park(command);
                Ok(())
            }
            Err(refused) => Err(refused.error),
        }
    }

    fn park(&mut self, command: SdkCommand) {
        match command {
            // A surface delta waiting for room folds into the one already
            // waiting for this app, so a burst of republications is one
            // delta however long the shovel stalls.
            SdkCommand::Primary(CollabRequest::PublishActionSurface { delta }) => {
                let waiting = self.spill.iter_mut().find_map(|parked| match parked {
                    SdkCommand::Primary(CollabRequest::PublishActionSurface { delta: older }) => {
                        Some(older)
                    }
                    _ => None,
                });
                if let Some(older) = waiting {
                    *older = std::mem::take(older).then(delta);
                } else {
                    self.spill.push_back(SdkCommand::Primary(
                        CollabRequest::PublishActionSurface { delta },
                    ));
                }
            }
            command => self.spill.push_back(command),
        }
        // Arm before the retry so a release racing it is never missed.
        self.state.command_bytes.arm_budget_wake();
        self.flush_spill();
    }

    /// Move parked commands into the queue while it has room.
    fn flush_spill(&mut self) {
        while !self.spill.is_empty() && self.reserve_barrier_slot() {
            let Some(command) = self.spill.pop_front() else {
                return;
            };
            match admit_sdk_command(&self.outbound_tx, command, &self.state) {
                Ok(()) => {}
                Err(Refused {
                    command: Some(command),
                    ..
                }) => {
                    self.spill.push_front(command);
                    self.state.command_bytes.arm_budget_wake();
                    return;
                }
                Err(_) => {
                    // The bridge is gone; nothing parked can be sent.
                    self.spill.clear();
                    return;
                }
            }
        }
    }

    /// Hold [`Self::barrier_slot`] before admitting anything else. False
    /// while the queue is full; the owner is woken when it drains.
    fn reserve_barrier_slot(&mut self) -> bool {
        if self.barrier_slot.is_some() {
            return true;
        }
        let mut retried = false;
        loop {
            match self.outbound_tx.clone().try_reserve_owned() {
                Ok(permit) => {
                    self.barrier_slot = Some(permit);
                    return true;
                }
                Err(tokio_mpsc::error::TrySendError::Full(_)) if !retried => {
                    // Arm before the retry so a release racing it is never missed.
                    self.state.command_bytes.arm_budget_wake();
                    retried = true;
                }
                Err(tokio_mpsc::error::TrySendError::Full(_)) => return false,
                Err(tokio_mpsc::error::TrySendError::Closed(_)) => {
                    // Admission reports the closed queue.
                    self.state.fail_closed("outbound command queue");
                    return true;
                }
            }
        }
    }

    /// Queue a publication barrier in the held slot, never in the spill:
    /// it orders only document mutations, and those are never parked.
    fn queue_barrier(&mut self, reply: BarrierReply) -> Result<(), TransportError> {
        if !self.state.is_healthy() {
            return Err(TransportError::Closed);
        }
        if self.reserve_barrier_slot() {
            let Some(slot) = self.barrier_slot.take() else {
                return Err(TransportError::Closed);
            };
            let replies = Arc::new(BarrierReplies::new(reply));
            self.queued_barrier = Arc::downgrade(&replies);
            slot.send(QueuedSdkCommand {
                command: SdkCommand::PublicationBarrier(replies),
                _reservation: self.state.command_bytes.empty_reservation(),
            });
            self.reserve_barrier_slot();
            return Ok(());
        }
        // The slot is spent and nothing was admitted since: this barrier
        // covers exactly what the queued one does.
        let reply = match self.queued_barrier.upgrade() {
            Some(queued) => match queued.join(reply) {
                Ok(()) => return Ok(()),
                Err(reply) => reply,
            },
            None => reply,
        };
        if !self.state.is_healthy() {
            return Err(TransportError::Closed);
        }
        // The barrier that spent the slot was answered (or none ever did):
        // every document mutation before this one has been handled.
        let _ = reply.send(self.state.publication_result());
        Ok(())
    }

    /// Route the process's published commands and device commands through
    /// this transport for its whole life, connecting or connected, once every
    /// transport made before it has ended ([`ProcessBridge`]): a view followed
    /// while it connects is served when the shovel takes it.
    fn register_command_bridge(&self) {
        PUBLISHED_COMMAND_BRIDGE.register(self.outbound_tx.downgrade());
    }
}

impl CollabTransport for BrokerTransport {
    fn connection_snapshot(
        &self,
        route: &RouteSpec,
    ) -> Option<runtime_collab::connection::ConnectionSnapshot> {
        if self.status() != TransportStatus::Ready {
            return None;
        }
        self.state
            .connection_snapshots
            .lock()
            .ok()?
            .get(&route.channel_id())
            .cloned()
    }
    fn status(&self) -> TransportStatus {
        match self.state.connect_phase() {
            // Why the worker stopped, when it stopped setting up.
            ConnectPhase::Failed(reason) => TransportStatus::Closed(reason),
            _ if self.worker_stopped => {
                TransportStatus::Closed("collaboration worker stopped".into())
            }
            _ if !self.state.is_healthy() => {
                TransportStatus::Closed("bounded bridge overloaded or disconnected".into())
            }
            ConnectPhase::Connecting => TransportStatus::Connecting,
            ConnectPhase::Connected => TransportStatus::Ready,
        }
    }

    fn submit(&mut self, command: TransportCommand) -> Result<(), TransportError> {
        let command = match command {
            TransportCommand::Primary(CollabRequest::Hello {
                app_id,
                cluster_id,
                record,
                resource_type,
                handle,
            }) => SdkCommand::Hello(PrimaryHello {
                route: RouteSpec {
                    app_id,
                    cluster_id,
                    document: record,
                },
                resource_type,
                handle,
            }),
            TransportCommand::Primary(request) => SdkCommand::Primary(request),
            TransportCommand::ToRoute(route, request) => SdkCommand::ToRoute(route, request),
            TransportCommand::Join(route, resource_type) => {
                self.state
                    .route_resource_types
                    .lock_recover()
                    .insert(route.channel_id(), resource_type.as_str().to_owned());
                SdkCommand::Join(route, Some(resource_type.as_str().to_owned()))
            }
            TransportCommand::ConfirmPrimaryRoute => {
                let (reply, pending) = mpsc::sync_channel(1);
                self.enqueue(SdkCommand::PrimaryReady(reply))?;
                self.pending_primary = Some(pending);
                return Ok(());
            }
            TransportCommand::InstallDocumentEncryption {
                route,
                group,
                reply,
            } => SdkCommand::InstallEncryption {
                spec: route,
                group,
                reply,
            },
            TransportCommand::PublishActionDirectory { app_id } => {
                SdkCommand::PublishActionDirectory {
                    app_id,
                    requests: self.action_directory_tx.clone(),
                }
            }
        };
        self.enqueue(command)
    }

    fn drain(&mut self, out: &mut Vec<CollabEvent>) {
        self.document_turns.clear();
        self.invocation_owners.clear();
        self.state.begin_poll();
        self.flush_spill();
        // Asked before the events are taken: a stream counts as ended only
        // after the last invocation it handed over is queued, so every one
        // of them is among the events taken below.
        let stopped = self.state.invocation_feeds.lock_recover().stopped();
        while let Ok(mut evt) = self.inbound_rx.try_recv() {
            match evt._turn.take() {
                Some(EventTurn::Invocation(turns, owner)) => {
                    self.document_turns.extend(turns);
                    if let CollabEvent::Invocation { id, .. } = &evt.event {
                        self.invocation_owners.insert(*id, owner);
                    }
                }
                None => {}
            }
            out.push(evt.event);
        }
        self.invocations_stopped |= stopped;
    }

    fn stop_invocations(&mut self) -> Result<(), TransportError> {
        if !self.state.is_healthy() {
            return Err(TransportError::Closed);
        }
        self.state.invocation_feeds.lock_recover().stop();
        // Streams that ended already leave nothing to wait for: the next drain says so.
        self.state.notify_events();
        Ok(())
    }

    fn invocations_stopped(&self) -> bool {
        self.invocations_stopped
    }

    fn resume_invocations(&mut self) -> Result<(), TransportError> {
        if !self.state.is_healthy() {
            return Err(TransportError::Closed);
        }
        {
            let mut feeds = self.state.invocation_feeds.lock_recover();
            if !feeds.stopping {
                // Nothing to take back: the routes' streams were never ended.
                return Ok(());
            }
            feeds.resume();
        }
        self.invocations_stopped = false;
        // The ended streams stay ended: each joined route subscribes again.
        self.enqueue(SdkCommand::ResumeInvocations)
    }

    fn set_document_owner_routes(&mut self, routes: Vec<RouteSpec>, document_generation: u64) {
        self.state.document_reads.set_document_owner_routes(
            routes.iter().map(RouteSpec::channel_id).collect(),
            document_generation,
        );
    }

    fn invocation_owner_current(&mut self, id: u64) -> bool {
        self.invocation_owners
            .remove(&id)
            .is_none_or(|owner| self.state.document_reads.owns(&owner))
    }

    fn finish_event_batch(&mut self) {
        self.document_turns.clear();
        self.invocation_owners.clear();
    }

    fn take_primary_route_result(&mut self) -> Option<Result<RouteSpec, String>> {
        let result = match self.pending_primary.as_ref()?.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.worker_stopped = true;
                None
            }
        };
        self.pending_primary = None;
        result
    }

    fn join_hold(&self) -> Option<super::JoinHold> {
        self.state.join_hold.lock_recover().clone()
    }

    fn wait_primary_route_result(&mut self) -> Option<Result<RouteSpec, String>> {
        // No clock ends this wait. The worker answers once the broker has
        // answered the join, or the join failed; under load that takes what
        // it takes. A worker that stops drops the reply unanswered, which
        // ends the wait at once.
        let result = self.pending_primary.as_ref()?.recv().ok();
        if result.is_none() {
            self.worker_stopped = true;
        }
        self.pending_primary = None;
        result
    }

    fn take_action_directory_requests(&mut self, out: &mut Vec<ActionDirectoryRequest>) {
        while let Ok(request) = self.action_directory_rx.try_recv() {
            out.push(request);
        }
    }

    fn publication_barrier(
        &mut self,
    ) -> Result<DocumentPublicationReceipt, DocumentPublicationError> {
        let (reply, receiver) = mpsc::sync_channel(1);
        if let Err(error) = self.queue_barrier(reply) {
            return Err(self
                .state
                .publication_result()
                .err()
                .unwrap_or(DocumentPublicationError::Failed(format!("{error:?}"))));
        }
        let state = self.state.clone();
        Ok(DocumentPublicationReceipt::new(receiver)
            .with_disconnect_cause(move || state.publication_result().err()))
    }

    fn document_publishable(&self, channel: Option<&str>) -> bool {
        // Withdrawn health withdraws read readiness at once: the route's
        // reader only clears its check when it next wakes, and a route whose
        // transport failed elsewhere (a refused commit) is not publishable.
        self.state.is_healthy()
            && channel.is_some_and(|channel| self.state.document_reads.publishable(channel))
    }

    #[cfg(any(test, feature = "test-support"))]
    fn controlled_document_read_phase_for_test(&self, channel: &str) -> Option<serde_json::Value> {
        let phase = self.state.document_reads.readiness_diagnostic(channel)?;
        Some(serde_json::json!({
            "required": phase.required,
            "staged": phase.staged,
            "applied": phase.applied,
            "join_failure": self.route_join_failure(channel),
        }))
    }

    fn joined_resource_type(&self, channel: &str) -> Option<collab_types::document::ResourceType> {
        self.state
            .route_resource_types
            .lock_recover()
            .get(channel)
            .map(collab_types::document::ResourceType::new)
    }

    fn document_applied(&self, channel: &str) {
        self.state.document_reads.applied(channel);
    }

    fn route_join_failure(&self, channel: &str) -> Option<String> {
        self.state
            .route_join_failures
            .lock_recover()
            .get(channel)
            .cloned()
    }

    fn document_route_joining(&self, channel: &str) -> bool {
        self.state.is_healthy()
            && self.state.document_reads.resolving(channel)
            && self.route_join_failure(channel).is_none()
    }

    fn take_unpublished_route(&self, channel: &str) -> bool {
        self.state.unpublished_routes.lock_recover().remove(channel)
    }

    fn take_action_surface_failed(&mut self) -> bool {
        self.state
            .action_surface_failed
            .swap(false, Ordering::AcqRel)
    }

    fn action_directory_publication_counts(&self) -> Option<(u64, u64)> {
        self.state
            .directory_observation_enabled
            .store(true, Ordering::Release);
        Some((
            self.state.directory_rpc_successes.load(Ordering::Acquire),
            self.state.directory_rpc_failures.load(Ordering::Acquire),
        ))
    }

    fn document_publication_failed(&self) -> bool {
        self.state.publication_result().is_err()
    }

    fn refused_change(&self) -> Option<String> {
        self.state.refused_change()
    }

    fn fail_closed(&self, reason: &'static str) {
        self.state.fail_closed(reason);
    }

    fn committed_document_required(&self, channel: &str) -> bool {
        self.state.document_reads.required(channel)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

type BarrierReply = mpsc::SyncSender<Result<(), DocumentPublicationError>>;

/// Replies owed by one queued publication barrier. Barriers submitted while
/// it waits and nothing else could be admitted join it. Dropping the command
/// unanswered drops the replies, which their receipts report as a failure.
struct BarrierReplies(std::sync::Mutex<Option<Vec<BarrierReply>>>);

impl BarrierReplies {
    fn new(reply: BarrierReply) -> Self {
        Self(std::sync::Mutex::new(Some(vec![reply])))
    }

    /// Wait on this barrier's answer, unless it was already given.
    fn join(&self, reply: BarrierReply) -> Result<(), BarrierReply> {
        match &mut *self.0.lock_recover() {
            Some(replies) => {
                replies.push(reply);
                Ok(())
            }
            None => Err(reply),
        }
    }

    fn answer(&self, result: &Result<(), DocumentPublicationError>) {
        let replies = self.0.lock_recover().take();
        for reply in replies.into_iter().flatten() {
            let _ = reply.send(result.clone());
        }
    }
}

enum SdkCommand {
    /// One private service request to the session on `route`, the app's own
    /// route. A window asks as soon as it is built, which the live launch
    /// does while the route is still joining: the `Hello` naming the route
    /// was queued before it, so the loop has joined it by the time it
    /// serves the request.
    BrowserServiceSession {
        route: RouteSpec,
        command: runtime_collab::BrowserServiceSessionCommand,
        wake: Option<crate::WakeHandle>,
        reply: mpsc::SyncSender<Result<runtime_collab::BrowserServiceSessionReply, String>>,
    },
    /// Announce the primary route.
    Hello(PrimaryHello),
    Primary(CollabRequest),
    /// Join a route, naming the resource kind of its record when known.
    Join(RouteSpec, Option<String>),
    ToRoute(RouteSpec, CollabRequest),
    PrimaryReady(mpsc::SyncSender<Result<RouteSpec, String>>),
    /// Answered once every document mutation queued before it has been
    /// handed to the broker, with the first one that was not.
    PublicationBarrier(Arc<BarrierReplies>),
    InstallEncryption {
        spec: RouteSpec,
        group: Box<key_group::KeyGroup>,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
    PublishActionDirectory {
        app_id: String,
        requests: mpsc::SyncSender<ActionDirectoryRequest>,
    },
    DisplayControl {
        origin: runtime_collab::settings::DisplayOrigin,
        command: Vec<u8>,
        reply: mpsc::SyncSender<Result<Vec<u8>, String>>,
    },
    /// One command to the workspace's one store, on `route` (the app's own route in the
    /// workspace), which it joins first when it has not.
    Resources {
        route: RouteSpec,
        command: Vec<u8>,
        reply: mpsc::SyncSender<Result<Vec<u8>, String>>,
    },
    /// Read, watch or change one of the session's published resources.
    Published(PublishedCommand),
    /// Send the app's unsent settings writes over the primary route.
    FlushSettings,
    /// Send the app's live activity over the primary route.
    FlushLiveActivity,
    /// Subscribe each joined route's invocation stream again, after the
    /// owner called off the close that asked for no more.
    ResumeInvocations,
    /// Report the channel-key schedule once the key round in flight settles.
    #[cfg(test)]
    KeyScheduleProbe(mpsc::SyncSender<KeyScheduleSeen>),
}

struct PrimaryHello {
    route: RouteSpec,
    resource_type: Option<String>,
    handle: Option<String>,
}

impl SdkCommand {
    /// Automerge bytes of a document mutation command, if this is one.
    fn document_len(&self) -> Option<usize> {
        match self {
            Self::Primary(CollabRequest::Document { mutation, .. })
            | Self::ToRoute(_, CollabRequest::Document { mutation, .. }) => {
                Some(mutation.data().len())
            }
            // Content a record references travels like its documents: its
            // own budget, retried when full, never closing the connection.
            Self::Primary(CollabRequest::OfferContent { bytes, .. })
            | Self::ToRoute(_, CollabRequest::OfferContent { bytes, .. }) => Some(bytes.len()),
            _ => None,
        }
    }

    /// Release spare capacity so the retained budget charges only the bytes
    /// that will actually be sent.
    fn shrink_document(&mut self) {
        if let Self::Primary(CollabRequest::Document { mutation, .. })
        | Self::ToRoute(_, CollabRequest::Document { mutation, .. }) = self
        {
            match mutation {
                DocumentMutation::Snapshot(data) | DocumentMutation::Incremental(data) => {
                    data.shrink_to_fit();
                }
            }
        }
    }
}

/// Content-free names share the meter's exhaustive, platform-aware match.
fn event_kind(event: &CollabEvent) -> &'static str {
    event_diagnostics(event).0
}

fn event_bytes(event: &CollabEvent) -> Option<usize> {
    event_diagnostics(event).1
}

/// Shared failure latch. The UI reads it through `is_connected()` even when
/// overload is detected by a subscription task on the shovel thread.
#[derive(Clone)]
pub(crate) struct BridgeState {
    connection_snapshots: Arc<
        std::sync::Mutex<
            std::collections::HashMap<String, runtime_collab::connection::ConnectionSnapshot>,
        >,
    >,
    document_reads: route_reads::Reads,
    /// Why each route whose last join failed failed, by route key: a route
    /// that never joined says so instead of staying unready without a word.
    route_join_failures: Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    /// The record routes whose queued changes were let go since their owner
    /// last asked ([`CollabTransport::take_unpublished_route`]).
    unpublished_routes: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    /// The kind each joined route's document holds, by route key: a change
    /// that arrives on a route awaiting its first join re-joins it naming the
    /// kind the owner opened the document with.
    route_resource_types: Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    healthy: Arc<AtomicBool>,
    publication_failure: Arc<std::sync::Mutex<Option<DocumentPublicationError>>>,
    /// Per record route, the last change the peer answered but would not
    /// accept, when nothing later has gone through on that route. It is not
    /// a publication failure: the bridge stays up and later changes and
    /// publications go on, so the owner is told which change to reconcile
    /// and never mistakes it for a lost connection (see
    /// [`Self::note_refused_change`]). Another record's change going through
    /// says nothing about this one.
    last_refused_change: Arc<std::sync::Mutex<std::collections::BTreeMap<String, String>>>,
    /// The broker refused or failed an action-surface publication; the owner
    /// takes this and republishes.
    action_surface_failed: Arc<AtomicBool>,
    directory_rpc_successes: Arc<AtomicU64>,
    directory_rpc_failures: Arc<AtomicU64>,
    directory_observation_enabled: Arc<AtomicBool>,
    command_bytes: ByteBudget,
    event_bytes: ByteBudget,
    document_command_bytes: ByteBudget,
    document_event_bytes: ByteBudget,
    owner_wake: crate::wake::WakeHandle,
    wake_pending: Arc<AtomicBool>,
    /// How far the shovel has got establishing the session. Written by the
    /// shovel, read by the owner through [`CollabTransport::status`].
    connect: Arc<std::sync::Mutex<ConnectPhase>>,
    /// What the broker says holds up the pending primary join, while it is
    /// pending. Written by the shovel, read by the owner through
    /// [`CollabTransport::join_hold`].
    join_hold: Arc<std::sync::Mutex<Option<super::JoinHold>>>,
    /// The invocation streams of this connection's routes, and whether the
    /// owner asked for no more invocations.
    invocation_feeds: Arc<std::sync::Mutex<InvocationFeeds>>,
    /// How often a queued document mutation found its route not yet
    /// publishable and waited again.
    #[cfg(test)]
    publication_hold_waits: Arc<std::sync::atomic::AtomicUsize>,
    /// The shovel thread's tid, which a test holds the connection idle
    /// against and counts its wakes on; -1 before the thread starts.
    #[cfg(all(test, unix))]
    shovel_tid: Arc<std::sync::atomic::AtomicI32>,
}

/// Progress of the shovel's connection setup.
#[derive(Clone, Debug)]
enum ConnectPhase {
    /// Loading the join identity and reaching the broker.
    Connecting,
    /// The broker client is up; commands are being served.
    Connected,
    /// Setup failed; the shovel has exited.
    Failed(String),
}

/// Lock-free aggregate reservation for heap payload retained by one queue.
/// A reservation moves with its queued value and releases automatically when
/// the receiver consumes or drops that value, waking anyone waiting for room.
#[derive(Clone)]
struct ByteBudget(
    Arc<AtomicUsize>,
    Arc<tokio::sync::Notify>,
    Option<BudgetWake>,
);

/// Wakes the owner once outbound room frees after one of its sends was
/// refused as busy. The owner has no timer of its own for that retry, so
/// without this a refused edit would wait for unrelated input.
#[derive(Clone)]
struct BudgetWake {
    wanted: Arc<AtomicBool>,
    owner: crate::wake::WakeHandle,
}

struct ByteReservation {
    budget: ByteBudget,
    bytes: usize,
}

impl ByteBudget {
    fn new() -> Self {
        Self(
            Arc::new(AtomicUsize::new(0)),
            Arc::new(tokio::sync::Notify::new()),
            None,
        )
    }

    fn with_budget_wake(workspace: BudgetWake) -> Self {
        Self(
            Arc::new(AtomicUsize::new(0)),
            Arc::new(tokio::sync::Notify::new()),
            Some(workspace),
        )
    }

    /// Ask for an owner wake at the next release of any reservation sharing
    /// this budget's latch. Arm before re-checking for workspace, so a release
    /// racing the refusal is never missed.
    fn arm_budget_wake(&self) {
        if let Some(workspace) = &self.2 {
            workspace.wanted.store(true, Ordering::Release);
        }
    }

    fn reserve(&self, bytes: usize, limit: usize) -> Option<ByteReservation> {
        self.reserve_with(bytes, limit, false)
    }

    /// A reservation of nothing, for a command that rides a held queue slot.
    fn empty_reservation(&self) -> ByteReservation {
        ByteReservation {
            budget: self.clone(),
            bytes: 0,
        }
    }

    /// Like [`Self::reserve`], but an otherwise empty budget admits one item
    /// larger than `limit`. Retained memory stays bounded by
    /// `max(limit, largest single item)`, and a lone large item can always
    /// make progress instead of waiting for space that can never appear.
    fn reserve_sole(&self, bytes: usize, limit: usize) -> Option<ByteReservation> {
        self.reserve_with(bytes, limit, true)
    }

    fn reserve_with(&self, bytes: usize, limit: usize, sole: bool) -> Option<ByteReservation> {
        let mut used = self.0.load(Ordering::Acquire);
        loop {
            let next = used.checked_add(bytes)?;
            if next > limit && !(sole && used == 0) {
                return None;
            }
            match self
                .0
                .compare_exchange_weak(used, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => {
                    return Some(ByteReservation {
                        budget: self.clone(),
                        bytes,
                    });
                }
                Err(observed) => used = observed,
            }
        }
    }
}

impl Drop for ByteReservation {
    fn drop(&mut self) {
        self.budget.0.fetch_sub(self.bytes, Ordering::AcqRel);
        self.budget.1.notify_waiters();
        if let Some(workspace) = &self.budget.2
            && workspace.wanted.swap(false, Ordering::AcqRel)
        {
            workspace.owner.notify_events();
        }
    }
}

struct QueuedSdkCommand {
    command: SdkCommand,
    _reservation: ByteReservation,
}

enum EventTurn {
    /// An accepted invocation: its native document turns, which transfer to
    /// the owner until its dispatch batch ends, and the document owner it
    /// arrived for.
    Invocation(
        Vec<tokio::sync::OwnedSemaphorePermit>,
        route_reads::DeliveryOwner,
    ),
}

struct QueuedCollabEvent {
    event: CollabEvent,
    _reservation: ByteReservation,
    /// Snapshot turns release on dequeue. Native document turns transfer to
    /// the owner until its dispatch batch ends.
    _turn: Option<EventTurn>,
}

impl BridgeState {
    pub(crate) fn new() -> Self {
        let owner_wake = crate::wake::WakeHandle::new();
        // Both outbound budgets share one latch: a refused document send is
        // queued behind commands of either kind.
        let outbound_wake = BudgetWake {
            wanted: Arc::new(AtomicBool::new(false)),
            owner: owner_wake.clone(),
        };
        Self {
            connection_snapshots: Arc::default(),
            document_reads: route_reads::Reads::default(),
            route_join_failures: Arc::default(),
            unpublished_routes: Arc::default(),
            route_resource_types: Arc::default(),
            healthy: Arc::new(AtomicBool::new(true)),
            publication_failure: Arc::new(std::sync::Mutex::new(None)),
            last_refused_change: Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new())),
            action_surface_failed: Arc::new(AtomicBool::new(false)),
            directory_rpc_successes: Arc::new(AtomicU64::new(0)),
            directory_rpc_failures: Arc::new(AtomicU64::new(0)),
            directory_observation_enabled: Arc::new(AtomicBool::new(false)),
            command_bytes: ByteBudget::with_budget_wake(outbound_wake.clone()),
            event_bytes: ByteBudget::new(),
            document_command_bytes: ByteBudget::with_budget_wake(outbound_wake),
            document_event_bytes: ByteBudget::new(),
            owner_wake,
            wake_pending: Arc::new(AtomicBool::new(false)),
            connect: Arc::new(std::sync::Mutex::new(ConnectPhase::Connecting)),
            join_hold: Arc::default(),
            invocation_feeds: Arc::default(),
            #[cfg(test)]
            publication_hold_waits: Arc::default(),
            #[cfg(all(test, unix))]
            shovel_tid: Arc::new(std::sync::atomic::AtomicI32::new(-1)),
        }
    }

    /// The tid of the thread serving this connection's broker, once it runs.
    #[cfg(all(test, unix))]
    fn shovel_tid(&self) -> Option<i32> {
        let tid = self.shovel_tid.load(Ordering::Acquire);
        (tid > 0).then_some(tid)
    }

    fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }

    fn connect_phase(&self) -> ConnectPhase {
        self.connect.lock_recover().clone()
    }

    /// Record what holds up the pending primary join, waking the owner when
    /// it changed.
    fn set_join_hold(&self, hold: Option<super::JoinHold>) {
        let changed = {
            let mut current = self.join_hold.lock_recover();
            let changed = *current != hold;
            *current = hold;
            changed
        };
        if changed {
            self.notify_events();
        }
    }

    /// Record setup progress and wake the owner to observe it.
    fn set_connect_phase(&self, phase: ConnectPhase) {
        *self.connect.lock_recover() = phase;
        self.notify_events();
    }

    fn notify_events(&self) {
        if !self.wake_pending.swap(true, Ordering::AcqRel) {
            self.owner_wake.notify_events();
        }
    }

    fn begin_poll(&self) {
        // Reset BEFORE draining: a publication racing the drain either lands
        // in this batch or schedules another wake. Clearing after draining
        // could swallow a notification for an event we did not consume.
        self.wake_pending.store(false, Ordering::Release);
    }

    /// The outcome of everything published so far: a terminal failure, else
    /// the change the peer answered but would not accept, if nothing later
    /// has gone through. A refusal answers for the run of changes it covers
    /// and survives being read; it is withdrawn by the next change that goes
    /// through ([`Self::change_sent`]), never by the reading.
    fn publication_result(&self) -> Result<(), DocumentPublicationError> {
        self.publication_failure.lock_recover().clone().map_or_else(
            || match self.refused_change() {
                Some(said) => Err(DocumentPublicationError::Refused(said)),
                None => Ok(()),
            },
            Err,
        )
    }

    /// The record route `key` did not take what was queued for it: that
    /// record alone is unpublished, and its owner hears so and sends it
    /// whole once the route is open. Every other route and the app's own
    /// carry on.
    fn route_unpublished(&self, key: String) {
        tracing::warn!(
            route = key,
            "collab: a record's route was not open for its changes; they go out once it is"
        );
        self.unpublished_routes.lock_recover().insert(key);
        self.notify_events();
    }

    fn record_publication_failure(&self, error: DocumentPublicationError) {
        self.publication_failure.lock_recover().get_or_insert(error);
    }

    fn publication_failed(
        &self,
        context: &'static str,
        error: impl std::fmt::Display,
        disconnect: bool,
    ) -> DocumentPublicationError {
        let failure = DocumentPublicationError::Failed(format!("{context}: {error}"));
        self.record_publication_failure(failure.clone());
        if disconnect {
            self.fail_closed(context);
        }
        failure
    }

    /// The peer answered one change with a definite refusal: it will not take
    /// this change. The transport carried the answer, so the bridge stays
    /// open and later changes and publications go through. Only that change
    /// is not accepted, and the owner is told so it can reconcile its local
    /// copy instead of waiting for a reconnect that would change nothing.
    fn note_refused_change(
        &self,
        route: &RouteSpec,
        context: &'static str,
        error: impl std::fmt::Display,
    ) {
        let refusal = DocumentPublicationError::Refused(format!("{context}: {error}"));
        let said = refusal.to_string();
        tracing::warn!(
            direction = context,
            %error,
            "collab: the broker refused one document change; this bridge stays open"
        );
        self.last_refused_change
            .lock_recover()
            .insert(route.channel_id(), said);
        self.notify_events();
    }

    /// A change the peer refused while nothing later has been sent on its
    /// route, if any.
    fn refused_change(&self) -> Option<String> {
        self.last_refused_change
            .lock_recover()
            .values()
            .next()
            .cloned()
    }

    /// A change of `route` went through: nothing of it is waiting to be
    /// reconciled any more.
    fn change_sent(&self, route: &RouteSpec) {
        let cleared = self
            .last_refused_change
            .lock_recover()
            .remove(&route.channel_id())
            .is_some();
        if cleared {
            self.notify_events();
        }
    }

    fn fail_closed(&self, direction: &'static str) {
        self.fail_closed_with_rpc_error(direction, None);
    }

    /// The app stopped reading its events (it closed, or its manager was
    /// dropped): collaboration ends as for [`Self::fail_closed`], logged as
    /// the ordinary end it is rather than an overload.
    fn receiver_gone(&self, direction: &'static str) {
        if self.close(direction) {
            tracing::debug!(direction, "collab: the app stopped reading its events");
            self.notify_events();
        }
    }

    /// Withdraw health and fail every waiting publication; whether this
    /// call is the one that ended a healthy bridge.
    fn close(&self, direction: &'static str) -> bool {
        // Latch before withdrawing health or dropping any queued receipt sender.
        self.record_publication_failure(DocumentPublicationError::Failed(direction.into()));
        self.document_reads.close();
        let was_healthy = self.healthy.swap(false, Ordering::AcqRel);
        // Re-notify after health publication: a construction waiter may have
        // consumed the readiness withdrawal while health was still closing.
        self.document_reads.progressed();
        was_healthy
    }

    fn fail_closed_with_rpc_error(
        &self,
        direction: &'static str,
        rejected: Option<(u64, &runtime_portal::NotAvailable)>,
    ) {
        let first = self.close(direction);
        if let Some((invocation_id, error)) = rejected {
            let (rpc_kind, rpc_error, rpc_error_truncated) = bounded_rpc_diagnostic(error);
            tracing::error!(
                direction,
                invocation_id,
                rpc_kind,
                rpc_error,
                rpc_error_truncated,
                "collab: collaboration stopped: {direction}"
            );
        } else {
            tracing::error!(direction, "collab: collaboration stopped: {direction}");
        }
        // A derailed worker has no reader left for the answer: publish it.
        if !first {
            self.notify_events();
        }
    }
}

/// Note that the shovel found nothing left waiting on it while the bridge
/// still claimed to be up. That only happens after walking away from a
/// command it left undelivered, which the owner must not keep believing;
/// every other path into this state already closed the bridge.
fn stranded_break(state: &BridgeState) {
    if state.is_healthy() {
        tracing::error!(
            "collab: the bridge stopped serving while still connected; disabling collaboration"
        );
        state.fail_closed("collaboration worker stopped serving");
    }
}

/// Whether `error` is the peer's definite answer about the request itself:
/// it read the request and would not take it. A lost, cancelled or overloaded
/// call is not an answer — its outcome is unknown, and only that may end
/// collaboration — and neither is a transport failure.
fn refused_by_peer(error: &runtime_portal::NotAvailable) -> bool {
    matches!(error, runtime_portal::NotAvailable::Refused(_))
}

/// Keep the rejected RPC's cause, never its request/update payload. A peer's
/// diagnostic is untrusted text: bound its allocation and remove control
/// characters before placing it in the ordinary session log.
fn bounded_rpc_diagnostic(error: &runtime_portal::NotAvailable) -> (&'static str, String, bool) {
    match error {
        runtime_portal::NotAvailable::Refused(reason) => {
            let mut chars = reason.chars();
            let detail: String = chars
                .by_ref()
                .take(512)
                .map(|ch| if ch.is_control() { ' ' } else { ch })
                .collect();
            ("refused", detail, chars.next().is_some())
        }
        runtime_portal::NotAvailable::ServiceFdMissing => {
            ("service_fd_missing", String::new(), false)
        }
        runtime_portal::NotAvailable::ConnectionFailed(error) => {
            ("connection_failed", format!("{:?}", error.kind()), false)
        }
        runtime_portal::NotAvailable::ProtocolMismatch { expected, got } => (
            "protocol_mismatch",
            format!("expected {expected}, got {got}"),
            false,
        ),
    }
}

/// Non-blocking UI enqueue. Presence may be dropped when the finite queue is
/// full; a durable command that does not fit is refused as busy, and the
/// owning transport parks it until room frees. Overload never disables the
/// bridge.
fn enqueue_sdk_command(
    tx: &tokio_mpsc::Sender<QueuedSdkCommand>,
    command: SdkCommand,
    state: &BridgeState,
) -> bool {
    try_enqueue_sdk_command(tx, command, state).is_ok()
}

/// Why a command was not queued, with the command itself when it is durable
/// and may be retried.
struct Refused {
    error: TransportError,
    command: Option<SdkCommand>,
}

impl Refused {
    fn error(error: TransportError) -> Self {
        Self {
            error,
            command: None,
        }
    }
}

fn try_enqueue_sdk_command(
    tx: &tokio_mpsc::Sender<QueuedSdkCommand>,
    command: SdkCommand,
    state: &BridgeState,
) -> Result<(), TransportError> {
    admit_sdk_command(tx, command, state).map_err(|refused| refused.error)
}

/// Enqueue with an explicit outcome. Document mutations are checked against
/// the transport limit here, before anything is queued, and use their own
/// budget: a full budget is [`TransportError::Busy`] (retry later) and an
/// over-limit change is [`TransportError::TooLarge`]. Other durable commands
/// are also `Busy` when the queue is full, and come back to the caller to
/// retry. Only a queue whose receiver is gone closes the bridge.
fn admit_sdk_command(
    tx: &tokio_mpsc::Sender<QueuedSdkCommand>,
    mut command: SdkCommand,
    state: &BridgeState,
) -> Result<(), Refused> {
    if !state.is_healthy() {
        return Err(Refused::error(TransportError::Closed));
    }
    if let Some(len) = command.document_len() {
        if let Err(collab_types::DocumentMutationEncodeError::TooLarge { actual, max }) =
            collab_types::document_transfer::check_transfer_len(len)
        {
            tracing::error!(
                bytes = actual,
                limit = max,
                "collab: document change exceeds the transfer limit; not sent"
            );
            return Err(Refused::error(TransportError::TooLarge { actual, max }));
        }
        command.shrink_document();
        let bytes = command_bytes(&command).unwrap_or(usize::MAX);
        let budget = &state.document_command_bytes;
        let Some(reservation) = budget
            .reserve_sole(bytes, SDK_DOCUMENT_COMMAND_BYTES)
            .or_else(|| {
                budget.arm_budget_wake();
                budget.reserve_sole(bytes, SDK_DOCUMENT_COMMAND_BYTES)
            })
        else {
            tracing::debug!(
                bytes = len,
                "collab: document budget full; change will be retried"
            );
            return Err(Refused::error(TransportError::Busy));
        };
        return match tx.try_send(QueuedSdkCommand {
            command,
            _reservation: reservation,
        }) {
            Ok(()) => Ok(()),
            Err(tokio_mpsc::error::TrySendError::Full(refused)) => {
                // Release the refused reservation before arming, or its own
                // drop would spend the wake on a retry that finds the queue
                // still full.
                drop(refused);
                budget.arm_budget_wake();
                if tx.capacity() > 0 {
                    state.owner_wake.notify_events();
                }
                Err(Refused::error(TransportError::Busy))
            }
            Err(tokio_mpsc::error::TrySendError::Closed(_)) => {
                state.fail_closed("outbound command queue");
                Err(Refused::error(TransportError::Closed))
            }
        };
    }
    let bytes = command_bytes(&command).unwrap_or(usize::MAX);
    if bytes > SDK_COMMAND_QUEUE_BYTES {
        // It can never fit, however long it waits: refuse this command to its
        // sender, and leave the bridge, which did nothing wrong, up.
        tracing::error!(
            bytes,
            limit = SDK_COMMAND_QUEUE_BYTES,
            "collab: command exceeds the outbound budget; not sent"
        );
        return Err(Refused::error(TransportError::TooLarge {
            actual: bytes,
            max: SDK_COMMAND_QUEUE_BYTES,
        }));
    }
    let Some(reservation) = state.command_bytes.reserve(bytes, SDK_COMMAND_QUEUE_BYTES) else {
        return Err(Refused {
            error: TransportError::Busy,
            command: Some(command),
        });
    };
    match tx.try_send(QueuedSdkCommand {
        command,
        _reservation: reservation,
    }) {
        Ok(()) => Ok(()),
        Err(tokio_mpsc::error::TrySendError::Full(refused)) => {
            let QueuedSdkCommand {
                command,
                _reservation,
            } = refused;
            drop(_reservation);
            Err(Refused {
                error: TransportError::Busy,
                command: Some(command),
            })
        }
        Err(tokio_mpsc::error::TrySendError::Closed(_)) => {
            state.fail_closed("outbound command queue");
            Err(Refused::error(TransportError::Closed))
        }
    }
}

/// How the shovel thread reaches the broker. `Env` is production: the
/// launcher passed `TILO_SVC_COLLAB_FD`. `Fd` is an already-connected typed
/// endpoint, used by tests and headless diagnostics without environment races.
enum SdkConnectSource {
    Env,
    Fd(RawFd),
    /// A connected pipe the window was handed.
    #[cfg(windows)]
    Pipe(std::os::windows::io::OwnedHandle),
}

impl SdkConnectSource {
    fn build_client(
        self,
    ) -> Result<
        (runtime_collab::CollabClient, runtime_collab::ConnectionEnd),
        runtime_portal::NotAvailable,
    > {
        match self {
            SdkConnectSource::Env => runtime_collab::try_connect_until_closed(),
            #[cfg(windows)]
            SdkConnectSource::Pipe(pipe) => runtime_collab::CollabClient::from_connected_pipe(pipe),
            SdkConnectSource::Fd(fd) => {
                #[cfg(unix)]
                {
                    // SAFETY: the source owns `fd`, a connected Unix socket, and
                    // hands it over here exactly once.
                    let fd = unsafe {
                        <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd)
                    };
                    runtime_collab::CollabClient::from_connected_fd(fd)
                }
                #[cfg(not(unix))]
                {
                    // A platform without Unix-domain sockets never hands one down.
                    let _ = fd;
                    Err(runtime_portal::NotAvailable::ConnectionFailed(
                        std::io::Error::new(
                            std::io::ErrorKind::Unsupported,
                            "a collaboration service descriptor is a Unix-domain socket, which \
                             this platform does not have",
                        ),
                    ))
                }
            }
        }
    }
}

/// The member kind of a headless service that holds no document of its
/// own ([`CollaborationManager::for_service`]). It stays on this side: the
/// broker admits the service as the person whose launch it is.
const SERVICE_MEMBER: &str = "service";

struct SdkJoinIdentity {
    /// What this side holds the connection as: a `person`'s app, the
    /// workspace agent its launch named, or a headless service. The host
    /// decides who the connection acts for from its launch alone.
    member_kind: &'static str,
    /// Retained on the shovel thread so the identity service is asked off the
    /// UI thread for the channel keys the record's content is sealed under.
    signer: SdkDocumentSigner,
}

/// Where an endpoint with no identity service asks for its routes' channel
/// keys, as an identity service answers them: the record's workspace, its app,
/// the record, and the key generation the route holds.
pub type EndpointChannelKeys = std::sync::Arc<
    dyn Fn(
            &str,
            &str,
            &str,
            u64,
        )
            -> Result<tilo_identity_client::wire::ChannelKeysReply, runtime_portal::NotAvailable>
        + Send
        + Sync,
>;

// One signing boundary for inherited Unix services and supplied host services.
// This trait is private: platform bootstrap supplies the concrete broker client,
// never a caller-defined signer that could bypass that client's service policy.
#[cfg_attr(
    not(unix),
    allow(
        dead_code,
        reason = "certified inherited identities are supplied by Unix launch services"
    )
)]
trait SdkCertifiedIdentity: Send + Sync {
    fn group_keys(
        &self,
        workspace_id: &str,
        app_id: &str,
        document_id: &str,
        known_generation: u64,
    ) -> Result<tilo_identity_client::wire::ChannelKeysReply, runtime_portal::NotAvailable>;
}

impl SdkCertifiedIdentity for std::sync::Arc<tilo_identity_client::BrokerSigningIdentity> {
    fn group_keys(
        &self,
        workspace_id: &str,
        app_id: &str,
        document_id: &str,
        known_generation: u64,
    ) -> Result<tilo_identity_client::wire::ChannelKeysReply, runtime_portal::NotAvailable> {
        tilo_identity_client::BrokerSigningIdentity::group_keys(
            self.as_ref(),
            workspace_id,
            app_id,
            document_id,
            known_generation,
        )
    }
}

#[cfg_attr(
    not(unix),
    allow(
        dead_code,
        reason = "certified inherited identities are supplied by Unix launch services"
    )
)]
enum SdkDocumentSigner {
    /// Shared so the identity service can be asked off the shovel thread.
    Certified(std::sync::Arc<dyn SdkCertifiedIdentity>),
    /// Explicit-FD harnesses have no launcher identity service. With channel keys to ask, their
    /// routes seal content as a certified one's do.
    Harness(Option<EndpointChannelKeys>),
}

/// Identity state after the shovel thread has entered its `LocalSet`. The host
/// signer may be !Send because it is constructed there and never crosses the
/// thread boundary; inherited Unix and harness identities remain Send.
struct LocalSdkJoinIdentity {
    member_kind: &'static str,
    signer: LocalSdkDocumentSigner,
}

enum LocalSdkDocumentSigner {
    Inherited(SdkDocumentSigner),
}

impl From<SdkJoinIdentity> for LocalSdkJoinIdentity {
    fn from(identity: SdkJoinIdentity) -> Self {
        Self {
            member_kind: identity.member_kind,
            signer: LocalSdkDocumentSigner::Inherited(identity.signer),
        }
    }
}

const fn harness_document_signer() -> SdkDocumentSigner {
    SdkDocumentSigner::Harness(None)
}

#[cfg(unix)]
fn sdk_join_identity(_cluster_id: Uuid) -> Result<SdkJoinIdentity, runtime_portal::NotAvailable> {
    Ok(sdk_join_identity_from(tilo_identity_client::load()?))
}

/// The identity a launched app's connection holds on this side: the identity
/// service that seals its content. The host knows who the app acts for from
/// its launch.
#[cfg_attr(
    not(unix),
    allow(
        dead_code,
        reason = "certified inherited identities are supplied by Unix launch services"
    )
)]
fn sdk_join_identity_from<I: SdkCertifiedIdentity + 'static>(identity: I) -> SdkJoinIdentity {
    SdkJoinIdentity {
        member_kind: "person",
        signer: SdkDocumentSigner::Certified(std::sync::Arc::new(identity)),
    }
}

#[cfg(not(unix))]
fn sdk_join_identity(_cluster_id: Uuid) -> Result<SdkJoinIdentity, runtime_portal::NotAvailable> {
    Err(runtime_portal::NotAvailable::ServiceFdMissing)
}

/// What a native launch that could not connect reports: why the service
/// failed.
#[cfg(feature = "native")]
fn native_launch_refusal(error: &runtime_portal::NotAvailable) -> crate::NativeLaunchError {
    crate::NativeLaunchError::Operation(error.to_string())
}

#[cfg(all(test, unix))]
#[path = "background_join_tests.rs"]
mod background_join_tests;

/// Primary-route barrier shared by the blocking constructors and
/// [`CollaborationManager::await_primary_route`].
fn await_primary_route_on(
    transport: &mut dyn CollabTransport,
    primary_route: &mut PrimaryRouteState,
) -> Result<(), runtime_portal::NotAvailable> {
    primary_route.accepted = None;
    if transport
        .submit(TransportCommand::ConfirmPrimaryRoute)
        .is_err()
    {
        return Err(runtime_portal::NotAvailable::ConnectionFailed(
            std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "collaboration setup thread is unavailable or overloaded",
            ),
        ));
    }
    let answer = transport.wait_primary_route_result();
    primary_route_outcome(transport, primary_route, answer)
}

/// What the worker's `answer` to the latest primary `Hello` means for the
/// route: joined, refused with the broker's reason, or never answered
/// (`None`) because the connection ended first.
fn primary_route_outcome(
    transport: &dyn CollabTransport,
    primary_route: &mut PrimaryRouteState,
    answer: Option<Result<RouteSpec, String>>,
) -> Result<(), runtime_portal::NotAvailable> {
    match answer {
        // The broker answered the join, or the join failed: either way with
        // the broker's own reason.
        Some(result) => primary_route.accept(result).map_err(|error| {
            runtime_portal::NotAvailable::ConnectionFailed(std::io::Error::new(
                std::io::ErrorKind::ConnectionRefused,
                error,
            ))
        }),
        None => Err(runtime_portal::NotAvailable::ConnectionFailed(
            std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                match transport.status() {
                    // The worker stopped before it answered: why it stopped.
                    TransportStatus::Closed(reason) => {
                        format!(
                            "collaboration setup ended before the primary route joined: {reason}"
                        )
                    }
                    // A transport that answers only when polled cannot be
                    // waited on.
                    _ => "collaboration transport cannot wait for its primary route".into(),
                },
            ),
        )),
    }
}

/// A connected broker transport and its acknowledged primary route.
struct ConnectedBroker {
    transport: BrokerTransport,
    primary_route: PrimaryRouteState,
}

/// The broker side of [`CollaborationManager::native_joining_fixture_for_test`].
#[cfg(any(test, feature = "test-support"))]
#[cfg(unix)]
pub struct JoiningProbe {
    answer: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    workspace: tokio::sync::watch::Sender<Result<runtime_collab::WorkspaceStatus, String>>,
    sent: Box<dyn Fn() -> usize>,
}
#[cfg(any(test, feature = "test-support"))]
#[cfg(unix)]
impl JoiningProbe {
    /// The broker answers the primary join it held.
    pub fn answer(&self) {
        if let Some(answer) = self.answer.lock_recover().take() {
            let _ = answer.send(());
        }
    }
    /// The broker fails the primary join it held, with
    /// [`Self::REFUSAL`] as its reason.
    pub fn refuse(&self) {
        drop(self.answer.lock_recover().take());
    }
    /// The reason [`Self::refuse`] gives.
    pub const REFUSAL: &'static str = "fixture join hold dropped";
    /// The broker reports the workspace as `status` from now on.
    pub fn set_workspace_status(&self, status: runtime_collab::WorkspaceStatus) {
        let _ = self.workspace.send(Ok(status));
    }
    /// The broker cannot be asked how the workspace stands, and why.
    pub fn workspace_unreachable(&self, reason: &str) {
        let _ = self.workspace.send(Err(reason.to_owned()));
    }
    /// How many document changes reached the broker.
    pub fn changes_sent(&self) -> usize {
        (self.sent)()
    }
}

#[cfg(any(test, feature = "test-support"))]
#[cfg(unix)]
pub struct NativeRefreshProbe {
    replace_history: Box<dyn Fn(Vec<u8>)>,
    committed_read_count: Box<dyn Fn() -> usize>,
}
#[cfg(any(test, feature = "test-support"))]
#[cfg(unix)]
impl NativeRefreshProbe {
    pub fn committed_read_count(&self) -> usize {
        (self.committed_read_count)()
    }
    pub fn replace_history(&self, history: Vec<u8>) {
        (self.replace_history)(history);
    }
}

impl CollaborationManager {
    /// Connect a headless service of `app_id` in `cluster_id` that holds no
    /// document of its own: it publishes actions and answers them. It never
    /// asks the broker for a committed document, which a workspace holds only for
    /// apps that declare resource kinds; asking would fail the connection.
    ///
    /// # Errors
    ///
    /// Returns [`runtime_portal::NotAvailable`] when the launcher did not
    /// hand down a collab service connection.
    pub fn for_service(
        app_id: impl Into<String>,
        cluster_id: Uuid,
    ) -> Result<Self, runtime_portal::NotAvailable> {
        Self::for_route_from(
            SdkConnectSource::Env,
            app_id.into(),
            cluster_id,
            None,
            None,
            None,
            SERVICE_MEMBER,
        )
    }

    /// Explicit typed endpoint for in-process and headless transport
    /// harnesses. Takes ownership of `fd`. It uses an ephemeral signer; a
    /// production broker rejects the uncertified join, so this cannot bypass
    /// workspace admission.
    ///
    /// # Errors
    ///
    /// Returns [`runtime_portal::NotAvailable`] when `fd` does not bootstrap
    /// a working collab service connection.
    pub fn for_route_fd(
        fd: RawFd,
        app_id: impl Into<String>,
        cluster_id: Uuid,
        record: Option<String>,
        handle: Option<String>,
    ) -> Result<Self, runtime_portal::NotAvailable> {
        Self::for_route_from(
            SdkConnectSource::Fd(fd),
            app_id.into(),
            cluster_id,
            record,
            handle,
            None,
            "person",
        )
    }

    pub fn switch_native_resource(
        &mut self,
        checkout: &collab_types::document::DocumentCheckout,
    ) -> Result<(), String> {
        let primary = self
            .primary_route
            .accepted
            .as_ref()
            .ok_or("native primary route unavailable")?
            .route
            .clone();
        let record = checkout.id.route_record();
        if primary.document == record {
            return Ok(());
        }
        if !self.send(CollabRequest::Hello {
            app_id: primary.app_id,
            cluster_id: primary.cluster_id,
            record,
            resource_type: Some(checkout.kind.as_str().to_owned()),
            handle: crate::local_identity::own_name(),
        }) {
            return Err("native route queue unavailable".into());
        }
        self.await_primary_route()
            .map_err(|error| error.to_string())
    }

    /// The window's manager for a native launch, joined: connected to its
    /// route, or disabled where no service was configured. Waits on the
    /// calling thread for the broker's answer, however long it takes. A live
    /// window starts the join with [`Self::join_native`] instead and goes on
    /// while it runs.
    ///
    /// # Errors
    ///
    /// As [`Self::join_native`], and the broker's refusal of the route, or
    /// why the connection ended before it answered.
    #[cfg(feature = "native")]
    pub fn for_native_launch(
        kind: &collab_types::document::ResourceType,
        connection: crate::NativeConnection,
    ) -> Result<Self, crate::NativeLaunchError> {
        Self::join_native(kind, connection)?
            .finish_join()
            .map_err(|error| native_launch_refusal(&error))
    }

    /// The window's manager for a native launch, joining its route in the
    /// background, or disabled where no service was configured. The manager
    /// reports [`super::CollaborationState::Connecting`] until the broker
    /// answers; [`Self::poll`] takes the answer as an event, as it does for
    /// every other app, or [`Self::finish_join`] waits for it. No clock
    /// decides the join: the broker's answer, its refusal or the
    /// connection's end does.
    ///
    /// Call it on the thread, and in the wake scope, of the app the manager
    /// is for: its worker wakes that app at each step of the join.
    ///
    /// # Errors
    ///
    /// [`crate::NativeLaunchError::Operation`] where a configured service is
    /// unavailable or this device's identity cannot be loaded.
    #[cfg(feature = "native")]
    pub fn join_native(
        kind: &collab_types::document::ResourceType,
        connection: crate::NativeConnection,
    ) -> Result<Self, crate::NativeLaunchError> {
        let configured = crate::process::environment()
            .identity
            .collab_service_configured;
        // A window the shell opened in this running process has a
        // connection of its own (`ui::window_link`); the one the launcher
        // handed the process is its first window's.
        let source = match connection {
            crate::NativeConnection::Window(None) => return Ok(Self::disabled()),
            crate::NativeConnection::Handed(handed) => return Self::join_handed(kind, handed),
            #[cfg(not(windows))]
            crate::NativeConnection::Window(Some(connection)) => {
                SdkConnectSource::Fd(runtime_portal::process_link::into_raw(connection))
            }
            #[cfg(windows)]
            crate::NativeConnection::Window(Some(connection)) => {
                SdkConnectSource::Pipe(connection.into_handle())
            }
            crate::NativeConnection::Launch => {
                if runtime_portal::service_fd("collab").is_none() {
                    if configured {
                        return Err(crate::NativeLaunchError::Operation(
                            "configured native collaboration service is unavailable".into(),
                        ));
                    }
                    return Ok(Self::disabled());
                }
                SdkConnectSource::Env
            }
        };
        let (app, workspace) = auto_hello_env();
        if matches!(source, SdkConnectSource::Env) {
            super::channel_settings::install(&app);
        }
        // The window joins as the person this device is, which the session's
        // identity service answers with for the workspace it launched the
        // app into.
        tilo_startup_metrics::startup_mark("collab-connect");
        let identity =
            sdk_join_identity(workspace).map_err(|error| native_launch_refusal(&error))?;
        tilo_startup_metrics::startup_mark("collab-identity-ready");
        Ok(Self::connect_in_background(
            source,
            SdkIdentitySource::Ready(Some(identity)),
            RouteSpec {
                app_id: app,
                cluster_id: workspace,
                document: None,
            },
            Some(kind.as_str().to_owned()),
            crate::local_identity::own_name(),
        ))
    }

    /// [`Self::join_native`] of a window on the connections its own process
    /// made for it ([`crate::HandedConnection`]), joined as an instance a
    /// tilolang host runs is ([`Self::join_instance`]). The identity
    /// connection is kept as long as the process runs: the first window of a
    /// process lives as long as it does.
    #[cfg(feature = "native")]
    fn join_handed(
        kind: &collab_types::document::ResourceType,
        handed: crate::HandedConnection,
    ) -> Result<Self, crate::NativeLaunchError> {
        #[cfg(any(unix, windows))]
        {
            static KEPT: std::sync::Mutex<Vec<runtime_portal::process_link::Descriptor>> =
                std::sync::Mutex::new(Vec::new());
            let crate::HandedConnection {
                collaboration,
                identity,
                app,
                workspace,
            } = handed;
            let route = RouteSpec {
                app_id: app,
                cluster_id: workspace,
                document: None,
            };
            let manager = Self::join_instance(kind, collaboration, &identity, route)?;
            KEPT.lock_recover().push(identity);
            Ok(manager)
        }
        #[cfg(not(any(unix, windows)))]
        {
            drop(handed);
            Err(crate::NativeLaunchError::Operation(
                "this platform hands a window no connection".into(),
            ))
        }
    }

    /// The manager of one app instance a tilolang host runs, joining `route`
    /// in the background on `connection`, as the person whose identity the
    /// identity-service connection `identity` holds.
    ///
    /// The session opened both connections for that app's launch and handed
    /// them to the host (`runtime_portal::process_link`): the broker attests
    /// `connection` against the session's launch record of the instance, never
    /// against what the host says, and refuses a hello for another app or
    /// workspace. Nothing is read from the process's environment, which is the
    /// host's, not the app's. `identity` must outlive the manager.
    #[cfg(all(feature = "native", any(unix, windows)))]
    pub fn join_instance(
        kind: &collab_types::document::ResourceType,
        connection: runtime_portal::process_link::Descriptor,
        identity: &runtime_portal::process_link::Descriptor,
        route: RouteSpec,
    ) -> Result<Self, crate::NativeLaunchError> {
        #[cfg(unix)]
        let signing =
            tilo_identity_client::inherited::connect_service(std::os::fd::AsFd::as_fd(identity));
        // Each instance has an identity connection of its own, which nothing else in the
        // process speaks on.
        #[cfg(windows)]
        let signing = identity
            .stream()
            .and_then(|stream| stream.try_clone())
            .map_err(runtime_portal::NotAvailable::ConnectionFailed)
            .and_then(tilo_identity_client::BrokerSigningIdentity::from_connected_io)
            .map(Arc::new);
        let signing = signing.map_err(|error| native_launch_refusal(&error))?;
        let identity = sdk_join_identity_from(signing);
        #[cfg(unix)]
        let connection = SdkConnectSource::Fd(runtime_portal::process_link::into_raw(connection));
        #[cfg(windows)]
        let connection = SdkConnectSource::Pipe(connection.into_handle());
        Ok(Self::connect_in_background(
            connection,
            SdkIdentitySource::Ready(Some(identity)),
            route,
            Some(kind.as_str().to_owned()),
            // The instance says no name of its own: the member list names its person.
            None,
        ))
    }

    /// This manager, once the primary route it is joining is joined: waits
    /// on the calling thread for the broker's answer, for as long as it
    /// takes, and fails with the broker's reason or the connection's end. A
    /// manager with nothing to join is returned as it is.
    pub fn finish_join(self) -> Result<Self, runtime_portal::NotAvailable> {
        self.finish_join_if(true).unwrap_or_else(Ok)
    }

    /// [`Self::finish_join`]; without `waiting`, the manager back (`Err`) until the broker answers.
    pub fn finish_join_if(
        mut self,
        waiting: bool,
    ) -> Result<Result<Self, runtime_portal::NotAvailable>, Self> {
        if !self.awaiting_primary {
            return Ok(match &self.backend {
                super::Backend::Disabled(reason) if self.sync_expected => {
                    Err(runtime_portal::NotAvailable::ConnectionFailed(
                        std::io::Error::new(std::io::ErrorKind::BrokenPipe, reason.clone()),
                    ))
                }
                _ => Ok(self),
            });
        }
        let super::Backend::Transport(transport) = &mut self.backend else {
            return Ok(Ok(self));
        };
        let answer = if waiting {
            transport.wait_primary_route_result()
        } else {
            match transport.take_primary_route_result() {
                None => return Err(self),
                answer => answer,
            }
        };
        let outcome = primary_route_outcome(transport.as_ref(), &mut self.primary_route, answer);
        if let Err(refused) = outcome {
            return Ok(Err(refused));
        }
        self.awaiting_primary = false;
        tilo_startup_metrics::startup_mark("collab-primary-ready");
        // As for a manager connected before it is handed over: its owner's
        // first pump does the connect-time work on the joined route.
        self.reported_state = None;
        Ok(Ok(self))
    }

    fn for_route_from(
        source: SdkConnectSource,
        app_id: String,
        cluster_id: Uuid,
        record: Option<String>,
        handle: Option<String>,
        endpoint_identity: Option<SdkJoinIdentity>,
        member_kind: &'static str,
    ) -> Result<Self, runtime_portal::NotAvailable> {
        Self::connect_route_from(
            source,
            app_id,
            cluster_id,
            record,
            handle,
            endpoint_identity,
            member_kind,
        )
        .map(Self::from_connected)
    }

    fn from_connected(connected: ConnectedBroker) -> Self {
        let mut manager = Self::with_transport(Box::new(connected.transport));
        manager.primary_route = connected.primary_route;
        // The bootstrap already acknowledged Ready, but the owner has not
        // observed it. Its first pump must still announce the initial action
        // surface and request the document snapshot on the admitted route.
        manager.reported_state = None;
        manager
    }

    /// Start the broker transport, announce the primary route and wait for
    /// the broker's acknowledgement. Returns `Send` parts so a background
    /// bootstrap task can hand them to the owner thread.
    fn connect_route_from(
        source: SdkConnectSource,
        app_id: String,
        cluster_id: Uuid,
        record: Option<String>,
        handle: Option<String>,
        endpoint_identity: Option<SdkJoinIdentity>,
        member_kind: &'static str,
    ) -> Result<ConnectedBroker, runtime_portal::NotAvailable> {
        Self::connect_route_kind(
            source,
            RouteSpec {
                app_id,
                cluster_id,
                document: record,
            },
            None,
            handle,
            endpoint_identity,
            member_kind,
        )
    }

    /// Initial native creation needs the application's actual root resource
    /// kind before the broker can open the default document.
    fn connect_route_kind(
        source: SdkConnectSource,
        route: RouteSpec,
        resource_type: Option<String>,
        handle: Option<String>,
        endpoint_identity: Option<SdkJoinIdentity>,
        member_kind: &'static str,
    ) -> Result<ConnectedBroker, runtime_portal::NotAvailable> {
        let RouteSpec {
            app_id,
            cluster_id,
            document: record,
        } = route;
        // The connect's phases, so a launch's startup file splits it from the
        // rest of the time before `app-prepare`.
        tilo_startup_metrics::startup_mark("collab-connect");
        let mut identity = match endpoint_identity {
            Some(identity) => Some(identity),
            None if matches!(&source, SdkConnectSource::Env) => {
                Some(sdk_join_identity(cluster_id)?)
            }
            None => Some(SdkJoinIdentity {
                member_kind: "person",
                signer: harness_document_signer(),
            }),
        };
        if let Some(identity) = &mut identity {
            identity.member_kind = member_kind;
        }
        tilo_startup_metrics::startup_mark("collab-identity-ready");
        let mut transport = Self::spawn_sdk(source, identity)?;
        tilo_startup_metrics::startup_mark("collab-transport-ready");
        let mut primary_route = PrimaryRouteState::default();
        primary_route.announce(RouteSpec {
            app_id: app_id.clone(),
            cluster_id,
            document: record.clone(),
        });
        let _ = transport.submit(TransportCommand::Primary(CollabRequest::Hello {
            app_id,
            cluster_id,
            record,
            resource_type,
            handle,
        }));
        await_primary_route_on(&mut transport, &mut primary_route)?;
        tilo_startup_metrics::startup_mark("collab-primary-ready");
        Ok(ConnectedBroker {
            transport,
            primary_route,
        })
    }

    /// Wait until the shovel has processed the initial `Hello`, admitted its
    /// primary route (including the initial decision catalogue for an agent).
    /// Without this barrier a caller can publish transient presence immediately after
    /// construction, before the broker knows where to deliver it.
    fn await_primary_route(&mut self) -> Result<(), runtime_portal::NotAvailable> {
        self.primary_route.accepted = None;
        let super::Backend::Transport(transport) = &mut self.backend else {
            return Err(runtime_portal::NotAvailable::ServiceFdMissing);
        };
        await_primary_route_on(transport.as_mut(), &mut self.primary_route)
    }

    /// The manager of a window that now shows `checkout` in place of the record it was built on,
    /// where its route is not that record ([`Self::has_native_committed_primary`]): one for the
    /// new record, on the connection the launcher handed the process. A process the launcher
    /// handed none (one that is its own launcher hands its window a connection it made,
    /// [`crate::NativeConnection::Handed`]) has nothing to start another on, and keeps this one
    /// rather than end the connection its records go over.
    #[must_use]
    pub fn for_reopened(self, checkout: &collab_types::document::DocumentCheckout) -> Self {
        if runtime_portal::service_fd("collab").is_none() {
            return self;
        }
        Self::for_resource(checkout)
    }

    pub(super) fn new_scoped(record: Option<String>, resource_type: Option<String>) -> Self {
        // Without an inherited service there is nothing to reach; say so
        // without starting a worker.
        if runtime_portal::service_fd("collab").is_none() {
            return Self::disabled();
        }
        let (app_id, cluster_id) = auto_hello_env();
        super::channel_settings::install(&app_id);
        Self::connect_in_background(
            SdkConnectSource::Env,
            SdkIdentitySource::Inherited(cluster_id),
            RouteSpec {
                app_id,
                cluster_id,
                document: record,
            },
            resource_type,
            crate::local_identity::own_name(),
        )
    }

    /// Start the broker transport and announce `route` without waiting for
    /// either. The worker loads the join identity, connects and joins; the
    /// manager reports [`super::CollaborationState::Connecting`] until
    /// [`Self::poll`] sees the primary route acknowledged, and the owner is
    /// woken at each step.
    fn connect_in_background(
        source: SdkConnectSource,
        identity: SdkIdentitySource,
        route: RouteSpec,
        resource_type: Option<String>,
        handle: Option<String>,
    ) -> Self {
        let sdk = match Self::start_sdk(source, identity) {
            Ok((sdk, _init)) => sdk,
            Err(error) => {
                // A route was asked for, so this document was meant to sync:
                // failing to reach the service is working offline.
                let mut manager = Self::offline(error.to_string());
                manager.sync_expected = true;
                return manager;
            }
        };
        let mut manager = Self::with_transport(Box::new(sdk));
        let RouteSpec {
            app_id,
            cluster_id,
            document: record,
        } = route;
        manager.send(CollabRequest::Hello {
            app_id,
            cluster_id,
            record,
            resource_type,
            handle,
        });
        manager.confirm_primary_route_in_background();
        manager
    }

    /// Real socket-backed SDK transport for App lifecycle integration tests.
    #[cfg(any(test, feature = "test-support"))]
    #[cfg(unix)]
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a fixture for the toolkit's tests"
    )]
    pub fn connected_for_lifecycle_test() -> Self {
        tests::connected_manager()
    }

    /// The routes an accepted invocation waits to be current on before it
    /// runs, as the owner last set them.
    #[cfg(any(test, feature = "test-support"))]
    #[cfg(unix)]
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a fixture for the toolkit's tests"
    )]
    pub fn invocation_document_routes_for_test(&self) -> Vec<String> {
        let Backend::Transport(transport) = &self.backend else {
            panic!("a broker transport");
        };
        transport
            .as_any()
            .and_then(|any| any.downcast_ref::<BrokerTransport>())
            .expect("a broker transport")
            .state
            .document_reads
            .document_owner_routes("")
    }

    /// Retire the actual socket-backed capture generation, as a rejoin does.
    #[cfg(any(test, feature = "test-support"))]
    #[cfg(unix)]
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a fixture for the toolkit's tests"
    )]
    pub fn retire_document_capture_for_test(&self, route: &RouteSpec) {
        let Backend::Transport(transport) = &self.backend else {
            panic!("a broker transport");
        };
        let transport = transport
            .as_any()
            .and_then(|any| any.downcast_ref::<BrokerTransport>())
            .expect("a broker transport");
        drop(
            transport
                .state
                .document_reads
                .close_for_test(&route.channel_id()),
        );
    }

    /// Block until the broker worker has finished every command submitted so
    /// far, so the next [`Self::poll`] then sees everything those commands
    /// produced. Panics at the hang bound.
    #[cfg(any(test, feature = "test-support"))]
    #[cfg(unix)]
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a fixture for the toolkit's tests"
    )]
    pub fn wait_for_commands_for_test(&self) {
        let Backend::Transport(transport) = &self.backend else {
            panic!("a broker transport");
        };
        let state = &transport
            .as_any()
            .and_then(|any| any.downcast_ref::<BrokerTransport>())
            .expect("a broker transport")
            .state;
        let deadline = tilo_test_env::hang_deadline();
        while state.command_bytes.0.load(Ordering::Acquire) != 0
            || state.document_command_bytes.0.load(Ordering::Acquire) != 0
        {
            assert!(
                crate::time::now() < deadline,
                "broker worker still had commands in flight after {:?}",
                tilo_test_env::hang_bound()
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Real socket-backed SDK transport plus a probe returning every write
    /// of record changes the store took, in order: the changes each carried.
    #[cfg(any(test, feature = "test-support"))]
    #[cfg(unix)]
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a fixture for the toolkit's tests"
    )]
    pub fn capturing_for_test() -> (Self, Box<dyn Fn() -> Vec<Vec<Vec<u8>>>>) {
        tests::capturing_manager()
    }

    /// Like [`Self::connected_for_lifecycle_test`], but still connecting:
    /// returns the manager with the wake scope it reports to and a channel
    /// that receives each of its wakes.
    #[cfg(any(test, feature = "test-support"))]
    #[cfg(unix)]
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a fixture for the toolkit's tests"
    )]
    pub fn connecting_for_lifecycle_test() -> (Self, crate::wake::WakeScope, mpsc::Receiver<()>) {
        tests::connecting_manager()
    }

    /// Test-only: build a manager talking to an SDK broker on the given
    /// already-connected client fd, bypassing env-var lookup so two
    /// tests in one process don't race on `TILO_SVC_COLLAB_FD`. The route is
    /// joined and its record read, as a window's is once its launch settled.
    #[cfg(any(test, feature = "test-support"))]
    #[cfg(unix)]
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a fixture for the toolkit's tests"
    )]
    pub fn from_sdk_fd_for_test(fd: RawFd, app_id: &str, cluster_id: Uuid) -> Self {
        let mut manager = Self::sdk_fd_for_test(fd);
        manager.send(CollabRequest::Hello {
            app_id: app_id.to_owned(),
            cluster_id,
            record: None,
            resource_type: None,
            handle: crate::local_identity::own_name(),
        });
        manager
            .await_primary_route()
            .expect("test collaboration primary route becomes ready");
        tests::wait_primary_read(&manager);
        manager
    }

    /// [`Self::from_sdk_fd_for_test`] before any `Hello`: the fixture names the one route it
    /// means, and a broker that holds that route's first read answers it, not another's.
    #[cfg(any(test, feature = "test-support"))]
    #[cfg(unix)]
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a fixture for the toolkit's tests"
    )]
    pub fn sdk_fd_for_test(fd: RawFd) -> Self {
        Self::with_transport(Box::new(
            Self::spawn_sdk(
                SdkConnectSource::Fd(fd),
                Some(SdkJoinIdentity {
                    member_kind: "person",
                    signer: harness_document_signer(),
                }),
            )
            .expect("spawn_sdk from Fd source must succeed in tests"),
        ))
    }

    /// Stand up the shovel thread + its tokio `current_thread` runtime and
    /// return at once. The shovel loads the join identity and runs
    /// `try_connect` **inside** its `LocalSet`, where every route's state
    /// stays.
    ///
    /// The transport reports [`TransportStatus::Connecting`] until the
    /// shovel is serving commands (or [`TransportStatus::Closed`] if setup
    /// failed); commands submitted meanwhile queue for it, and the process's
    /// published-resource bridge points here from the start so a view built
    /// before the connection lands is watched rather than refused. The
    /// returned receiver carries the same outcome once, for callers that
    /// choose to wait for it.
    fn start_sdk(
        source: SdkConnectSource,
        identity: SdkIdentitySource,
    ) -> Result<(BrokerTransport, mpsc::Receiver<InitStatus>), runtime_portal::NotAvailable> {
        // One slot more than the command budget: it is held back for the
        // next publication barrier (see `BrokerTransport::barrier_slot`).
        let (outbound_tx, outbound_rx) =
            tokio_mpsc::channel::<QueuedSdkCommand>(SDK_COMMAND_QUEUE + 1);
        let (inbound_tx, inbound_rx) = tokio_mpsc::channel::<QueuedCollabEvent>(SDK_EVENT_QUEUE);
        let state = BridgeState::new();
        let inbound = InboundBridge::new(inbound_tx, state.clone());
        let (action_directory_tx, action_directory_rx) =
            mpsc::sync_channel::<ActionDirectoryRequest>(ACTION_DIRECTORY_REQUEST_QUEUE);
        let (init_tx, init_rx) = mpsc::sync_channel::<InitStatus>(1);

        // A thread we can't start is a service we can't reach — map to
        // NotAvailable rather than panicking; an app must open even without collab.
        let spawned = crate::time::now();
        let handle = match thread::Builder::new()
            .name("ui-collab-shovel".into())
            .spawn(move || run_shovel(source, identity, outbound_rx, inbound, init_tx, spawned))
        {
            Ok(handle) => handle,
            Err(e) => return Err(runtime_portal::NotAvailable::ConnectionFailed(e)),
        };

        let transport = BrokerTransport {
            outbound_tx,
            inbound_rx,
            document_turns: Vec::new(),
            invocation_owners: std::collections::BTreeMap::new(),
            state,
            action_directory_rx,
            action_directory_tx,
            pending_primary: None,
            worker_stopped: false,
            invocations_stopped: false,
            spill: std::collections::VecDeque::new(),
            barrier_slot: None,
            queued_barrier: std::sync::Weak::new(),
            _thread: Some(handle),
        };
        transport.register_command_bridge();
        Ok((transport, init_rx))
    }

    /// [`Self::start_sdk`], then wait for the shovel to connect or fail.
    /// Only for the explicit, fallible headless constructors, whose callers
    /// asked for a connected manager or an error.
    fn spawn_sdk(
        source: SdkConnectSource,
        identity: Option<SdkJoinIdentity>,
    ) -> Result<BrokerTransport, runtime_portal::NotAvailable> {
        let (mut transport, init_rx) = Self::start_sdk(source, SdkIdentitySource::Ready(identity))?;

        // No clock ends this wait: loading the join identity is an IPC round
        // trip to the identity service, and connecting one to the broker.
        // Each answers or fails, and a shovel that ends drops its reporter.
        let Ok(status) = init_rx.recv() else {
            tracing::warn!("collab: the connect path ended without reporting");
            return Err(runtime_portal::NotAvailable::ConnectionFailed(
                std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "collab connect ended without reporting",
                ),
            ));
        };

        match status {
            InitStatus::Ready => Ok(transport),
            InitStatus::Failed(e) => {
                // Let the (empty-body) thread exit cleanly.
                if let Some(handle) = transport._thread.take() {
                    let _ = handle.join();
                }
                Err(e)
            }
        }
    }
}

/// A surface app's connection to its session's services: the same
/// connection every app reaches its session through, held by a process that
/// shows a window placed by the session and joins no workspace of its own.
///
/// The session records the launch and names its socket on the app's
/// environment; the app connects that socket itself and writes the handoff
/// naming the launch, so the broker attests the process the way it attests
/// any app's. What it reads through it is what every app reads: the
/// session's published resources ([`SessionResource`]) and the actions on
/// them. Held for the process's life — dropping it ends the connection and
/// every watch on it.
pub struct SessionServices {
    /// The transport, kept for its worker: dropping it ends the connection
    /// the process's published resources are reached over.
    _transport: BrokerTransport,
}

impl SessionServices {
    /// Connect to the session's services at `socket`, as the launch of
    /// `app_id` in `workspace` the session recorded for this process, or, with no workspace, as
    /// one of the session's own views, such as its lock screen before anyone signed in.
    ///
    /// # Errors
    ///
    /// [`runtime_portal::NotAvailable`] where the socket cannot be reached, and
    /// `Unsupported` on a platform without the Unix-domain sockets a session's
    /// services are served on.
    pub fn connect(
        socket: &std::path::Path,
        app_id: &str,
        workspace: Option<&str>,
    ) -> Result<Self, runtime_portal::NotAvailable> {
        #[cfg(unix)]
        {
            let mut stream = tilo_files::native::socket::connect(socket)?;
            match workspace {
                Some(workspace) => {
                    runtime_portal::launch_handoff::write(&mut stream, app_id, workspace)?;
                }
                None => {
                    runtime_portal::launch_handoff::write_without_workspace(&mut stream, app_id)?
                }
            }
            let fd = std::os::fd::IntoRawFd::into_raw_fd(stream);
            let transport = CollaborationManager::spawn_sdk(
                SdkConnectSource::Fd(fd),
                Some(SdkJoinIdentity {
                    // A surface opens no record: the broker admits it for the launch alone.
                    member_kind: "person",
                    signer: harness_document_signer(),
                }),
            )?;
            Ok(Self {
                _transport: transport,
            })
        }
        #[cfg(not(unix))]
        {
            // A session serves its windows over Unix-domain sockets; where there
            // are none, no process is a surface and there is nothing to reach.
            let _ = (socket, app_id, workspace);
            Err(runtime_portal::NotAvailable::ConnectionFailed(
                std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "a session's services are served on a Unix-domain socket, which this platform \
                     does not have",
                ),
            ))
        }
    }
}

/// Where the shovel gets the identity it joins with.
enum SdkIdentitySource {
    /// Supplied by the caller; `None` when none is.
    Ready(Option<SdkJoinIdentity>),
    /// The launcher-inherited workspace identity for this cluster. Loading
    /// it and signing the join are IPC round trips, so the shovel does it,
    /// never the constructing thread.
    Inherited(Uuid),
}

impl SdkIdentitySource {
    fn resolve(self) -> Result<Option<SdkJoinIdentity>, runtime_portal::NotAvailable> {
        match self {
            Self::Ready(identity) => Ok(identity),
            Self::Inherited(cluster_id) => sdk_join_identity(cluster_id).map(Some),
        }
    }
}

/// One-shot init result from the shovel thread's startup, for callers of
/// `spawn_sdk` that wait for a connected transport or an error.
enum InitStatus {
    Ready,
    Failed(runtime_portal::NotAvailable),
}

/// Report what holds up the pending join of the workspace `channel` names, as
/// the broker says it ([`super::JoinHold`]): the workspace is waiting on this
/// device, for each change of its status, or the broker cannot be asked. Ends
/// once the workspace is ready or refused (the join itself then answers), or the
/// broker cannot be reached; the join is what ends the wait, never this.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn report_join_hold(
    client: &runtime_collab::CollabClient,
    channel: &str,
    state: &BridgeState,
) {
    let mut status = client.workspace_status(channel).await;
    loop {
        match status {
            Ok(runtime_collab::WorkspaceStatus::Waiting { reason, detail }) => {
                state.set_join_hold(Some(super::JoinHold::WorkspaceWaiting {
                    reason: reason.clone(),
                    detail: detail.clone(),
                }));
                status = client
                    .await_workspace(
                        channel,
                        &runtime_collab::WorkspaceStatus::Waiting { reason, detail },
                    )
                    .await;
            }
            Ok(
                runtime_collab::WorkspaceStatus::Ready
                | runtime_collab::WorkspaceStatus::Refused(_),
            ) => {
                state.set_join_hold(None);
                return;
            }
            Err(error) => {
                state.set_join_hold(Some(super::JoinHold::Unreachable(error.to_string())));
                return;
            }
        }
    }
}

/// Publish the shovel's setup outcome: to the owner through the bridge's
/// connect phase (waking it), and to a waiting constructor, if any.
/// Say what a route join spent on each stage, from its shovel's spawn to its broker's
/// acknowledgement: what an app's open spends before its first read is answered.
fn join_stage(
    spawned: crate::time::Instant,
    connected: crate::time::Instant,
    joined: Option<crate::time::Instant>,
) {
    tracing::info!(
        target: tilo_startup_metrics::LAUNCH_LATENCY_TARGET,
        connect_us = connected.saturating_duration_since(spawned).as_micros(),
        hello_us = joined.map(|joined| joined.saturating_duration_since(connected).as_micros()),
        confirm_us = joined.map(|joined| joined.elapsed().as_micros()),
        "collab route join"
    );
}

fn report_init(state: &BridgeState, init_tx: &mpsc::SyncSender<InitStatus>, status: InitStatus) {
    state.set_connect_phase(match &status {
        InitStatus::Ready => ConnectPhase::Connected,
        InitStatus::Failed(error) => ConnectPhase::Failed(error.to_string()),
    });
    let _ = init_tx.send(status);
}

/// This thread's tid: `/proc/thread-self` names the calling thread's own
/// directory, which ends in it.
#[cfg(all(test, unix))]
fn current_tid() -> std::io::Result<i32> {
    let path = std::fs::read_link("/proc/thread-self")?;
    path.file_name()
        .and_then(std::ffi::OsStr::to_str)
        .and_then(|tid| tid.parse().ok())
        .ok_or_else(|| std::io::Error::other("no tid in /proc/thread-self"))
}

/// The shovel thread's body: owns a `current_thread` runtime + `LocalSet`
/// (where every route's state stays), stands up the SDK client, subscribes
/// its three streams, and forwards outbound requests. Exits when
/// `outbound_rx.recv()` returns `None` (manager dropped).
fn run_shovel(
    source: SdkConnectSource,
    identity: SdkIdentitySource,
    outbound_rx: tokio_mpsc::Receiver<QueuedSdkCommand>,
    inbound_tx: InboundBridge,
    init_tx: mpsc::SyncSender<InitStatus>,
    spawned: crate::time::Instant,
) {
    let state = inbound_tx.state.clone();
    #[cfg(all(test, unix))]
    if let Ok(tid) = current_tid() {
        state.shovel_tid.store(tid, Ordering::Release);
    }
    tilo_startup_metrics::startup_mark("collab-shovel-start");
    // Loading an inherited identity is blocking IPC; this thread exists so
    // that the owner never waits for it.
    let identity = match identity.resolve() {
        Ok(identity) => identity,
        Err(error) => {
            tracing::warn!(?error, "collab: workspace join identity unavailable");
            report_init(&state, &init_tx, InitStatus::Failed(error));
            return;
        }
    };
    // Building `current_thread` is fallible (can OOM); surface as
    // Disabled — no service means the app runs local-only.
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    runtime.enable_all();
    let rt = match runtime.build() {
        Ok(rt) => rt,
        Err(e) => {
            report_init(
                &state,
                &init_tx,
                InitStatus::Failed(runtime_portal::NotAvailable::ConnectionFailed(e)),
            );
            return;
        }
    };

    let local = LocalSet::new();
    let init_state = state.clone();
    let replies = inbound_tx.clone();
    local.spawn_local(async move { replies.forward_replies().await });
    local.block_on(&rt, async move {
        let state = init_state;
        let session = source.build_client().and_then(|connection| {
            identity
                .map(|identity| (connection, identity.into()))
                .ok_or_else(|| {
                    runtime_portal::NotAvailable::ConnectionFailed(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "missing collaboration signing identity",
                    ))
                })
        });
        let ((client, connection_end), identity) = match session {
            Ok(session) => session,
            Err(e) => {
                report_init(&state, &init_tx, InitStatus::Failed(e));
                return;
            }
        };
        tilo_startup_metrics::startup_mark("collab-shovel-connected");
        // The transport is ready. The manager's primary Hello and its
        // `PrimaryReady` barrier are the first commands the shovel serves.
        report_init(&state, &init_tx, InitStatus::Ready);
        let connected = crate::time::now();

        Box::pin(drive_shovel(
            client,
            connection_end,
            identity,
            outbound_rx,
            inbound_tx,
            spawned,
            connected,
        ))
        .await;
    });
    // However the shovel ended, the owner must look again: an unanswered
    // primary-route barrier now reads as a stopped worker.
    state.notify_events();
}

/// The channel-key schedule as the shovel holds it between rounds.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeyScheduleSeen {
    /// Whether the timer would start another round.
    armed: bool,
    /// Whether a route is marked to ask in the next round.
    marked: bool,
    /// How many rounds the timer has started.
    timer_rounds: usize,
}

/// Whether any route holds no keys yet and nothing will tell it when that
/// changes, so it is asked about on the timer.
fn any_route_asking_on_timer(routes: &std::collections::HashMap<String, SdkRoute>) -> bool {
    routes.values().any(|route| {
        route
            .encryption
            .lock()
            .is_ok_and(|keys| keys.asks_on_timer())
    })
}

/// Follow `channel`'s key changes for as long as the endpoint runs, telling
/// the shovel to ask for `route`'s keys after each. The call is pending
/// without traffic while nothing changes.
fn follow_channel_keys(
    channel: runtime_collab::RecordHandle,
    route: String,
    signals: tokio_mpsc::UnboundedSender<KeySignal>,
) {
    tokio::task::spawn_local(async move {
        let mut after = 0;
        loop {
            match channel
                .changed(runtime_collab::wire::Changes::GroupKeys, after)
                .await
            {
                Ok(change) if change != after => {
                    after = change;
                    if signals.send(KeySignal::Changed(route.clone())).is_err() {
                        return;
                    }
                }
                Ok(_) => {
                    tracing::warn!("collab: the broker reported an unchanged channel as changed");
                    let _ = signals.send(KeySignal::Unpushed);
                    return;
                }
                Err(error) => {
                    tracing::info!(%error, "collab: the broker does not say when channel keys change; asking on a timer");
                    let _ = signals.send(KeySignal::Unpushed);
                    return;
                }
            }
        }
    });
}

/// What the shovel's loop takes each second, by the arm that woke it: a loop that wakes while
/// nothing arrives names the arm, logged at debug only when it kept waking.
#[derive(Default)]
struct ShovelRounds {
    since: Option<crate::time::Instant>,
    queued: u64,
    joined: u64,
    keys: u64,
    timer: u64,
    fetched: u64,
    replay: u64,
}

impl ShovelRounds {
    fn took(&mut self, arm: &'static str) {
        match arm {
            "queued" => self.queued = self.queued.saturating_add(1),
            "joined" => self.joined = self.joined.saturating_add(1),
            "keys" => self.keys = self.keys.saturating_add(1),
            "timer" => self.timer = self.timer.saturating_add(1),
            "fetched" => self.fetched = self.fetched.saturating_add(1),
            _ => self.replay = self.replay.saturating_add(1),
        }
        let now = crate::time::now();
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) < crate::time::Duration::from_secs(1) {
            return;
        }
        tracing::debug!(
            target: "tilo::collaboration::shovel",
            queued = self.queued,
            joined = self.joined,
            keys = self.keys,
            timer = self.timer,
            fetched = self.fetched,
            replay = self.replay,
            "the shovel's rounds"
        );
        *self = Self {
            since: Some(now),
            ..Self::default()
        };
    }
}

/// SDK-side event loop: dispatches outbound requests to SDK calls, and
/// spawns one subscription task per stream on the first call naming a record.
// Not `Send`: the route state it holds stays on `run_shovel`'s `LocalSet`.
#[allow(
    clippy::future_not_send,
    clippy::too_many_lines,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn drive_shovel(
    client: runtime_collab::CollabClient,
    mut connection_end: runtime_collab::ConnectionEnd,
    identity: LocalSdkJoinIdentity,
    mut outbound_rx: tokio_mpsc::Receiver<QueuedSdkCommand>,
    inbound_tx: InboundBridge,
    spawned: crate::time::Instant,
    connected: crate::time::Instant,
) {
    let mut hello_joined: Option<crate::time::Instant> = None;
    struct PrivatePersonSnapshotLifetime;
    impl Drop for PrivatePersonSnapshotLifetime {
        fn drop(&mut self) {}
    }
    let _private_person_snapshot_lifetime = PrivatePersonSnapshotLifetime;
    let LocalSdkJoinIdentity {
        member_kind,
        signer,
    } = identity;
    // Every route of a certified endpoint is an encrypted channel whose keys
    // come from the identity service: the record's content is sealed under
    // them. A harness with no such service and no channel keys of its own
    // seals each item under a key of its own.
    let asks_channel_keys = !matches!(
        signer,
        LocalSdkDocumentSigner::Inherited(SdkDocumentSigner::Harness(None))
    );
    // When to ask for keys: see `KeySchedule`. Each encrypted route follows
    // its channel's changes and marks itself on `key_signals`.
    let mut key_schedule = KeySchedule::new();
    let (key_signals, mut key_signal_rx) = tokio_mpsc::unbounded_channel::<KeySignal>();
    // A certified identity service is asked on a blocking thread. A round
    // runs alongside this loop, which keeps sending while the routes keep
    // receiving; at most one round is in flight.
    let mut key_fetch: Option<KeyFetch> = None;
    #[cfg(test)]
    let mut key_timer_rounds = 0_usize;
    let signer: SharedSigner = std::rc::Rc::new(tokio::sync::Mutex::new(signer));
    let queue = DocumentQueue::start(inbound_tx.clone());
    let mut routes = std::collections::HashMap::<String, SdkRoute>::new();
    let mut primary: Option<String> = None;
    let mut primary_result = Err("primary collaboration route was not announced".to_string());
    // The app's settings over the primary route, when the shell keeps them.
    let mut settings_link: Option<SettingsLink> = None;
    // The app's live activity over the primary route, when the shell
    // presents live activities.
    let mut live_activity_link: Option<LiveActivityLink> = None;
    // The action directory the owner published while no primary route was
    // joined, sent as soon as one is.
    let mut unrouted_directory: Option<mpsc::SyncSender<ActionDirectoryRequest>> = None;
    // The routes joining beside this loop ([`start_route_join`]), each with
    // the commands that wait for it, in the order they came: one route's
    // join never keeps the rest of the app's connection waiting.
    let mut joining = std::collections::HashMap::<String, Vec<(u64, QueuedSdkCommand)>>::new();
    // When each of those joins began, as the arrival of the last command
    // before it: an announcement that came later asked for a join of its own.
    let mut join_began = std::collections::HashMap::<String, u64>::new();
    // Each `Hello` whose route is joining, and the commands for the app's own
    // route that came after one ([`for_own_route`]): they are the announced
    // route's, so they wait for its join and go out, in the order they came,
    // once it ends. Every other command goes on meanwhile.
    let mut announcing: Vec<(u64, PrimaryHello)> = Vec::new();
    let mut after_announcing: Vec<(u64, QueuedSdkCommand)> = Vec::new();
    // What waits for the workspace runs on lanes beside this loop, each in the
    // order it came ([`Chains`]): the loop itself awaits no round trip, so it
    // always takes the next command and the connection's events. The last of
    // each lane is waited for when the loop ends.
    let mut chains = Chains::default();
    let (joined_tx, mut joined_rx) = tokio_mpsc::unbounded_channel::<JoinedRoute>();
    // Commands whose route answered, and barriers whose joins ended, taken
    // before anything newer, in the order they first came: each already had
    // its place decided, and is not made to wait again.
    let mut replay = std::collections::VecDeque::<(u64, QueuedSdkCommand)>::new();
    // The order commands came in, so what a join kept back goes out in it.
    let mut arrivals: u64 = 0;
    // Barriers behind joins that were running when they came, with the routes
    // each still waits for: a barrier answers for everything queued before it,
    // a route's join and the writes waiting for it included, and for nothing
    // queued after it.
    let mut waiting_barriers = std::collections::VecDeque::<(
        std::collections::HashSet<String>,
        u64,
        QueuedSdkCommand,
    )>::new();
    macro_rules! join_inputs {
        () => {
            JoinInputs {
                asks_channel_keys,
                key_signals: key_signals.clone(),
                client: client.clone(),
                member_kind,
                inbound_tx: inbound_tx.clone(),
            }
        };
    }
    // What the loop does each round, counted: an endpoint that wakes while nothing arrives says
    // which arm of the loop woke it, logged once a second while it keeps waking.
    let mut rounds = ShovelRounds::default();
    loop {
        let timed = asks_channel_keys
            && key_fetch.is_none()
            && key_schedule.timed(any_route_asking_on_timer(&routes));
        let (queued, decided) = if let Some((arrival, next)) = replay.pop_front() {
            rounds.took("replay");
            (Some((arrival, next)), true)
        } else {
            let queued = tokio::select! {
            queued = outbound_rx.recv() => {
                rounds.took("queued");
                queued.map(|queued| {
                    arrivals = arrivals.wrapping_add(1);
                    (arrivals, queued)
                })
            },
            Some((spec, joined)) = joined_rx.recv() => {
                rounds.took("joined");
                let key = spec.channel_id();
                let mut waiting = joining.remove(&key).unwrap_or_default();
                let began = join_began.remove(&key).unwrap_or(u64::MAX);
                let mut released = Vec::new();
                // The first announcement that came after this join began,
                // when the join failed: that route joins again for it.
                let mut rejoined = None;
                match joined {
                    Ok(route) => {
                        routes.entry(key.clone()).or_insert(route);
                        note_route_join(&inbound_tx.state, &spec, Ok(()));
                        // The owner waiting for changes for the route hears
                        // it opened.
                        inbound_tx.state.notify_events();
                        if asks_channel_keys
                            && routes.get(&key).is_some_and(|route| {
                                route
                                    .encryption
                                    .lock()
                                    .is_ok_and(|keys| keys.asks_identity_service())
                            })
                        {
                            // The route's keys are asked beside this loop, and the
                            // route learns them (or that it waits) when the round
                            // answers: a round still out is applied by the loop's
                            // own arm, and this round follows it. What waited for
                            // the join, and every other route's command — a store
                            // command's answer among them — goes on meanwhile.
                            if key_signals.send(KeySignal::Changed(key.clone())).is_err() {
                                tracing::error!("collab: the shovel's own key signals closed");
                            }
                        }
                        released.append(&mut waiting);
                        // The route the announcement asked for is joined: it
                        // becomes the primary route, and what came after the
                        // announcement follows it, in the order they came.
                        let owed = take_announcements(&mut announcing, &key, &inbound_tx.state);
                        if !owed.is_empty() {
                            released.extend(owed);
                            released.append(&mut after_announcing);
                        }
                    }
                    Err(reason) => {
                        // What reads the route hears that no read is coming,
                        // the app is told the route cannot be reached, and
                        // what waited for it is answered with the reason.
                        inbound_tx
                            .state
                            .document_reads
                            .join_failed(&key, reason.clone());
                        note_route_join(&inbound_tx.state, &spec, Err(reason.clone()));
                        inbound_tx.state.notify_events();
                        let _ = inbound_tx.send_reply(CollabEvent::KeyAccess {
                            route: spec,
                            state: crate::KeyAccessState::Unavailable,
                        });
                        for (_, waited) in waiting {
                            refuse_unjoined(waited.command, &reason, &inbound_tx.state, &key);
                        }
                        // An announcement of this route made before the join
                        // began hears why it is not the primary route, and
                        // what came after it goes out against no route, as it
                        // would after the join's own failure. One made after
                        // it began asked for a join of its own, which starts
                        // now: the route may be ready by then.
                        let before = announcing.len();
                        announcing.retain(|(arrival, hello)| {
                            hello.route.channel_id() != key || *arrival > began
                        });
                        let again = announcing
                            .iter()
                            .filter(|(_, hello)| hello.route.channel_id() == key)
                            .min_by_key(|(arrival, _)| *arrival);
                        rejoined = again.map(|(arrival, _)| *arrival);
                        if let Some((_, hello)) = again {
                            joining.insert(key.clone(), Vec::new());
                            join_began.insert(key.clone(), arrivals);
                            start_route_join(
                                join_inputs!(),
                                hello.route.clone(),
                                hello.resource_type.clone().unwrap_or_default(),
                                JoinEnds::Announced,
                                joined_tx.clone(),
                            );
                        }
                        if announcing.len() != before {
                            primary = None;
                            primary_result = Err(reason);
                            inbound_tx.state.notify_events();
                            let after = std::mem::take(&mut after_announcing);
                            let (now, later): (Vec<_>, Vec<_>) = after
                                .into_iter()
                                .partition(|(arrival, _)| rejoined.is_none_or(|first| *arrival < first));
                            released.extend(now);
                            after_announcing = later;
                        }
                    }
                }
                // A barrier after an announcement that joins the route again
                // waits for that join too.
                for (waits_for, arrival, _) in &mut waiting_barriers {
                    if rejoined.is_none_or(|first| *arrival < first) {
                        waits_for.remove(&key);
                    }
                }
                // The writes that waited for the route and the barriers whose
                // joins all ended go out in the order they came: a barrier
                // answers for what came before it, and not for a write that
                // came after it and waited for the same join.
                while waiting_barriers
                    .front()
                    .is_some_and(|(waits_for, _, _)| waits_for.is_empty())
                {
                    if let Some((_, arrival, barrier)) = waiting_barriers.pop_front() {
                        released.push((arrival, barrier));
                    }
                }
                released.sort_by_key(|(arrival, _)| *arrival);
                replay.extend(released);
                continue;
            }
            // The broker hung up: every call on this connection now fails,
            // and nothing reconnects it (a host retry is a new connector).
            // Collaboration ends here, once, so the app goes offline instead
            // of retrying calls that cannot succeed.
            () = &mut connection_end => {
                tracing::warn!(
                    primary = primary.as_deref().unwrap_or(""),
                    "collab: the broker closed this app's connection"
                );
                inbound_tx.state.fail_closed("broker connection closed");
                break;
            }
            Some(signal) = key_signal_rx.recv() => {
                rounds.took("keys");
                key_schedule.note(signal);
                if key_fetch.is_none()
                    && let Some(round) = key_schedule.marked_round()
                {
                    key_fetch = refresh_keys(&routes, &mut *signer.lock().await, &inbound_tx, &round).await;
                }
                continue;
            }
            () = key_schedule.timer.as_mut(), if timed => {
                rounds.took("timer");
                #[cfg(test)]
                {
                    key_timer_rounds += 1;
                }
                let round = key_schedule.timer_round();
                key_fetch = refresh_keys(&routes, &mut *signer.lock().await, &inbound_tx, &round).await;
                continue;
            }
            fetched = async {
                match key_fetch.as_mut() {
                    Some(fetch) => fetch.await,
                    None => std::future::pending().await,
                }
            }, if key_fetch.is_some() =>
            {
                rounds.took("fetched");
                key_fetch = None;
                if apply_fetched_keys(&routes, fetched, &inbound_tx) {
                    key_schedule.restart();
                }
                // Routes told to ask while the round was out ask now.
                if let Some(round) = key_schedule.marked_round() {
                    key_fetch = refresh_keys(&routes, &mut *signer.lock().await, &inbound_tx, &round).await;
                }
                continue;
            }
            };
            (queued, false)
        };
        let Some((
            arrival,
            QueuedSdkCommand {
                command,
                _reservation,
            },
        )) = queued
        else {
            break;
        };
        // The owner only stops sending once nothing waits on this worker, and
        // a refused change left the bridge open: end it rather than drop what
        // the owner queued and leave the app believing it is still connected.
        if !inbound_tx.state.is_healthy() {
            stranded_break(&inbound_tx.state);
            break;
        }
        // A command for a route that has not joined waits for its join, which
        // it starts; the rest of the connection goes on.
        if let Some(spec) = waits_on_route(&command).filter(|_| !decided) {
            let key = spec.channel_id();
            if !routes.contains_key(&key) {
                joining
                    .entry(key.clone())
                    .or_insert_with(|| {
                        join_began.insert(key, arrival);
                        start_route_join(
                            join_inputs!(),
                            spec,
                            String::new(),
                            JoinEnds::WithFirstRead,
                            joined_tx.clone(),
                        );
                        Vec::new()
                    })
                    .push((
                        arrival,
                        QueuedSdkCommand {
                            command,
                            _reservation,
                        },
                    ));
                continue;
            }
        }
        // A command for the app's own route that came after an announcement
        // still joining is the announced route's: it waits for that join. A
        // store command is the workspace's store's, which any of the
        // workspace's routes answers: it goes on the current route when the
        // announcement keeps to that workspace.
        let announced = |hello: &(u64, PrimaryHello)| hello.0 < arrival;
        if for_own_route(&command) && announcing.iter().any(announced) {
            let current = primary
                .as_ref()
                .and_then(|key| routes.get(key))
                .map(|route| route.spec.cluster_id);
            let store_goes_on = matches!(
                command,
                SdkCommand::Primary(CollabRequest::ResourceCommand { .. })
            ) && current.is_some_and(|workspace| {
                announcing
                    .iter()
                    .filter(|hello| announced(hello))
                    .all(|(_, hello)| hello.route.cluster_id == workspace)
            });
            if !store_goes_on {
                after_announcing.push((
                    arrival,
                    QueuedSdkCommand {
                        command,
                        _reservation,
                    },
                ));
                continue;
            }
        }
        if !decided
            && matches!(command, SdkCommand::PublicationBarrier(_))
            && (!joining.is_empty() || !waiting_barriers.is_empty())
        {
            waiting_barriers.push_back((
                joining.keys().cloned().collect(),
                arrival,
                QueuedSdkCommand {
                    command,
                    _reservation,
                },
            ));
            continue;
        }
        let document = command.document_len().is_some();
        let mut published = true;
        match command {
            SdkCommand::Hello(hello) => {
                let key = hello.route.channel_id();
                if !decided {
                    tilo_startup_metrics::startup_mark("collab-hello");
                }
                if !routes.contains_key(&key) {
                    // The route joins beside this loop, once however many
                    // announce it (a second join of the same route would
                    // replace the first read the last one staged, and leave
                    // the owner with a route it cannot publish on). This
                    // announcement takes it as the primary route when that
                    // join ends.
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        joining.entry(key.clone())
                    {
                        entry.insert(Vec::new());
                        join_began.insert(key, arrival);
                        start_route_join(
                            join_inputs!(),
                            hello.route.clone(),
                            hello.resource_type.clone().unwrap_or_default(),
                            JoinEnds::Announced,
                            joined_tx.clone(),
                        );
                    }
                    announcing.push((arrival, hello));
                    continue;
                }
                primary_result = Ok(hello.route);
                hello_joined = Some(crate::time::now());
                // The startup file splits the owner's wait for `PrimaryReady`.
                tilo_startup_metrics::startup_mark("collab-route-joined");
                if let Some(route) = routes.get(&key) {
                    settings_link = link_settings(&route.channel, &inbound_tx);
                    // Writes made before the route joined go out on the
                    // link's own task: the route is ready without waiting
                    // for the shell to store them.
                    if let Some(link) = settings_link.as_ref() {
                        link.flush();
                    }
                    tilo_startup_metrics::startup_mark("collab-settings-linked");
                    live_activity_link = link_live_activity(&route.channel, &inbound_tx);
                    // What the app is doing is the shell's to show, not the
                    // route's to wait for: its write goes now, and the route
                    // is ready without the store's answer.
                    if let Some(show) = live_activity_link
                        .as_ref()
                        .and_then(|link| link.show_unsent(true))
                    {
                        chains.carry(
                            Lane::Activity,
                            std::future::ready(()),
                            &inbound_tx.state,
                            show,
                        );
                    }
                    tilo_startup_metrics::startup_mark("collab-activity-linked");
                    if let Some(requests) = unrouted_directory.take() {
                        chains.carry(
                            Lane::Directory,
                            queue.documents_before(),
                            &inbound_tx.state,
                            publish_directory(route.channel.clone(), requests, inbound_tx.clone()),
                        );
                    }
                }
                primary = Some(key);
            }
            SdkCommand::Primary(request) => {
                if let Some(route) = primary.as_ref().and_then(|key| routes.get_mut(key)) {
                    published = dispatch_sdk_request(
                        route,
                        request,
                        &queue,
                        &inbound_tx,
                        RouteRole::App,
                        _reservation,
                        &mut chains,
                    )
                    .await;
                    if !inbound_tx.state.is_healthy() {
                        break;
                    }
                } else if matches!(request, CollabRequest::Document { .. }) {
                    // Document ownership fails closed without a joined primary.
                    inbound_tx
                        .state
                        .fail_closed("document primary route unavailable");
                    break;
                } else {
                    tracing::warn!("collab: request sent before the primary route joined");
                    published = false;
                }
            }
            SdkCommand::Join(spec, resource_type) => {
                // The route joins beside this loop; its answer comes back on
                // `joined_rx`, failed or not, within `ROUTE_JOIN_WAIT`.
                let key = spec.channel_id();
                if routes.contains_key(&key) {
                    note_route_join(&inbound_tx.state, &spec, Ok(()));
                    inbound_tx.state.notify_events();
                } else if let std::collections::hash_map::Entry::Vacant(entry) =
                    joining.entry(key.clone())
                {
                    entry.insert(Vec::new());
                    join_began.insert(key, arrival);
                    start_route_join(
                        join_inputs!(),
                        spec,
                        resource_type.unwrap_or_default(),
                        JoinEnds::WithFirstRead,
                        joined_tx.clone(),
                    );
                }
            }
            SdkCommand::ToRoute(spec, request) => {
                // A command for a route not joined waited for its join above,
                // and one whose join failed was answered there.
                let key = spec.channel_id();
                if let Some(route) = routes.get_mut(&key) {
                    published = dispatch_sdk_request(
                        route,
                        request,
                        &queue,
                        &inbound_tx,
                        RouteRole::Record,
                        _reservation,
                        &mut chains,
                    )
                    .await;
                    if !inbound_tx.state.is_healthy() {
                        break;
                    }
                } else {
                    // The record's route did not join: that record is not
                    // shared, and says why; the app and its other records
                    // carry on.
                    published = false;
                    inbound_tx.state.route_unpublished(key);
                }
            }
            SdkCommand::PrimaryReady(reply) => {
                // Answered once the documents asked before it are made.
                let result = primary_result.clone();
                let state = inbound_tx.state.clone();
                queue.then(move || {
                    if reply.send(result).is_err() {
                        tracing::debug!("collab: the owner stopped waiting for its route");
                    }
                    tilo_startup_metrics::startup_mark("collab-primary-answered");
                    join_stage(spawned, connected, hello_joined);
                    // A manager still connecting settles on this answer.
                    state.notify_events();
                });
            }
            SdkCommand::PublicationBarrier(replies) => {
                // Answered once the documents asked before it are made, with
                // the first of them that did not reach the broker, and once
                // the work carried on every lane before it is done: an owner
                // that waited on a barrier finds all it asked before it
                // carried out. A superseded receipt may have no receiver; its
                // prefix still ran. A latched, specific failure (a refused
                // signature or commit) outranks the generic "did not reach"
                // marker.
                let (taken, unpublished) = tokio::sync::oneshot::channel();
                let failed = queue.unpublished.clone();
                queue.then(move || {
                    if taken.send(failed.take()).is_err() {
                        tracing::debug!("collab: a barrier ended before its documents");
                    }
                });
                let lanes = chains.reached(&inbound_tx.state);
                let state = inbound_tx.state.clone();
                chains.carry(
                    Lane::Barriers,
                    std::future::ready(()),
                    &inbound_tx.state,
                    async move {
                        // A queue that stopped before the barrier's place made
                        // none of the documents still in it.
                        let unpublished = unpublished.await.unwrap_or_else(|_| {
                            Some("the documents before this barrier were never made".to_owned())
                        });
                        lanes.await;
                        replies.answer(&state.publication_result().and_then(|()| {
                            unpublished.map_or(Ok(()), |reason| {
                                Err(DocumentPublicationError::Failed(reason))
                            })
                        }));
                        // An owner waiting on the receipt hears it now, not at its next input.
                        state.notify_events();
                    },
                );
            }
            SdkCommand::InstallEncryption { spec, group, reply } => {
                // A command for a route not joined waited for its join above.
                // The group is installed in its place among the documents:
                // those asked before it are sealed as they were asked, and
                // those asked after it under the new group.
                let keys = routes
                    .get(&spec.channel_id())
                    .map(|route| (route.spec.clone(), route.encryption.clone()));
                queue.then(move || {
                    let result = keys
                        .ok_or_else(|| "joined MLS route disappeared".to_owned())
                        .and_then(|(spec, keys)| install_route_encryption(&spec, &keys, *group));
                    if reply.send(result).is_err() {
                        tracing::debug!("collab: the owner stopped waiting for a key group");
                    }
                });
            }
            SdkCommand::PublishActionDirectory { requests, .. } => {
                // The directory rides the primary route. One published before
                // the route joined (or while a later Hello's join is still
                // failing) is kept and sent once a route joins: the owner
                // counts it as published and never sends it again.
                match primary.as_ref().and_then(|key| routes.get(key)) {
                    Some(route) => {
                        chains.carry(
                            Lane::Directory,
                            queue.documents_before(),
                            &inbound_tx.state,
                            publish_directory(route.channel.clone(), requests, inbound_tx.clone()),
                        );
                    }
                    None => {
                        unrouted_directory = Some(requests);
                    }
                }
            }
            SdkCommand::BrowserServiceSession {
                route: spec,
                command,
                wake,
                reply,
            } => {
                // The app announced its route in a `Hello` queued before it
                // asked, so this waited for that join however long it took.
                // The route the connection serves is the app's current
                // primary route (its record's), which a bound component may
                // have moved since the request was made. A route that did not
                // join answers as unavailable rather than leaving the
                // window's receipt open.
                let fallback = primary
                    .as_ref()
                    .and_then(|key| routes.get(key))
                    .filter(|route| {
                        route.spec.app_id == spec.app_id && route.spec.cluster_id == spec.cluster_id
                    })
                    .map(|route| route.spec.channel_id());
                let key = fallback.unwrap_or_else(|| spec.channel_id());
                let channel = routes
                    .get(&key)
                    .filter(|route| {
                        route.spec == spec
                            || (route.spec.app_id == spec.app_id
                                && route.spec.cluster_id == spec.cluster_id)
                    })
                    .map(|route| route.channel.clone());
                chains.carry(
                    Lane::ServiceSession,
                    queue.documents_before(),
                    &inbound_tx.state,
                    async move {
                        let result = if let Some(channel) = channel {
                            tokio::time::timeout(
                                Duration::from_secs(10),
                                channel.browser_service_session_command(&command),
                            )
                            .await
                            .map_err(|_| {
                                tracing::warn!(
                                    app = %spec.app_id,
                                    "the session did not answer a service-session request in time"
                                );
                                if command.account_secret() {
                                    ACCOUNT_SECRET_UNANSWERED.to_owned()
                                } else {
                                    "This account could not be opened".to_owned()
                                }
                            })
                            .and_then(|result| {
                                result.map_err(|error| service_session_refusal(&command, error))
                            })
                        } else {
                            Err("This account could not be opened".to_owned())
                        };
                        if reply.try_send(result).is_err() {
                            tracing::debug!("collab: a window stopped waiting for its session");
                        }
                        if let Some(wake) = wake {
                            wake.wake();
                        }
                    },
                );
            }
            SdkCommand::DisplayControl {
                command,
                origin,
                reply,
            } => {
                let handle = settings_link.as_ref().map(|link| link.handle.clone());
                chains.carry(
                    Lane::Display,
                    queue.documents_before(),
                    &inbound_tx.state,
                    async move {
                        let result = if let Some(handle) = handle {
                            tokio::time::timeout(
                                Duration::from_secs(3),
                                handle.display_control(&command, origin),
                            )
                            .await
                            .map_err(|_| "The display service timed out.".to_string())
                            .and_then(|result| result.map_err(|error| error.to_string()))
                        } else {
                            Err("The admitted settings channel is unavailable.".into())
                        };
                        if reply.send(result).is_err() {
                            tracing::debug!("collab: a display request stopped waiting");
                        }
                    },
                );
            }
            SdkCommand::Resources {
                route,
                command,
                reply,
            } => {
                // The route the app joined in that workspace answers (a command for one that had
                // not joined waited for it above), as it answers a window's record commands. The
                // answer is awaited beside this loop, which goes on with what the app sends
                // meanwhile.
                match routes.get(&route.channel_id()) {
                    Some(joined) => {
                        let channel = joined.channel.clone();
                        tokio::task::spawn_local(async move {
                            let result = tokio::time::timeout(
                                RESOURCE_COMMAND_TIMEOUT,
                                channel.resource_command(&command),
                            )
                            .await
                            .map_err(|_| "the workspace did not answer in time".to_owned())
                            .and_then(|result| result.map_err(|error| error.to_string()));
                            let _ = reply.try_send(result);
                        });
                    }
                    None => {
                        let _ = reply.try_send(Err(format!(
                            "{} has no connection to workspace {}",
                            route.app_id, route.cluster_id
                        )));
                    }
                }
            }
            SdkCommand::Published(command) => {
                let client = client.clone();
                chains.carry(
                    Lane::Published,
                    queue.documents_before(),
                    &inbound_tx.state,
                    async move { published_command(&client, command).await },
                );
            }
            SdkCommand::FlushSettings => {
                if let Some(link) = settings_link.as_ref() {
                    link.flush();
                }
            }
            SdkCommand::FlushLiveActivity => {
                if let Some(show) = live_activity_link
                    .as_ref()
                    .and_then(|link| link.show_unsent(false))
                {
                    chains.carry(
                        Lane::Activity,
                        queue.documents_before(),
                        &inbound_tx.state,
                        show,
                    );
                }
            }
            SdkCommand::ResumeInvocations => {
                for route in routes.values() {
                    route.take_invocations_again(&inbound_tx);
                }
            }
            #[cfg(test)]
            SdkCommand::KeyScheduleProbe(reply) => {
                if let Some(fetch) = key_fetch.take()
                    && apply_fetched_keys(&routes, fetch.await, &inbound_tx)
                {
                    key_schedule.restart();
                }
                let _ = reply.send(KeyScheduleSeen {
                    armed: asks_channel_keys
                        && key_schedule.timed(any_route_asking_on_timer(&routes)),
                    marked: !key_schedule.marked.is_empty(),
                    timer_rounds: key_timer_rounds,
                });
            }
        }
        if document && !published {
            queue.unpublished();
        }
    }
    // The last work of each lane goes out before the connection ends, as it
    // was made here before: what the workspace runs the app with is the last
    // it was offered.
    chains.settle().await;
    queue.close().await;
}

/// Whether `command` is for the app's own route, which a `Hello` changes:
/// one that came after an announcement still joining waits for that join.
fn for_own_route(command: &SdkCommand) -> bool {
    matches!(
        command,
        SdkCommand::Primary(_)
            | SdkCommand::PrimaryReady(_)
            | SdkCommand::PublishActionDirectory { .. }
            | SdkCommand::BrowserServiceSession { .. }
            | SdkCommand::DisplayControl { .. }
            | SdkCommand::FlushSettings
            | SdkCommand::FlushLiveActivity
    )
}

/// Install `group` as the keys of `spec`'s route, whose content is then sealed under it.
fn install_route_encryption(
    spec: &RouteSpec,
    keys: &SharedRouteKeys,
    group: key_group::KeyGroup,
) -> Result<(), String> {
    let mut keys = keys
        .lock()
        .map_err(|_| "MLS endpoint state is unavailable after a poisoned lock".to_string())?;
    keys.install_group(group);
    key_fetch::hold_content_secret(spec, &keys);
    Ok(())
}

/// The announcements of `key`'s route made while it was joining, as commands
/// to replay once it has joined, in the order they came. Announcements of
/// other routes go on waiting.
fn take_announcements(
    announcing: &mut Vec<(u64, PrimaryHello)>,
    key: &str,
    state: &BridgeState,
) -> Vec<(u64, QueuedSdkCommand)> {
    let mut released = Vec::new();
    let mut still_joining = Vec::new();
    for (arrival, hello) in std::mem::take(announcing) {
        if hello.route.channel_id() == key {
            released.push((
                arrival,
                QueuedSdkCommand {
                    command: SdkCommand::Hello(hello),
                    _reservation: state.command_bytes.empty_reservation(),
                },
            ));
        } else {
            still_joining.push((arrival, hello));
        }
    }
    *announcing = still_joining;
    released
}

/// Keep `joined`, the outcome of joining `spec`, where the route's owner and
/// diagnostics read it ([`CollabTransport::route_join_failure`]): a failed
/// join's reason until a later join of the route succeeds. Whether it joined.
fn note_route_join(state: &BridgeState, spec: &RouteSpec, joined: Result<(), String>) -> bool {
    let mut failures = state.route_join_failures.lock_recover();
    match joined {
        Ok(()) => {
            failures.remove(&spec.channel_id());
            true
        }
        Err(reason) => {
            tracing::warn!(
                app = %spec.app_id,
                record = spec.document.as_deref().unwrap_or(""),
                %reason,
                "collab: route did not join"
            );
            failures.insert(spec.channel_id(), reason);
            false
        }
    }
}

#[derive(Clone, Copy)]
struct SdkJoinContext<'a> {
    asks_channel_keys: bool,
    /// Where each route's endpoint says its keys may have changed.
    key_signals: &'a tokio_mpsc::UnboundedSender<KeySignal>,
    client: &'a runtime_collab::CollabClient,
    member_kind: &'a str,
    inbound_tx: &'a InboundBridge,
    /// Whether the join ends with the route's first read. The app's own route is joined before
    /// it: the read gates the actions that run on it, and a store slow to answer it never holds
    /// the app's connection back.
    first_read: record_sync::FirstRead,
}

struct SdkRoute {
    _moderation: Option<crate::route_endpoints::Registration<super::external_moderation::Endpoint>>,
    document: DocumentRoute,
    /// Reads the record's changes as it opens and each time it changed elsewhere, while the
    /// route lives; `None` on a route that carries
    /// no record.
    _record: Option<record_sync::Follower>,
}

/// What publishing a route's document takes: its broker connection, what the
/// store already holds of its record, and the keys its content is sealed under,
/// shared with the connection's [`DocumentQueue`].
#[derive(Clone)]
struct DocumentRoute {
    spec: RouteSpec,
    channel: runtime_collab::RecordHandle,
    frontier: record_sync::Frontier,
    encryption: SharedRouteKeys,
}

impl std::ops::Deref for SdkRoute {
    type Target = DocumentRoute;

    fn deref(&self) -> &DocumentRoute {
        &self.document
    }
}

impl SdkRoute {
    /// Subscribe this route's invocation stream again, after the owner called off the close
    /// that asked for no more.
    fn take_invocations_again(&self, inbound_tx: &InboundBridge) {
        take_invocations_once_current(self.channel.clone(), self.spec.clone(), inbound_tx.clone());
    }
}

/// The connection's documents, made one after another in the order they were asked, beside its
/// other traffic. Everything else goes out after the documents asked before it, so an
/// invocation's outcome never reaches the host ahead of its change: what takes no round trip runs
/// on the queue itself, in its place ([`Self::then`]), and what does waits for its place on a
/// lane beside the loop ([`Chains`], [`Self::documents_before`]). Only what no document's outcome
/// bears on passes them: a local action report (admission is no document), a search index delta
/// and a store command. The store decides a command against the workspace's records, never
/// against a document beside it, and a document may wait for the app to take in its route's
/// first read: the app's own thread is the one a store command keeps waiting, so a command
/// waiting for that document would be answered with nothing for as long as the app waits for it.
struct DocumentQueue {
    jobs: tokio_mpsc::UnboundedSender<QueuedJob>,
    task: tokio::task::JoinHandle<()>,
    /// Documents asked and not yet made.
    queued: std::rc::Rc<std::cell::Cell<usize>>,
    /// The first document since the last barrier that did not reach the broker, reported to (and
    /// cleared by) that barrier.
    unpublished: std::rc::Rc<std::cell::RefCell<Option<String>>>,
}

/// The identity a connection's routes ask the identity service with.
type SharedSigner = std::rc::Rc<tokio::sync::Mutex<LocalSdkDocumentSigner>>;

enum QueuedJob {
    Publish {
        route: DocumentRoute,
        request: CollabRequest,
        role: RouteRole,
        /// The queue budget the document keeps until it is made.
        _reservation: ByteReservation,
    },
    /// Answered once every document asked before it is made.
    Drained(tokio::sync::oneshot::Sender<()>),
    /// Run once every document asked before it is made, and before any asked after it.
    Then(Box<dyn FnOnce()>),
}

#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
impl DocumentQueue {
    fn start(inbound: InboundBridge) -> Self {
        let (jobs, mut received) = tokio_mpsc::unbounded_channel();
        let queued = std::rc::Rc::new(std::cell::Cell::new(0_usize));
        let unpublished = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (count, failed) = (queued.clone(), unpublished.clone());
        let task = tokio::task::spawn_local(async move {
            while let Some(job) = received.recv().await {
                match job {
                    QueuedJob::Publish {
                        route,
                        request,
                        role,
                        _reservation,
                    } => {
                        if !publish_document(&route, request, &inbound, role).await {
                            failed.borrow_mut().get_or_insert_with(|| {
                                "a document mutation did not reach the broker".to_owned()
                            });
                        }
                        count.set(count.get().saturating_sub(1));
                    }
                    QueuedJob::Drained(done) => {
                        // Whoever waited may have ended first: nothing then waits on this.
                        if done.send(()).is_err() {
                            tracing::trace!("collab: a wait for the documents ended before them");
                        }
                    }
                    QueuedJob::Then(work) => work(),
                }
            }
        });
        Self {
            jobs,
            task,
            queued,
            unpublished,
        }
    }

    /// Queue `request` behind the documents asked before it.
    fn publish(
        &self,
        route: &DocumentRoute,
        request: CollabRequest,
        role: RouteRole,
        reservation: ByteReservation,
    ) {
        self.queued.set(self.queued.get().saturating_add(1));
        self.send(QueuedJob::Publish {
            route: route.clone(),
            request,
            role,
            _reservation: reservation,
        });
    }

    /// Run `work` in its place: after the documents asked before it, and before those asked
    /// after it.
    fn then(&self, work: impl FnOnce() + 'static) {
        self.send(QueuedJob::Then(Box::new(work)));
    }

    /// Note, in its place, that a document asked now did not reach the broker: the next barrier
    /// says so, and no barrier before it.
    fn unpublished(&self) {
        let unpublished = self.unpublished.clone();
        self.then(move || {
            unpublished
                .borrow_mut()
                .get_or_insert_with(|| "a document mutation did not reach the broker".into());
        });
    }

    /// Ends once every document asked so far is made: what waits for it waits for nothing asked
    /// later.
    fn documents_before(&self) -> impl std::future::Future<Output = ()> + 'static {
        let wait = (self.queued.get() != 0).then(|| {
            let (done, wait) = tokio::sync::oneshot::channel();
            self.send(QueuedJob::Drained(done));
            wait
        });
        async move {
            if let Some(wait) = wait
                && wait.await.is_err()
            {
                // The queue ended with its connection, and nothing left in it is made now.
                tracing::debug!("collab: the documents ended before they were made");
            }
        }
    }

    /// The queue's task lives as long as the queue unless a document's write panicked: what is
    /// asked after that is never made, which the next barrier reports.
    fn send(&self, job: QueuedJob) {
        if self.jobs.send(job).is_err() {
            tracing::error!("collab: the document queue stopped");
            self.unpublished
                .borrow_mut()
                .get_or_insert_with(|| "the document queue stopped".into());
        }
    }

    /// Make what is queued, then end.
    async fn close(self) {
        drop(self.jobs);
        if let Err(error) = self.task.await {
            tracing::error!(%error, "collab: the document queue stopped before its end");
        }
    }
}

/// Make one document publication on `route`, once the route may publish.
/// Every failure is recorded on the bridge before this returns.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn publish_document(
    route: &DocumentRoute,
    request: CollabRequest,
    inbound_tx: &InboundBridge,
    role: RouteRole,
) -> bool {
    match wait_for_document_publication(route, &inbound_tx.state, role).await {
        PublicationWait::Open => {}
        PublicationWait::Stopped => return false,
        // A document beside the app's own can wait on another device (it
        // comes from one that holds it): only that document waits, and its
        // owner sends it whole once the route opens.
        PublicationWait::HeldBack(why) => {
            tracing::warn!(%why, "collab: a document's route is not open to publish to");
            inbound_tx.state.route_unpublished(route.spec.channel_id());
            return false;
        }
        PublicationWait::Never(why) => {
            inbound_tx
                .state
                .publication_failed("queued document publication", why, true);
            return false;
        }
    }
    let CollabRequest::Document { mutation, commit } = request else {
        return true;
    };
    record_sync::write(
        &route.channel,
        &route.spec,
        &route.frontier,
        &mutation,
        commit,
        &inbound_tx.state,
    )
    .await
    .is_ok()
}

/// Bridge content arriving for `channel`'s record into
/// [`CollabEvent::DocumentContent`] on `inbound_tx`. A host that keeps no
/// record content refuses the subscription, and its apps keep their content
/// to themselves.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn spawn_content_stream(
    channel: &runtime_collab::RecordHandle,
    route: RouteSpec,
    inbound_tx: &InboundBridge,
) {
    let Ok(stream) = channel.subscribe_blobs().await else {
        return;
    };
    super::document_content::ContentLink::of(&route).serve();
    let inbound_tx = inbound_tx.clone();
    tokio::task::spawn_local(async move {
        while let Ok(event) = stream.read().await {
            let state = match event.state {
                tilo_content::ContentState::Resolved => None,
                state => Some(state),
            };
            let event = match state {
                None => CollabEvent::DocumentContent {
                    route: route.clone(),
                    hash: event.hash,
                    bytes: event.bytes,
                },
                Some(state) => CollabEvent::DocumentContentState {
                    route: route.clone(),
                    hash: event.hash,
                    state,
                },
            };
            if !inbound_tx.send_document(event).await {
                break;
            }
        }
    });
}

/// Bridge `channel`'s permissions, apps and presence context stream into
/// [`CollabEvent::Context`] on `inbound_tx`. Who the workspace's members are
/// is its `workspace/members` resource, which a window reads through the
/// store: the context never carries a member list.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn spawn_context_stream(
    channel: &runtime_collab::RecordHandle,
    record_changed: Option<std::rc::Rc<tokio::sync::Notify>>,
    inbound_tx: &InboundBridge,
) {
    if let Ok(stream) = channel.subscribe_context().await {
        let tx = inbound_tx.clone();
        tokio::task::spawn_local(async move {
            while let Ok(context) = stream.read().await {
                if let Some((member, frame)) = context.heard {
                    if let Some(event) = heard_event(member, frame)
                        && !tx.send_presence(event)
                    {
                        return;
                    }
                    continue;
                }
                if context.record_changed {
                    // Notices that come while a read is out are one more read.
                    if let Some(changed) = record_changed.as_ref() {
                        changed.notify_one();
                    }
                    continue;
                }
                if let Some(peer_id) = context.follow_changed {
                    if !tx
                        .send_durable(CollabEvent::FollowChanged { peer_id })
                        .await
                    {
                        return;
                    }
                    continue;
                }
                if let Some(message) = context.handoff {
                    if let Some(request) = super::handoff::HandoffRequest::decode(&message) {
                        if !tx.send_durable(CollabEvent::Handoff { request }).await {
                            return;
                        }
                    } else {
                        tracing::warn!("collab: malformed handoff request dropped");
                    }
                    continue;
                }
                if !context.resources_arrived.is_empty() {
                    if !tx
                        .send_durable(CollabEvent::ResourcesArrived {
                            records: context.resources_arrived,
                        })
                        .await
                    {
                        return;
                    }
                    continue;
                }
                if !context.records_moved.is_empty() {
                    if !tx
                        .send_durable(CollabEvent::RecordsMoved {
                            records: context.records_moved,
                        })
                        .await
                    {
                        return;
                    }
                    continue;
                }
                if !tx
                    .send_durable(CollabEvent::Context {
                        permissions: context.permissions,
                        apps: context.apps,
                    })
                    .await
                {
                    return;
                }
            }
            // The workspace's word on who belongs is its members' resource, and a window that
            // reaches it through the store reads it itself: losing this connection withdraws
            // the permissions and app names it carried and nothing else.
            let _ = tx
                .send_durable(CollabEvent::Context {
                    permissions: Vec::new(),
                    apps: Vec::new(),
                })
                .await;
        });
    }
}

/// The delivery turns of an accepted invocation's document owner routes,
/// held until the owner takes it, so no read withdraws the document it is
/// delivered against.
#[derive(Debug)]
struct NativeInvocationTurn {
    permits: Vec<tokio::sync::OwnedSemaphorePermit>,
}

/// Wait until every document owner route of `key` is current, and take their
/// delivery turns. The route took this invocation only once it was current
/// ([`take_invocations_once_current`]); a read catching up since is waited
/// for, as long as it takes. It fails, saying why, only when the document
/// was replaced or one of its routes will not become current.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn native_invocation_delivery_turn(
    key: &str,
    state: &BridgeState,
) -> Result<Option<NativeInvocationTurn>, String> {
    let Some(generation) = state.document_reads.delivery_generation(key) else {
        return Ok(None);
    };
    loop {
        // Enabled before the checks: a change between them still wakes it.
        let changed = state.document_reads.reader_wake();
        let owners = state.document_reads.document_owner_routes(key);
        if let Some(why) = owners
            .iter()
            .find_map(|owner| state.document_reads.unreadable(owner))
        {
            return Err(format!("the action's document cannot be read: {why}"));
        }
        if !state.is_healthy() || !state.document_reads.current(key, &generation) {
            return Err("original invocation document ownership was retired".into());
        }
        let mut permits = Vec::new();
        for owner in &owners {
            let semaphore = state.document_reads.delivery_turn(owner)?;
            permits.push(
                semaphore
                    .acquire_owned()
                    .await
                    .map_err(|_| "original invocation delivery turn closed")?,
            );
        }
        if !state.is_healthy() || !state.document_reads.current(key, &generation) {
            return Err("original invocation document ownership was retired".into());
        }
        if state.document_reads.document_owner_routes(key) == owners
            && owners
                .iter()
                .all(|owner| state.document_reads.publishable(owner))
        {
            return Ok(Some(NativeInvocationTurn { permits }));
        }
        drop(permits);
        changed.await;
    }
}

// This existing call rechecks the original route's current read
// ownership and exact pending job. A waited delivery cannot reuse stale authority.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn recheck_native_invocation(
    channel: &runtime_collab::RecordHandle,
    invocation: &runtime_collab::Invocation,
) -> Result<bool, String> {
    if !channel
        .invocation_cancellation(invocation.id)
        .await
        .map_err(|error| error.to_string())?
    {
        return Ok(true);
    }
    let update = tilo_actions::InvocationUpdate::Cancelled {
        invocation: tilo_actions::InvocationId(Uuid::from_bytes(invocation.invocation_uuid)),
        message: None,
    };
    let wire = serde_json::to_string(&update).map_err(|error| error.to_string())?;
    match channel.update_invocation(invocation.id, &wire).await {
        Ok(()) => {}
        // The peer will not take this invocation's cancellation, which is
        // about this invocation; a lost call leaves its outcome unknown.
        Err(error) if refused_by_peer(&error) => tracing::warn!(
            %error,
            id = invocation.id,
            "collab: the broker refused this invocation cancellation; the bridge stays open"
        ),
        Err(error) => return Err(error.to_string()),
    }
    Ok(false)
}

/// The code an invocation fails with when the app never took it: its document
/// was replaced, or cannot be read for it to be delivered against.
pub(crate) const UNDELIVERED_INVOCATION: &str = "action_not_delivered";

/// Answer `invocation`, which the app never took (`why`), with its failure:
/// nothing ran, so its caller is told it failed rather than waiting for an
/// answer that will not come. The broker refusing the failure is about this
/// invocation only; a call whose delivery is unknown is the error.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn fail_undelivered_invocation(
    channel: &runtime_collab::RecordHandle,
    invocation: &runtime_collab::Invocation,
    why: &str,
) -> Result<(), String> {
    tracing::warn!(
        id = invocation.id,
        %why,
        "collab: an accepted invocation did not reach the app; it fails and nothing ran"
    );
    let failed = tilo_actions::InvocationUpdate::Failed {
        invocation: tilo_actions::InvocationId(Uuid::from_bytes(invocation.invocation_uuid)),
        error: tilo_actions::ActionFailure {
            code: UNDELIVERED_INVOCATION.into(),
            message: format!("the app did not take this action, so nothing ran: {why}"),
            details: None,
            retryable: true,
        },
    };
    let wire = serde_json::to_string(&failed).map_err(|error| error.to_string())?;
    match channel.update_invocation(invocation.id, &wire).await {
        Ok(()) => Ok(()),
        Err(error) if refused_by_peer(&error) => {
            tracing::warn!(
                %error,
                id = invocation.id,
                "collab: the broker refused this invocation's failure; the bridge stays open"
            );
            Ok(())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
/// The invocation streams of one connection's routes, read until the broker
/// ends them.
#[derive(Default)]
struct InvocationFeeds {
    /// Each stream still read, by the number it was opened under.
    open: std::collections::HashMap<u64, runtime_collab::InvocationStream>,
    next: u64,
    /// The owner asked for no more invocations: every stream is finished,
    /// a stream opened later included.
    stopping: bool,
}

impl InvocationFeeds {
    /// Ask the broker to end every stream once it has handed over what it
    /// holds, and every stream opened from now on as soon as it opens.
    fn stop(&mut self) {
        self.stopping = true;
        for stream in self.open.values() {
            stream.finish();
        }
    }

    /// Take invocations again: the streams [`Self::stop`] ended are replaced
    /// by the ones the connection's joined routes subscribe to next.
    fn resume(&mut self) {
        self.stopping = false;
    }

    /// Whether every stream ended after the owner asked for no more.
    fn stopped(&self) -> bool {
        self.stopping && self.open.is_empty()
    }
}

/// One invocation stream being read; it stops counting as open when dropped,
/// after its reader queued the last invocation it handed over.
struct OpenInvocationFeed {
    state: BridgeState,
    number: u64,
}

impl OpenInvocationFeed {
    fn open(state: &BridgeState, stream: &runtime_collab::InvocationStream) -> Self {
        let mut held = state.invocation_feeds.lock_recover();
        let number = held.next;
        held.next += 1;
        if held.stopping {
            stream.finish();
        }
        held.open.insert(number, stream.clone());
        drop(held);
        Self {
            state: state.clone(),
            number,
        }
    }
}

impl Drop for OpenInvocationFeed {
    fn drop(&mut self) {
        let mut feeds = self.state.invocation_feeds.lock_recover();
        feeds.open.remove(&self.number);
        let stopped = feeds.stopped();
        drop(feeds);
        if stopped {
            self.state.notify_events();
        }
    }
}

/// Take `spec`'s invocations once its route is current: its history read
/// and merged, so the app can publish what an action changes. Until then the
/// broker holds each invocation for an instance that can answer it, this one
/// once it is current, rather than handing it to one that cannot. A route
/// that will not become current takes none, and says why.
fn take_invocations_once_current(
    channel: runtime_collab::RecordHandle,
    spec: RouteSpec,
    inbound_tx: InboundBridge,
) {
    tokio::task::spawn_local(async move {
        let key = spec.channel_id();
        let state = &inbound_tx.state;
        loop {
            // Enabled before the checks: a change between them still wakes it.
            let changed = state.document_reads.reader_wake();
            if !state.is_healthy() || state.invocation_feeds.lock_recover().stopping {
                return;
            }
            if state.document_reads.publishable(&key) {
                break;
            }
            if let Some(why) = state.document_reads.unreadable(&key) {
                tracing::warn!(route = %key, %why, "collab: this route takes no invocations");
                return;
            }
            changed.await;
        }
        spawn_invocation_stream(&channel, &spec, &inbound_tx).await;
    });
}

async fn spawn_invocation_stream(
    channel: &runtime_collab::RecordHandle,
    spec: &RouteSpec,
    inbound_tx: &InboundBridge,
) {
    if let Ok(stream) = channel.subscribe_stable_invocations().await {
        let tx = inbound_tx.clone();
        let connection = channel.clone();
        let key = spec.channel_id();
        let open = OpenInvocationFeed::open(&inbound_tx.state, &stream);
        tokio::task::spawn_local(async move {
            // Counted as open until the last invocation it handed over is queued.
            let _open = open;
            while let Ok(invocation) = stream.read().await {
                // Bound to the document current on arrival: if the App
                // replaces it before dispatch, the job is refused, never run
                // in the replacement.
                let owner = tx.state.document_reads.delivery_owner(&key);
                let turn = match native_invocation_delivery_turn(&key, &tx.state).await {
                    Ok(turn) => turn,
                    // The app never took this invocation: it fails, saying
                    // why, and the stream goes on to the next. Only a failure
                    // the broker may or may not have kept leaves its outcome
                    // unknown, which stops collaboration.
                    Err(error) => {
                        match fail_undelivered_invocation(&connection, &invocation, &error).await {
                            Ok(()) => continue,
                            Err(lost) => {
                                tx.state
                                    .fail_closed("native invocation capture; outcome unknown");
                                tracing::warn!(
                                    %error,
                                    %lost,
                                    "accepted invocation retains unknown outcome"
                                );
                                break;
                            }
                        }
                    }
                };
                if turn.is_some() {
                    match recheck_native_invocation(&connection, &invocation).await {
                        Ok(true) => {}
                        Ok(false) => continue,
                        result => {
                            tx.state
                                .fail_closed("native invocation authority; outcome unknown");
                            tracing::warn!(?result, "accepted invocation authority unavailable");
                            break;
                        }
                    }
                }
                let id = invocation.id;
                let mut context = parse_invocation_context(id, &invocation.context_json);
                // What the person typed answering the call's ask rides beside its context, and
                // joins the approve the app's handler reads only here, in memory.
                if let Some(approval) = context
                    .as_mut()
                    .and_then(|context| context.approval.as_mut())
                {
                    approval.typed = invocation.typed.0;
                }
                if !tx
                    .send_durable_turn(
                        CollabEvent::Invocation {
                            id,
                            invocation: tilo_actions::InvocationId(uuid::Uuid::from_bytes(
                                invocation.invocation_uuid,
                            )),
                            resource: invocation.resource,
                            action: invocation.action,
                            argument: invocation.argument,
                            actor: invocation.actor,
                            context: context.map(Box::new),
                            role: invocation.role,
                        },
                        Some(EventTurn::Invocation(
                            turn.map(|turn| turn.permits).unwrap_or_default(),
                            owner,
                        )),
                    )
                    .await
                {
                    break;
                }
                let cancellation_tx = tx.clone();
                let watch = connection.clone();
                tokio::task::spawn_local(async move {
                    loop {
                        tokio::time::sleep(crate::time::Duration::from_millis(100)).await;
                        match watch.invocation_cancellation(id).await {
                            Ok(false) => {}
                            Ok(true) => {
                                let _ = cancellation_tx
                                    .send_durable(CollabEvent::InvocationCancellation { id })
                                    .await;
                                break;
                            }
                            // The broker removes terminal invocations, so an
                            // unknown-id error is also the watcher stop signal.
                            Err(_) => break,
                        }
                    }
                });
            }
        });
    }
}

/// The primary route's live-activity capability and the task following the
/// controls pressed on it.
struct LiveActivityLink {
    handle: runtime_collab::LiveActivityHandle,
    follower: tokio::task::JoinHandle<()>,
}

impl Drop for LiveActivityLink {
    fn drop(&mut self) {
        self.follower.abort();
    }
}

impl LiveActivityLink {
    /// The show of the app's activity, if it changed since it was last sent or `resend` asks
    /// for it again after a join: taken now, sent on the lane that runs it.
    fn show_unsent(&self, resend: bool) -> Option<impl std::future::Future<Output = ()> + 'static> {
        let unsent = super::channel_live_activity::take_unsent(resend)?;
        let handle = self.handle.clone();
        Some(async move {
            if let Err(error) = handle.show(unsent.activity.as_ref()).await {
                tracing::warn!(%error, "live activity: the shell did not take it");
            }
        })
    }
}

/// Open the primary route's live activity and follow the controls pressed
/// on it, waking the owner on each.
fn link_live_activity(
    channel: &runtime_collab::RecordHandle,
    inbound_tx: &InboundBridge,
) -> Option<LiveActivityLink> {
    let handle = channel.live_activity();
    let follower = {
        let handle = handle.clone();
        let wake = inbound_tx.state.owner_wake.clone();
        tokio::task::spawn_local(async move {
            let mut after = 0;
            loop {
                match handle.controls(after).await {
                    Ok((serial, controls)) => {
                        after = serial;
                        super::channel_live_activity::received(controls);
                        wake.wake();
                    }
                    Err(error) => {
                        tracing::warn!(%error, "live activity: following its controls stopped");
                        break;
                    }
                }
            }
        })
    };
    Some(LiveActivityLink { handle, follower })
}

/// The primary route's settings capability, the task following it, and the
/// task sending the app's writes.
struct SettingsLink {
    handle: runtime_collab::AppSettingsHandle,
    settings: Arc<super::channel_settings::ChannelSettings>,
    follower: tokio::task::JoinHandle<()>,
    /// Sends the app's unsent writes, oldest first, each once the shell
    /// answered the one before it. The shell answers a write once it is
    /// stored, so the worker never waits on it: one task, woken by
    /// [`Self::flush`], keeps the writes in order.
    sender: tokio::task::JoinHandle<()>,
    send_wanted: Arc<tokio::sync::Notify>,
}

impl Drop for SettingsLink {
    fn drop(&mut self) {
        self.follower.abort();
        // A write it sent and the shell has not answered counts as refused
        // (`Unanswered`); the ones it has not sent yet are answered the same.
        self.sender.abort();
        self.settings.disconnected();
    }
}

fn settings_view(
    view: &runtime_collab::SettingsView,
) -> Result<(u64, serde_json::Map<String, serde_json::Value>), String> {
    match serde_json::from_slice(&view.document_json) {
        Ok(serde_json::Value::Object(document)) => Ok((view.revision, document)),
        _ => Err("the shell's settings view is not a JSON object".into()),
    }
}

impl SettingsLink {
    /// Have the link's sender send the app's unsent writes.
    fn flush(&self) {
        self.send_wanted.notify_one();
    }
}

/// Send `settings`' unsent writes over `handle`, oldest first, until none is
/// left, and show the shell's answers.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn send_settings(
    handle: &runtime_collab::AppSettingsHandle,
    settings: &super::channel_settings::ChannelSettings,
    wake: &crate::wake::WakeHandle,
) {
    loop {
        // Every taken write is answered, by the shell or as refused when
        // this task stops first.
        let outbox: Vec<_> = settings
            .take_outbox()
            .into_iter()
            .map(|write| (write, super::channel_settings::Unanswered::new(settings)))
            .collect();
        if outbox.is_empty() {
            return;
        }
        for ((section, values, action), unanswered) in outbox {
            let answer = match serde_json::to_vec(&values) {
                Ok(values) => handle
                    .update(&section, &values, action.as_deref())
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|view| settings_view(&view)),
                Err(error) => Err(error.to_string()),
            };
            if unanswered.answer(answer) {
                wake.wake();
            }
        }
    }
}

/// Register the owner's pull directory on `route`, counting the outcome
/// for [`BrokerTransport::action_directory_publication_counts`].
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn publish_directory(
    channel: runtime_collab::RecordHandle,
    requests: mpsc::SyncSender<ActionDirectoryRequest>,
    inbound_tx: InboundBridge,
) {
    let directory = directory_answerer(requests, inbound_tx.state.owner_wake.clone());
    if let Err(error) = channel.publish_action_directory(directory).await {
        inbound_tx
            .state
            .directory_rpc_failures
            .fetch_add(1, Ordering::AcqRel);
        tracing::warn!(%error, "collab: publishing pull resource/action directory failed");
    } else {
        inbound_tx
            .state
            .directory_rpc_successes
            .fetch_add(1, Ordering::AcqRel);
    }
    if inbound_tx
        .state
        .directory_observation_enabled
        .load(Ordering::Acquire)
    {
        inbound_tx.state.notify_events();
    }
}

/// Open the primary route's settings for the installed channel settings
/// and follow the shell's view of them, waking the owner on each change.
fn link_settings(
    channel: &runtime_collab::RecordHandle,
    inbound_tx: &InboundBridge,
) -> Option<SettingsLink> {
    let settings = super::channel_settings::installed()?;
    let handle = channel.settings();
    settings.linked();
    let follower = {
        let handle = handle.clone();
        let settings = Arc::clone(&settings);
        let wake = inbound_tx.state.owner_wake.clone();
        tokio::task::spawn_local(async move {
            let mut after = 0;
            loop {
                let view = match handle.read(after).await {
                    Ok(view) => view,
                    Err(error) => {
                        tracing::warn!(%error, "settings: following the shell's settings stopped");
                        settings.disconnected();
                        break;
                    }
                };
                after = view.revision;
                match settings_view(&view) {
                    Ok((revision, view)) => {
                        if settings.received(revision, view) {
                            wake.wake();
                        }
                    }
                    Err(error) => tracing::warn!(%error, "settings: ignoring a view"),
                }
            }
        })
    };
    let send_wanted = Arc::new(tokio::sync::Notify::new());
    let sender = {
        let handle = handle.clone();
        let settings = Arc::clone(&settings);
        let wake = inbound_tx.state.owner_wake.clone();
        let send_wanted = Arc::clone(&send_wanted);
        tokio::task::spawn_local(async move {
            loop {
                send_wanted.notified().await;
                send_settings(&handle, &settings, &wake).await;
            }
        })
    };
    Some(SettingsLink {
        handle,
        settings,
        follower,
        sender,
        send_wanted,
    })
}

fn parse_invocation_context(id: u64, json: &str) -> Option<tilo_actions::ActionContext> {
    if json.trim().is_empty() {
        return None;
    }
    match serde_json::from_str(json) {
        Ok(context) => Some(context),
        Err(error) => {
            tracing::warn!(%error, id, "collab: ignoring invalid invocation context");
            None
        }
    }
}

/// How a queued document's wait for its route ended.
enum PublicationWait {
    Open,
    /// A document beside the app's own is held back: its route will not
    /// open now (why), and its owner sends it whole once it does.
    HeldBack(String),
    /// The app's own route will not become current (why).
    Never(String),
    /// The bridge stopped meanwhile; the failure is recorded.
    Stopped,
}

/// Which route a request travels on: the app's own, whose history every
/// change builds on, or one record's beside it, whose failure is that
/// record's alone.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RouteRole {
    App,
    Record,
}

/// Keep the accepted request and its queue byte reservation on the worker
/// stack while the route's read catches up, as long as that takes. No later
/// barrier or command can overtake it. Reads proceed independently on this same
/// LocalSet. The wait ends early only when the route will not become current,
/// or the document beside the app's own has not reached this device, which may
/// take as long as the device holding it stays away. The app's own document
/// is waited for even then: nothing of the app publishes before it.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn wait_for_document_publication(
    route: &DocumentRoute,
    state: &BridgeState,
    role: RouteRole,
) -> PublicationWait {
    let key = route.spec.channel_id();
    loop {
        // Enabled before the checks: a change between them still wakes it.
        let changed = state.document_reads.reader_wake();
        if !state.is_healthy() {
            state.publication_failed(
                "queued document publication",
                "worker invalidated before admission",
                true,
            );
            return PublicationWait::Stopped;
        }
        if state.document_reads.publishable(&key) {
            return PublicationWait::Open;
        }
        let beside = role != RouteRole::App;
        match state.document_reads.unreadable(&key) {
            Some(why) if beside => return PublicationWait::HeldBack(why),
            Some(why) => return PublicationWait::Never(why),
            None => {}
        }
        if let Some(why) = state.document_reads.not_here(&key).filter(|_| beside) {
            return PublicationWait::HeldBack(why.to_owned());
        }
        #[cfg(test)]
        state.publication_hold_waits.fetch_add(1, Ordering::AcqRel);
        changed.await;
    }
}

/// Ask the identity service for `route`'s current keys. Returns whether
/// the route's state or keys changed.
#[allow(
    clippy::future_not_send,
    reason = "the route's key exchange runs only on the shovel LocalSet"
)]
async fn refresh_route_keys(route: &DocumentRoute, signer: &mut LocalSdkDocumentSigner) -> bool {
    let Ok(known) = route
        .encryption
        .lock()
        .map(|keys| keys.asks_identity_service().then(|| keys.generation()))
    else {
        return false;
    };
    let Some(generation) = known else {
        return false;
    };
    match signer {
        LocalSdkDocumentSigner::Inherited(SdkDocumentSigner::Certified(identity)) => {
            let query = KeyQuery::of(route, generation);
            let mut fetched = certified_channel_keys(std::sync::Arc::clone(identity), vec![query])
                .await
                .into_iter();
            fetched
                .next()
                .is_some_and(|(_, _, reply)| update_route_keys(route, reply, generation))
        }
        LocalSdkDocumentSigner::Inherited(SdkDocumentSigner::Harness(Some(keys))) => {
            let query = KeyQuery::of(route, generation);
            let mut fetched = endpoint_channel_keys(std::sync::Arc::clone(keys), vec![query])
                .await
                .into_iter();
            fetched
                .next()
                .is_some_and(|(_, _, reply)| update_route_keys(route, reply, generation))
        }
        LocalSdkDocumentSigner::Inherited(SdkDocumentSigner::Harness(None)) => false,
    }
}

/// The log target of every round of key questions an endpoint starts: what
/// tells an idle desktop that keeps asking from one that asks as it backs off.
const KEY_ROUNDS: &str = "tilo::collab::key_rounds";

/// Start a round of key questions for the routes `round` names. A certified
/// service is asked off this thread and the round is
/// returned to be awaited alongside the loop.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn refresh_keys(
    routes: &std::collections::HashMap<String, SdkRoute>,
    signer: &mut LocalSdkDocumentSigner,
    inbound_tx: &InboundBridge,
    round: &KeyRound,
) -> Option<KeyFetch> {
    let keys: EndpointChannelKeys = match signer {
        LocalSdkDocumentSigner::Inherited(SdkDocumentSigner::Certified(identity)) => {
            let identity = std::sync::Arc::clone(identity);
            std::sync::Arc::new(
                move |workspace_id: &str, app_id: &str, document_id: &str, generation: u64| {
                    identity.group_keys(workspace_id, app_id, document_id, generation)
                },
            )
        }
        LocalSdkDocumentSigner::Inherited(SdkDocumentSigner::Harness(Some(keys))) => {
            std::sync::Arc::clone(keys)
        }
        _ => {
            tracing::debug!(target: KEY_ROUNDS, "collab: asking the host for channel keys");
            Box::pin(refresh_all_route_keys(routes, signer, inbound_tx, round)).await;
            return None;
        }
    };
    let queries: Vec<KeyQuery> = routes
        .iter()
        .filter_map(|(key, route)| {
            let keys = route.encryption.lock().ok()?;
            round
                .asks(key, &keys)
                .then(|| KeyQuery::of(route, keys.generation()))
        })
        .collect();
    if queries.is_empty() {
        return None;
    }
    tracing::debug!(
        target: KEY_ROUNDS,
        routes = queries.len(),
        "collab: asking the identity service for channel keys"
    );
    Some(Box::pin(endpoint_channel_keys(keys, queries)))
}

/// Take a finished round's answers, and tell the app what each route's
/// access became. Returns whether any route's state or keys changed.
fn apply_fetched_keys(
    routes: &std::collections::HashMap<String, SdkRoute>,
    fetched: FetchedKeys,
    inbound_tx: &InboundBridge,
) -> bool {
    let mut changed = false;
    for (key, asked, reply) in fetched {
        let Some(route) = routes.get(&key) else {
            continue;
        };
        // A resend refreshed the route while the round was out: its answer
        // is newer than this one.
        if route
            .encryption
            .lock()
            .is_ok_and(|keys| keys.generation() == asked)
        {
            changed |= update_route_keys(route, reply, asked);
        }
        if !report_key_access(route, inbound_tx) {
            return changed;
        }
    }
    changed
}

/// Tell the app what `route`'s access became, once per change. `false` once
/// the app side is gone.
fn report_key_access(route: &SdkRoute, inbound_tx: &InboundBridge) -> bool {
    let state = route
        .encryption
        .lock()
        .ok()
        .and_then(|mut keys| keys.take_state_change());
    state.is_none_or(|state| {
        inbound_tx.send_reply(CollabEvent::KeyAccess {
            route: route.spec.clone(),
            state,
        })
    })
}

/// Bring the keys of the routes `round` names up to date, and report access
/// changes to the app.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn refresh_all_route_keys(
    routes: &std::collections::HashMap<String, SdkRoute>,
    signer: &mut LocalSdkDocumentSigner,
    inbound_tx: &InboundBridge,
    round: &KeyRound,
) {
    for (key, route) in routes {
        if route
            .encryption
            .lock()
            .is_ok_and(|keys| round.asks(key, &keys))
        {
            refresh_route_keys(route, signer).await;
        }
        if !report_key_access(route, inbound_tx) {
            return;
        }
    }
}

/// How the host's asks of an application's pull directory are answered: a
/// one-shot request to the App's main-thread pump below. It deliberately
/// holds no `Widget`, `App`, or document reference.
fn directory_answerer(
    requests: mpsc::SyncSender<ActionDirectoryRequest>,
    owner: crate::wake::WakeHandle,
) -> runtime_collab::wire::client::Answerer {
    use runtime_collab::wire::{Answer, Ask};
    std::sync::Arc::new(move |ask: Ask| {
        let requests = requests.clone();
        let owner = owner.clone();
        Box::pin(async move {
            match ask {
                Ask::Query { query, .. } => {
                    let (reply, response) = tokio::sync::oneshot::channel();
                    submit_directory_request(
                        &requests,
                        &owner,
                        ActionDirectoryRequest::Query { query, reply },
                    )
                    .map_err(|_| runtime_collab::BUSY.to_owned())?;
                    // Answered on the owner's next turn, however long its
                    // current one runs (a heavy action or frame): a busy app
                    // is not a gone one. The asker owns the deadline. A
                    // stopped owner drops `reply`.
                    let page = response
                        .await
                        .map_err(|_| runtime_collab::PUBLISHING.to_owned())?;
                    serde_json::to_string(&page)
                        .map(Answer::Page)
                        .map_err(|error| error.to_string())
                }
                Ask::Resolve {
                    revision,
                    resource,
                    action,
                    local_document,
                    ..
                } => {
                    let (reply, response) = tokio::sync::oneshot::channel();
                    let request = if local_document {
                        ActionDirectoryRequest::ResolveLocalDocumentAction {
                            revision,
                            resource,
                            action,
                            reply,
                        }
                    } else {
                        ActionDirectoryRequest::Resolve {
                            revision,
                            resource,
                            action,
                            reply,
                        }
                    };
                    let resolution =
                        if submit_directory_request(&requests, &owner, request).is_err() {
                            directory_unavailable()
                        } else {
                            // As for a query: the asker's deadline, not one of ours.
                            response.await.unwrap_or_else(|_| directory_unavailable())
                        };
                    serde_json::to_string(&resolution)
                        .map(Answer::Resolution)
                        .map_err(|error| error.to_string())
                }
            }
        })
    })
}

/// Queue one request for the App's pump and wake it: an idle owner sleeps
/// until an event arrives, and nothing else announces this one.
fn submit_directory_request(
    requests: &mpsc::SyncSender<ActionDirectoryRequest>,
    owner: &crate::wake::WakeHandle,
    request: ActionDirectoryRequest,
) -> Result<(), mpsc::TrySendError<ActionDirectoryRequest>> {
    requests.try_send(request)?;
    owner.notify_events();
    Ok(())
}

fn directory_unavailable() -> runtime_collab::ActionDirectoryResolution {
    runtime_collab::ActionDirectoryResolution::Unavailable
}

/// The lanes requests that wait for the workspace run on beside the shovel's loop. Each keeps
/// the order its requests came in, which is all the order they owe: none owes an answer to the
/// app's store commands, so none keeps the commands queued behind it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Lane {
    /// Changes to the actions the app offers: each delta builds on the one before it.
    Offered,
    /// Invocation updates and the effect receipts they follow, in the order the app made them.
    Updates,
    /// The app's action directory, sent again on each join of its route.
    Directory,
    /// Reads, watches and actions of the session's published resources.
    Published,
    /// The app's live activity: a newer one never lands before an older one.
    Activity,
    /// The app's private service requests to its session.
    ServiceSession,
    /// Display requests through the app's settings.
    Display,
    /// Remote actions: each goes out after the one before it, so a cancel follows its invoke.
    RemoteActions,
    /// External moderation commands.
    Moderation,
    /// Record content offered or asked for.
    Content,
    /// Continuation and handoff reports: a clear follows the report it clears.
    Continuation,
    /// Barriers, each answered once the documents and the lanes' work before it are done.
    Barriers,
}

/// The tail of each [`Lane`]: the last work carried on it.
#[derive(Default)]
struct Chains {
    tails: std::collections::HashMap<Lane, tokio::task::JoinHandle<()>>,
}

impl Chains {
    /// Carry `work` beside the loop on `lane`, once the lane's work before it is done and
    /// `documents` (the documents asked before it) are made. A connection a document ended
    /// sends nothing queued after that document, an invocation's outcome least of all.
    fn carry(
        &mut self,
        lane: Lane,
        documents: impl std::future::Future<Output = ()> + 'static,
        state: &BridgeState,
        work: impl std::future::Future<Output = ()> + 'static,
    ) {
        let previous = self.tails.remove(&lane);
        let state = state.clone();
        self.tails.insert(
            lane,
            tokio::task::spawn_local(async move {
                // Work that panicked ends there; the lane goes on with what came after it.
                if let Some(previous) = previous
                    && let Err(error) = previous.await
                {
                    tracing::error!(?lane, %error, "collab: a lane's work stopped");
                }
                documents.await;
                if state.is_healthy() {
                    work.await;
                }
            }),
        );
    }

    /// Ends once the work carried on every lane so far is done.
    fn reached(&mut self, state: &BridgeState) -> impl std::future::Future<Output = ()> + 'static {
        let lanes: Vec<Lane> = self.tails.keys().copied().collect();
        let marks: Vec<_> = lanes
            .into_iter()
            .map(|lane| {
                let (reached, mark) = tokio::sync::oneshot::channel();
                self.carry(lane, std::future::ready(()), state, async move {
                    if reached.send(()).is_err() {
                        tracing::trace!("collab: nothing waits for the lane any more");
                    }
                });
                mark
            })
            .collect();
        async move {
            for mark in marks {
                // A lane on a connection a document ended carries nothing more: there is
                // nothing left on it to wait for.
                if mark.await.is_err() {
                    tracing::trace!("collab: a lane stopped before its work was done");
                }
            }
        }
    }

    /// Wait for the last work of each lane before the connection ends.
    async fn settle(&mut self) {
        for (lane, task) in self.tails.drain() {
            if let Err(error) = task.await {
                tracing::error!(?lane, %error, "collab: a lane's work stopped");
            }
        }
    }
}

/// Run `work` beside the loop when it would wait: a request the app's store reads do not wait on
/// goes on in a task of its own if it is not answered at once, so the commands queued behind it
/// are dispatched as they come.
async fn carry_beside(work: impl std::future::Future<Output = ()> + 'static) {
    let mut work = Box::pin(work);
    let first =
        std::future::poll_fn(|context| std::task::Poll::Ready(work.as_mut().poll(context))).await;
    if first.is_pending() {
        tokio::task::spawn_local(work);
    }
}

/// Start `round_trip` in the order it was asked, and answer it beside the connection's other
/// traffic: polled once here, so its call goes out now, then left to finish on the shovel's
/// `LocalSet` if it waits.
async fn answer_beside<T: 'static>(
    round_trip: impl std::future::Future<Output = T> + 'static,
    inbound_tx: &InboundBridge,
    event: impl FnOnce(T) -> CollabEvent + 'static,
) {
    let mut round_trip = Box::pin(round_trip);
    let first =
        std::future::poll_fn(|context| std::task::Poll::Ready(round_trip.as_mut().poll(context)))
            .await;
    match first {
        std::task::Poll::Ready(result) => {
            let _ = inbound_tx.send_reply(event(result));
        }
        std::task::Poll::Pending => {
            let inbound = inbound_tx.clone();
            tokio::task::spawn_local(async move {
                let _ = inbound.send_reply(event(round_trip.await));
            });
        }
    }
}

#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
#[allow(
    clippy::too_many_lines,
    reason = "the request variants share one ordered dispatch boundary onto the SDK route"
)]
async fn dispatch_sdk_request(
    route: &SdkRoute,
    request: CollabRequest,
    queue: &DocumentQueue,
    inbound_tx: &InboundBridge,
    role: RouteRole,
    reservation: ByteReservation,
    chains: &mut Chains,
) -> bool {
    let state = &inbound_tx.state;
    let channel = route.channel.clone();
    match request {
        CollabRequest::ExternalModeration {
            command,
            on_behalf_of,
            reply,
        } => {
            chains.carry(
                Lane::Moderation,
                queue.documents_before(),
                state,
                async move {
                    super::external_moderation::execute(&channel, &command, on_behalf_of, &reply)
                        .await;
                },
            );
        }
        // Nothing to act on: a hello carries none, and Nearby Send is the device daemon's own
        // resource, so a request from an earlier build names nothing here and is left unanswered.
        CollabRequest::Hello { .. } => {}
        request @ CollabRequest::Document { .. } => {
            queue.publish(route, request, role, reservation);
        }
        CollabRequest::OfferContent { hash, bytes } => {
            chains.carry(
                Lane::Content,
                queue.documents_before(),
                state,
                carry_beside(async move {
                    if let Err(error) = channel.offer_blob(&hash, &bytes).await {
                        tracing::warn!(%error, %hash, "collab: offering record content failed");
                    }
                }),
            );
        }
        CollabRequest::WantContent { hash } => {
            chains.carry(
                Lane::Content,
                queue.documents_before(),
                state,
                carry_beside(async move {
                    if let Err(error) = channel.want_blob(&hash).await {
                        tracing::warn!(%error, %hash, "collab: asking for record content failed");
                    }
                }),
            );
        }
        CollabRequest::PublishActionSurface { delta } => {
            let failed = state.clone();
            chains.carry(
                Lane::Offered,
                queue.documents_before(),
                state,
                async move {
                    if let Err(error) = channel.publish_action_surface(&delta).await {
                        tracing::warn!(%error, "collab: publishing resource/action surface failed; republishing");
                        failed.action_surface_failed.store(true, Ordering::Release);
                        failed.notify_events();
                    }
                },
            );
        }
        CollabRequest::ReportContinuation {
            schema_version,
            metadata,
        } => {
            chains.carry(
                Lane::Continuation,
                queue.documents_before(),
                state,
                carry_beside(async move {
                    if let Err(error) = channel.report_continuation(schema_version, &metadata).await
                    {
                        tracing::warn!(%error, "collab: reporting continuation metadata failed");
                    }
                }),
            );
        }
        CollabRequest::ClearContinuation => {
            chains.carry(
                Lane::Continuation,
                queue.documents_before(),
                state,
                carry_beside(async move {
                    if let Err(error) = channel.clear_continuation().await {
                        tracing::warn!(%error, "collab: clearing continuation metadata failed");
                    }
                }),
            );
        }
        CollabRequest::ReportHandoff { message } => {
            chains.carry(
                Lane::Continuation,
                queue.documents_before(),
                state,
                carry_beside(async move {
                    if let Err(error) = channel.handoff(&message).await {
                        tracing::warn!(%error, "collab: reporting a handoff step failed");
                    }
                }),
            );
        }
        CollabRequest::PublishSearchIndex { delta_json } => {
            carry_beside(async move {
                if let Err(error) = channel.publish_search_index(&delta_json).await {
                    tracing::warn!(%error, "collab: publishing search index entries failed");
                }
            })
            .await;
        }
        CollabRequest::ResourceCommand {
            request_id,
            command,
        } => {
            // One command never waits for the one before it: each is sent as it comes and its
            // answer goes back when it arrives, so a frame's reads all ask in one pass.
            answer_beside(
                async move {
                    let began = crate::time::now();
                    let result = channel
                        .resource_command(&command)
                        .await
                        .map_err(|error| error.to_string());
                    let took = began.elapsed();
                    if took >= SLOW_RESOURCE_COMMAND {
                        tracing::info!(
                            request_id,
                            took_ms = took.as_millis(),
                            "collab: the store took long over a resource command"
                        );
                    }
                    result
                },
                inbound_tx,
                move |result| CollabEvent::ResourceCommandResult { request_id, result },
            )
            .await;
        }
        CollabRequest::UpdateInvocation { id, update } => {
            let failed = state.clone();
            chains.carry(Lane::Updates, queue.documents_before(), state, async move {
                let state = failed;
                let Ok(json) = serde_json::to_string(&update) else {
                    tracing::warn!(id, "collab: encoding action update failed");
                    state.fail_closed("invocation update encoding");
                    return;
                };
                if let Err(error) = channel.update_invocation(id, &json).await {
                    // Broker-owned acceptance and rejected progress are not
                    // owner durability acknowledgments. A refusal is the
                    // peer's answer about this invocation alone, so the
                    // bridge stays open; a lost terminal may follow an effect
                    // and still stops subsequent outbound work.
                    if refused_by_peer(&error) {
                        if let Some(failed) = refused_answer::failure(id, &update, &error) {
                            let sent = channel.update_invocation(id, &failed).await;
                            refused_answer::followed(id, sent);
                        }
                    } else {
                        tracing::warn!(%error, id, "collab: updating action invocation failed");
                        if update.is_terminal() {
                            state.fail_closed_with_rpc_error(
                                "invocation update outcome unknown",
                                Some((id, &error)),
                            );
                        }
                    }
                }
            });
        }
        CollabRequest::ResourceLocalEffect { address, update } => {
            match serde_json::to_string(&update) {
                Ok(json) => {
                    let failed = state.clone();
                    chains.carry(Lane::Updates, queue.documents_before(), state, async move {
                        if let Err(error) = channel
                            .record_local_effect(&address.resource, &address.action, &json)
                            .await
                        {
                            tracing::warn!(%error, "collab: recording local effect receipt failed");
                            failed.fail_closed("effect receipt outcome unknown");
                        }
                    });
                }
                Err(error) => {
                    tracing::warn!(%error, "collab: encoding local effect receipt failed");
                    state.fail_closed("effect receipt encoding");
                }
            }
        }
        CollabRequest::RemoteAction { message, press } => {
            let inbound = inbound_tx.clone();
            chains.carry(
                Lane::RemoteActions,
                queue.documents_before(),
                state,
                async move {
                    if message.waits() {
                        // The host keeps this answer until the invocation moves: the lane goes
                        // on once it is sent, so a cancel right after its invoke still goes
                        // out after it.
                        answer_beside(
                            async move { remote_action_round_trip(&channel, message, press).await },
                            &inbound,
                            |message| CollabEvent::RemoteAction { message },
                        )
                        .await;
                    } else {
                        let answer = remote_action_round_trip(&channel, message, press).await;
                        let _ = inbound.send_reply(CollabEvent::RemoteAction { message: answer });
                    }
                },
            );
        }
        CollabRequest::ReportLocalDocumentAction { request_id, report } => {
            // Only the already authenticated route owns this call. In particular,
            // do not query the directory to rebase a stale captured revision.
            // The host resolves the report against this app's own directory,
            // answered on the app's next turn: awaited here, every report
            // and document change behind it would wait a turn each.
            answer_beside(
                async move {
                    tokio::time::timeout(
                        Duration::from_secs(4),
                        channel.admit_local_document_action(&report),
                    )
                    .await
                    .map_err(|_| {
                        runtime_collab::LocalDocumentActionError::Uncertain(
                            "local document report timed out; admission may be unknown".to_owned(),
                        )
                    })
                    .and_then(std::convert::identity)
                },
                inbound_tx,
                move |result| CollabEvent::LocalDocumentActionReported { request_id, result },
            )
            .await;
        }
    }
    true
}
/// Shared per-route key state: the content the record references is sealed
/// with it, and key refreshes update it.
type SharedRouteKeys = std::sync::Arc<std::sync::Mutex<super::route_keys::RouteKeys>>;

/// What `member` said in `frame`, as this app's views take it: `None` for the desktop's own word
/// and for a word that does not decode, which is logged with why.
fn heard_event(
    member: collab_types::MemberId,
    frame: collab_types::presence::Presence,
) -> Option<CollabEvent> {
    match CollabEvent::heard(member.clone(), frame) {
        Ok(event) => event,
        Err(error) => {
            tracing::warn!(%member, %error, "collab: refused a word that does not decode");
            None
        }
    }
}

// The tests, with the fake broker and the fixtures they stand up. The
// toolkit's own tests drive the manager through those fixtures
// (`test-support`); there the tests themselves are left out.
#[cfg(any(test, feature = "test-support"))]
#[path = "broker_tests.rs"]
mod tests;

/// The fake broker and the managers the toolkit's App-driven tests stand up
/// against it. Only for tests: nothing here is a native authority proof.
#[cfg(all(feature = "test-support", unix))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "fixtures for the toolkit's tests"
)]
pub mod test_support {
    use super::{CollabRequest, CollaborationManager, SdkConnectSource, tests};
    use std::os::fd::RawFd;
    use uuid::Uuid;

    pub use tests::{
        Captures, FakeBroker, SharedCaptures, eventually, stand_up_fake_broker, wake_channel,
    };

    /// A manager on the broker at `fd`, joined to `app`'s route in `workspace`.
    #[must_use]
    pub fn manager_on(fd: RawFd, app: &str, workspace: Uuid) -> CollaborationManager {
        CollaborationManager::from_sdk_fd_for_test(fd, app, workspace)
    }

    /// A manager on the broker at `fd`, joined as a native window to the
    /// route of `record` of `app` in `workspace`.
    ///
    /// # Panics
    /// When the route cannot be joined.
    #[must_use]
    pub fn manager_on_resource_route(
        fd: RawFd,
        app: String,
        workspace: Uuid,
        record: Option<String>,
    ) -> CollaborationManager {
        CollaborationManager::for_route_from(
            SdkConnectSource::Fd(fd),
            app,
            workspace,
            record,
            None,
            None,
            "person",
        )
        .expect("the record route joins")
    }

    /// A manager joined to the Browser's route in `cluster`: whether the route was admitted and
    /// the worker stayed healthy.
    pub fn ordinary_manager(
        cluster: Uuid,
    ) -> (
        CollaborationManager,
        SharedCaptures,
        std::thread::JoinHandle<()>,
        Result<(), runtime_portal::NotAvailable>,
        bool,
    ) {
        let (fd, captures, worker) = stand_up_fake_broker(FakeBroker::default());
        let sdk = CollaborationManager::spawn_sdk(
            SdkConnectSource::Fd(fd),
            Some(super::SdkJoinIdentity {
                member_kind: "person",
                signer: super::harness_document_signer(),
            }),
        )
        .unwrap();
        let mut manager = CollaborationManager::with_transport(Box::new(sdk));
        assert!(manager.send(CollabRequest::Hello {
            app_id: "so.tilo.browser".into(),
            cluster_id: cluster,
            record: None,
            resource_type: None,
            handle: None,
        }));
        let admission = manager.await_primary_route();
        let healthy = tests::broker_state(&manager).is_healthy();
        (manager, captures, worker, admission, healthy)
    }
}
