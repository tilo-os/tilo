#[allow(
    clippy::wildcard_imports,
    reason = "one part of the broker module: the shared state, its imports and the other parts reach this through the parent glob"
)]
use super::*;

/// A live application's pull-only directory.  Keeping the certified route
/// beside the capability makes every page/resolve check independent of a
/// stale eager `publishActions` snapshot.
#[derive(Clone)]
pub(super) struct RegisteredActionDirectory {
    pub(super) pagination: directory_pagination::DirectoryPagination,
    /// Certified publishing person, never a presence label or workspace role.
    pub(super) publishing_person: Option<String>,
    pub(super) app_id: String,
    pub(super) route: CrdtRoute,
    pub(super) directory: Rc<dyn wire::DirectorySource>,
    pub(super) registration: Rc<uuid::Uuid>,
}

/// Inert, enumerable route metadata for one connected pull directory.  It
/// contains no capability and disappears on disconnect, so shell search can
/// select a source without reaching into the broker `LocalSet`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_field_names,
    reason = "the four identifiers name four different values; the shared suffix says which kind each is"
)]
pub struct ActionDirectoryRoot {
    pub peer_id: u64,
    pub app_id: String,
    pub cluster_id: String,
    pub document_id: String,
}

/// A deterministic, inert page over the broker-retained directory root
/// projection.  Rebuilding the projection is a connect/disconnect operation;
/// palette keystrokes only clone the requested small page.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ActionDirectoryRootPage {
    pub roots: Vec<ActionDirectoryRoot>,
    pub next_after_peer: Option<u64>,
    pub generation: u64,
}

#[derive(Default)]
pub(super) struct ActionDirectoryRootSnapshot {
    pub(super) roots: Vec<ActionDirectoryRoot>,
    pub(super) generation: u64,
}

/// `LocalSet`-only ownership for Rc-backed application capabilities.  The
/// shared broker state deliberately stores neither this map nor its receiver:
/// shell/chrome worker threads must remain Send.
pub(super) struct LocalActionDirectoryRegistry {
    pub(super) directories: RefCell<HashMap<u64, RegisteredActionDirectory>>,
    pub(super) bridge_rx: RefCell<std::sync::mpsc::Receiver<ActionDirectoryBridgeRequest>>,
    pub(super) resolved_permits: Arc<tokio::sync::Semaphore>,
    /// Moves when an application publishes its directory, or publishes it again at a new
    /// revision: what an ask waiting for one wakes on rather than asking on a clock.
    published: tokio::sync::watch::Sender<u64>,
    /// Moves when a connection's directory registration is removed: an ask waiting on that
    /// directory hears its owner went away, and looks again for the one that stands now.
    removed: tokio::sync::watch::Sender<u64>,
}

/// What an ask hears when the connection that owns the directory it asks went away: the window
/// answered no more, and the app's call is refused there rather than waiting a hung owner out.
pub(super) const APP_DIRECTORY_GONE: &str = "the window that answers it closed";

impl LocalActionDirectoryRegistry {
    pub(super) fn new(bridge_rx: std::sync::mpsc::Receiver<ActionDirectoryBridgeRequest>) -> Self {
        let (published, _) = tokio::sync::watch::channel(0);
        let (removed, _) = tokio::sync::watch::channel(0);
        Self {
            directories: RefCell::new(HashMap::new()),
            bridge_rx: RefCell::new(bridge_rx),
            resolved_permits: Arc::new(tokio::sync::Semaphore::new(64)),
            published,
            removed,
        }
    }

    /// The moment a connection's directory is removed from now, and the removals already made:
    /// subscribe before looking for the directory, so a removal between the two is not missed.
    pub(super) fn removals(&self) -> tokio::sync::watch::Receiver<u64> {
        self.removed.subscribe()
    }

    /// Note that an application published its directory, or published it again: an ask that
    /// could not answer from the one before asks again now.
    pub(super) fn note_published(&self) {
        self.published
            .send_modify(|published| *published = published.wrapping_add(1));
    }

    /// The moment an application publishes its directory from now. Read before looking for the
    /// directory here, so a publication between the look and the wait is not missed.
    pub(super) fn republications(&self) -> tokio::sync::watch::Receiver<u64> {
        self.published.subscribe()
    }

    pub(super) fn registered(
        &self,
        peer_id: u64,
        cluster_id: &str,
    ) -> Result<RegisteredActionDirectory, BrokerError> {
        self.directories
            .borrow()
            .get(&peer_id)
            .filter(|entry| entry.route.cluster_id == cluster_id)
            .cloned()
            .ok_or_else(|| BrokerError::failed("unknown live application directory".into()))
    }

    /// The directory the connection `peer_id` published, whatever route it holds: what an
    /// invocation naming one of its rows asks when its surface moved on.
    pub(super) fn lookup(&self, peer_id: u64) -> Option<RegisteredActionDirectory> {
        self.directories.borrow().get(&peer_id).cloned()
    }

    pub(super) fn remove(&self, peer_id: u64) {
        // Dropping the removed directory handle can synchronously release a
        // connection lease and re-enter this idempotent cleanup. Release the
        // registry borrow before capability drop so the nested removal sees
        // an ordinary absent entry instead of panicking on RefCell reborrow.
        let removed = self.directories.borrow_mut().remove(&peer_id);
        drop(removed);
        // A registration put back between that removal and here is the one an ask goes to, and
        // every waiting ask looks again either way.
        self.removed
            .send_modify(|removed| *removed = removed.wrapping_add(1));
    }
}

/// Inert result returned from the broker `LocalSet` to shell chrome.  It never
/// carries a broker handle or widget reference across threads.
#[derive(Debug)]
pub enum ActionDirectoryBridgeResponse {
    Page(runtime_collab::ActionDirectoryPage),
    Resolution(runtime_collab::ActionDirectoryResolution),
}

/// A bounded bridge failure.  `Busy` is deliberate backpressure: palette
/// code must retain its last cached results rather than blocking a frame.
/// `Refused` is the directory's own word for why it could not answer, carried
/// so the caller is told it rather than a bare "unavailable".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionDirectoryBridgeError {
    Busy,
    InvalidRequest,
    TimedOut,
    Refused(String),
}

pub type ActionDirectoryBridgeReply =
    Result<ActionDirectoryBridgeResponse, ActionDirectoryBridgeError>;

/// Where a directory bridge answer goes: a remote-action
/// [`tilo_actions::remote::Pending`] completed on the broker `LocalSet` in the
/// same turn the owner answered.
pub(super) struct DirectoryReply(tilo_actions::remote::Completer<ActionDirectoryBridgeReply>);

impl DirectoryReply {
    /// `answer`, awaited for as long as this asker still wants it: the
    /// owning app answers on its next turn, and a turn running a heavy
    /// action or frame is busy, not gone. `Err(TimedOut)` once the asker's
    /// patience ran out, `Err(Refused)` once it stopped asking.
    pub(super) async fn awaited<T>(
        &self,
        answer: impl std::future::Future<Output = T>,
    ) -> Result<T, ActionDirectoryBridgeError> {
        await_while_asked(
            AppBrokerState::DIRECTORY_OWNER_HUNG,
            self.0.abandoned(),
            answer,
        )
        .await
    }

    pub(super) fn is_closed(&self) -> bool {
        self.0.is_abandoned()
    }

    pub(super) fn send(self, reply: ActionDirectoryBridgeReply) {
        self.0.complete(reply);
    }
}

/// `answer`, or why it stopped being awaited: `patience` ran out
/// (`TimedOut`) or the asker went away — `gone` resolved — which is refused
/// in words, as the asker's departure released it. The asker's departure is
/// an event, so a cancelled request is released at once rather than on the
/// next check.
pub(super) async fn await_while_asked<T>(
    patience: Duration,
    gone: impl std::future::Future<Output = ()>,
    answer: impl std::future::Future<Output = T>,
) -> Result<T, ActionDirectoryBridgeError> {
    tokio::select! {
        biased;
        value = answer => Ok(value),
        () = gone => Err(ActionDirectoryBridgeError::Refused(
            "the asker stopped waiting".into(),
        )),
        () = tokio::time::sleep(patience) => Err(ActionDirectoryBridgeError::TimedOut),
    }
}

#[cfg(test)]
mod directory_patience_tests {
    use super::super::Duration;
    use super::{ActionDirectoryBridgeError, DirectoryReply, await_while_asked};

    /// A remote caller (an agent, another device) waits for an app whose owner
    /// thread is busy with a heavy action or frame, hears when the app is hung,
    /// and stops the moment it gives up.
    #[test]
    pub(super) fn a_remote_asker_outwaits_a_busy_owner_and_stops_when_it_gives_up() {
        let (completer, answer) =
            tilo_actions::remote::pending::<super::ActionDirectoryBridgeReply>();

        // Paused: the owner's busy spell and the patience are timed by the
        // test's clock, never by how promptly a loaded host runs the timers.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let busy = Duration::from_millis(300);
            let answered =
                await_while_asked(Duration::from_secs(5), std::future::pending(), async {
                    tokio::time::sleep(busy).await;
                    7
                })
                .await;
            assert_eq!(answered, Ok(7), "a busy owner is waited for");

            let hung = await_while_asked(
                Duration::from_millis(200),
                std::future::pending(),
                std::future::pending::<()>(),
            )
            .await;
            assert_eq!(hung, Err(ActionDirectoryBridgeError::TimedOut));

            let reply = DirectoryReply(completer);
            drop(answer);
            let abandoned = tilo_test_env::within(
                "an abandoned asker stops the wait",
                reply.awaited(std::future::pending::<()>()),
            )
            .await;
            assert_eq!(
                abandoned,
                Err(ActionDirectoryBridgeError::Refused(
                    "the asker stopped waiting".into()
                ))
            );
        });
    }

    /// An asker that goes away — a remote caller dropping its answer — releases
    /// the directory request the moment it does. The clock is paused: any timer
    /// the wait armed to notice would have to advance it, and none may.
    #[tokio::test(start_paused = true)]
    pub(super) async fn directory_wait_ends_immediately_when_asker_drops() {
        let (completer, answer) =
            tilo_actions::remote::pending::<super::ActionDirectoryBridgeReply>();
        let reply = DirectoryReply(completer);
        let started = tokio::time::Instant::now();
        let owner_never_answers = reply.awaited(std::future::pending::<()>());
        tokio::pin!(owner_never_answers);
        assert!(
            futures::poll!(owner_never_answers.as_mut()).is_pending(),
            "the asker is still there"
        );
        drop(answer);
        assert_eq!(
            owner_never_answers.await,
            Err(ActionDirectoryBridgeError::Refused(
                "the asker stopped waiting".into()
            ))
        );
        assert_eq!(
            started.elapsed(),
            Duration::ZERO,
            "the departure woke the wait; no timer had to notice it"
        );
    }
}

pub(super) struct EagerActionInvokeRequest {
    pub(super) caller: tilo_actions::remote::Caller,
    pub(super) own_peer: Option<u64>,
    pub(super) launch: Option<LaunchScope>,
    pub(super) origin: InvocationCaller,
    pub(super) request: tilo_actions::remote::InvokeRequest,
    pub(super) reply: tilo_actions::remote::Completer<
        Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>,
    >,
}

pub(super) enum ActionDirectoryBridgeRequest {
    InvokeEager(Box<EagerActionInvokeRequest>),
    Query {
        actor: BrokerActor,
        cluster_id: String,
        query: runtime_collab::ActionDirectoryQuery,
        reply: DirectoryReply,
    },
    Resolve {
        actor: BrokerActor,
        cluster_id: String,
        peer_id: u64,
        revision: String,
        resource: String,
        action: String,
        reply: DirectoryReply,
    },
    /// What the app publishing `peer_id`'s directory offers now at one exact address: what an
    /// invocation naming a row a listing read asks once that row left the app's surface.
    Describe {
        peer_id: u64,
        resource: String,
        action: String,
        reply: PendingDescribe,
    },
}

/// What the app at a peer offers now at an exact address, as its own directory answered it:
/// the surface it is published on (the app and route admission decides by), and the action.
pub(super) type Described = (PublishedSurface, ActionDescriptor);

/// One describe waiting on the app at `peer_id`: the answer it completes, or `None` once the
/// row is gone or the app's connection ended. Kept per peer so a connection's end answers its
/// waiters at once ([`AppBrokerState::end_invocations`]).
pub(super) type PendingDescribe =
    Arc<Mutex<Option<tilo_actions::remote::Completer<Option<Described>>>>>;

/// Thread-safe sender for palette/search code.  The receiver is drained only
/// by the broker's `LocalSet`, where its Rc-backed capability clients remain
/// valid.  Callers receive a oneshot they may poll from any executor.
#[derive(Clone)]
pub struct ActionDirectoryRequestQueue {
    /// The session's fanout, which holds the broker that is live now: an ask
    /// resolves it when it is made, so a handle kept from before a broker
    /// replacement reaches the broker that replaced it.
    fanout: std::sync::Weak<crate::collab_broker::FanoutState>,
    /// The broker this queue was made under, which answers while the fanout
    /// holds none (a session whose broker has not attached yet, or a fixture).
    broker: std::sync::Weak<AppBrokerState>,
}

/// The broker's own end of the bridge: the queue askers hand their requests
/// to and the wake that makes the broker's loop drain them.
#[derive(Clone)]
pub(super) struct ActionDirectoryRequests {
    pub(super) sender: std::sync::mpsc::SyncSender<ActionDirectoryBridgeRequest>,
    /// Wakes the accept loop, which is the only drainer of this queue.
    pub(super) turn: std::sync::Arc<tokio::sync::Notify>,
}

impl ActionDirectoryRequestQueue {
    pub(super) const CAPACITY: usize = 64;

    pub(super) fn reaching(
        fanout: std::sync::Weak<crate::collab_broker::FanoutState>,
        broker: std::sync::Weak<AppBrokerState>,
    ) -> Self {
        Self { fanout, broker }
    }

    /// The broker to ask now, or why there is none: a broker that is truly
    /// gone refuses the ask once, saying so.
    fn requests(&self) -> Result<ActionDirectoryRequests, ActionDirectoryBridgeError> {
        self.fanout
            .upgrade()
            .and_then(|fanout| fanout.app_broker())
            .or_else(|| self.broker.upgrade().filter(|broker| broker.is_accepting()))
            .map(|broker| broker.action_directory_requests.clone())
            .ok_or_else(|| {
                ActionDirectoryBridgeError::Refused("the collaboration broker is gone".into())
            })
    }

    pub(super) fn deliver(
        &self,
        request: ActionDirectoryBridgeRequest,
    ) -> Result<(), ActionDirectoryBridgeError> {
        let ActionDirectoryRequests { sender, turn } = self.requests()?;
        match sender.try_send(request) {
            Ok(()) => {
                turn.notify_one();
                Ok(())
            }
            Err(std::sync::mpsc::TrySendError::Full(_)) => Err(ActionDirectoryBridgeError::Busy),
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                Err(ActionDirectoryBridgeError::Refused(
                    "the collaboration broker's directory bridge is gone".into(),
                ))
            }
        }
    }

    /// A query answered as a remote-action pending value.
    pub(crate) fn try_query_pending(
        &self,
        actor: BrokerActor,
        cluster_id: impl Into<String>,
        query: runtime_collab::ActionDirectoryQuery,
    ) -> Result<tilo_actions::remote::Pending<ActionDirectoryBridgeReply>, ActionDirectoryBridgeError>
    {
        if validate_directory_query_input(&query).is_err() {
            return Err(ActionDirectoryBridgeError::InvalidRequest);
        }
        let (reply, response) = tilo_actions::remote::pending();
        self.deliver(ActionDirectoryBridgeRequest::Query {
            actor,
            cluster_id: cluster_id.into(),
            query,
            reply: DirectoryReply(reply),
        })
        .map(|()| response)
    }

    /// One exact address in a live app's own directory, answered as a remote-action pending
    /// value: what a call naming a row the app published asks when its surface moved on.
    ///
    /// The answer ends as `None` when the app offers no such row, and when its connection ends
    /// ([`AppBrokerState::begin_describe`]).
    pub(super) fn try_describe_pending(
        &self,
        peer_id: u64,
        resource: &str,
        action: &str,
        reply: PendingDescribe,
    ) -> Result<(), ActionDirectoryBridgeError> {
        if validate_directory_identifier(resource, "resource", DIRECTORY_MAX_IDENTIFIER_BYTES, true)
            .is_err()
            || validate_directory_identifier(action, "action", DIRECTORY_MAX_IDENTIFIER_BYTES, true)
                .is_err()
        {
            return Err(ActionDirectoryBridgeError::InvalidRequest);
        }
        self.deliver(ActionDirectoryBridgeRequest::Describe {
            peer_id,
            resource: resource.to_owned(),
            action: action.to_owned(),
            reply,
        })
    }

    /// A resolve answered as a remote-action pending value.
    pub(crate) fn try_resolve_pending(
        &self,
        actor: BrokerActor,
        cluster_id: impl Into<String>,
        peer_id: u64,
        revision: impl Into<String>,
        resource: impl Into<String>,
        action: impl Into<String>,
    ) -> Result<tilo_actions::remote::Pending<ActionDirectoryBridgeReply>, ActionDirectoryBridgeError>
    {
        let cluster_id = cluster_id.into();
        let revision = revision.into();
        let resource = resource.into();
        let action = action.into();
        if validate_directory_target_input(&cluster_id, &revision, &resource, &action, None)
            .is_err()
        {
            return Err(ActionDirectoryBridgeError::InvalidRequest);
        }
        let (reply, response) = tilo_actions::remote::pending();
        self.deliver(ActionDirectoryBridgeRequest::Resolve {
            actor,
            cluster_id,
            peer_id,
            revision,
            resource,
            action,
            reply: DirectoryReply(reply),
        })
        .map(|()| response)
    }
}

pub(super) const DIRECTORY_MAX_IDENTIFIER_BYTES: usize = 512;

pub(super) const DIRECTORY_MAX_KIND_BYTES: usize = 256;

pub(super) const DIRECTORY_MAX_LABEL_BYTES: usize = 4 * 1024;

pub(super) const DIRECTORY_MAX_DESCRIPTION_BYTES: usize = 8 * 1024;

// A directory row's contract, parameter declarations and presentation are
// bounded where they are decoded (`runtime_collab::MAX_DIRECTORY_*_WIRE_BYTES`);
// this bounds the argument an invocation carries.
pub(super) const DIRECTORY_MAX_PARAMS_BYTES: usize = 32 * 1024;

pub(super) const DIRECTORY_MAX_QUERY_REVISION_BYTES: usize = 512;

pub(super) const DIRECTORY_MAX_QUERY_NEEDLE_BYTES: usize = 4 * 1024;

pub(super) const DIRECTORY_MAX_CURSOR_BYTES: usize = 4 * 1024;

pub(super) const DIRECTORY_MAX_CONFIRMATION_BYTES: usize = 4 * 1024;

/// Why one ask of an app's directory did not answer: the app is between
/// revisions, so asking again once its next one is published answers it, or
/// it refused, saying why.
enum Unserved {
    BetweenRevisions,
    Refused(String),
    /// A continuation for a page read before the app's directory moved on:
    /// the caller reads the level from its first page and says that it did.
    Stale,
}

/// [`Unserved`] for the reason an ask failed.
fn unserved(reason: String) -> Unserved {
    // An app publishing a change answers so until its next revision is in
    // place, and a connection a new one replaced publishes its directory
    // again: either way the next ask can be answered.
    if runtime_collab::unready(&reason) || reason == super::wire::CONNECTION_CLOSED {
        Unserved::BetweenRevisions
    } else {
        Unserved::Refused(reason)
    }
}

pub(super) fn validate_directory_text(
    value: &str,
    field: &str,
    maximum: usize,
    required: bool,
) -> Result<(), BrokerError> {
    if (required && value.is_empty()) || value.len() > maximum || value.contains('\0') {
        return Err(BrokerError::failed(format!(
            "invalid action directory {field}"
        )));
    }
    Ok(())
}

pub(super) fn validate_directory_identifier(
    value: &str,
    field: &str,
    maximum: usize,
    required: bool,
) -> Result<(), BrokerError> {
    validate_directory_text(value, field, maximum, required)?;
    if value.bytes().any(|byte| byte.is_ascii_control()) {
        return Err(BrokerError::failed(format!(
            "invalid action directory {field}"
        )));
    }
    Ok(())
}

pub(super) fn validate_directory_query_input(
    query: &runtime_collab::ActionDirectoryQuery,
) -> Result<(), BrokerError> {
    validate_directory_text(
        &query.revision,
        "query revision",
        DIRECTORY_MAX_QUERY_REVISION_BYTES,
        false,
    )?;
    validate_directory_text(
        &query.needle,
        "query needle",
        DIRECTORY_MAX_QUERY_NEEDLE_BYTES,
        false,
    )?;
    validate_directory_identifier(
        &query.parent_resource,
        "query parent resource",
        DIRECTORY_MAX_IDENTIFIER_BYTES,
        false,
    )?;
    if query.cursor.len() > DIRECTORY_MAX_CURSOR_BYTES {
        return Err(BrokerError::failed(
            "invalid action directory query cursor".into(),
        ));
    }
    validate_directory_text(
        &query.resource_name,
        "query resource name",
        DIRECTORY_MAX_LABEL_BYTES,
        false,
    )?;
    // A name lookup is one whole answer about one level (the top, or one
    // parent's children): it neither continues a page nor narrows a needle.
    if !query.resource_name.is_empty() && (!query.cursor.is_empty() || !query.needle.is_empty()) {
        return Err(BrokerError::failed(
            "a resource name lookup takes no cursor or needle".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod directory_query_input_tests {
    use super::validate_directory_query_input;

    pub(super) fn named(parent: &str) -> runtime_collab::ActionDirectoryQuery {
        runtime_collab::ActionDirectoryQuery {
            peer_id: 1,
            revision: String::new(),
            cursor: Vec::new(),
            needle: String::new(),
            parent_resource: parent.into(),
            max_results: 8,
            max_bytes: 65536,
            max_work: 1,
            max_depth: 1,
            resource_name: "Todo".into(),
        }
    }

    /// A name is asked at the top level or among one parent's children,
    /// whole: never continued by a cursor or narrowed by a needle.
    #[test]
    pub(super) fn a_name_is_asked_at_one_level_whole() {
        assert!(validate_directory_query_input(&named("")).is_ok());
        assert!(validate_directory_query_input(&named("notes.notebook")).is_ok());
        let mut continued = named("notes.notebook");
        continued.cursor = b"next".to_vec();
        assert!(validate_directory_query_input(&continued).is_err());
        let mut narrowed = named("");
        narrowed.needle = "milk".into();
        assert!(validate_directory_query_input(&narrowed).is_err());
    }
}

pub(super) fn validate_directory_target_input(
    cluster_id: &str,
    revision: &str,
    resource: &str,
    action: &str,
    argument: Option<&str>,
) -> Result<(), BrokerError> {
    validate_directory_identifier(
        cluster_id,
        "directory cluster",
        DIRECTORY_MAX_IDENTIFIER_BYTES,
        true,
    )?;
    validate_directory_text(
        revision,
        "directory revision",
        DIRECTORY_MAX_QUERY_REVISION_BYTES,
        false,
    )?;
    validate_directory_identifier(
        resource,
        "directory resource",
        DIRECTORY_MAX_IDENTIFIER_BYTES,
        true,
    )?;
    validate_directory_identifier(
        action,
        "directory action",
        DIRECTORY_MAX_IDENTIFIER_BYTES,
        true,
    )?;
    if let Some(argument) = argument {
        validate_directory_text(
            argument,
            "directory argument",
            DIRECTORY_MAX_PARAMS_BYTES,
            false,
        )?;
    }
    Ok(())
}

/// Validate every untrusted field before it reaches shell chrome, then
/// apply current authority. `Ok(false)` means a structurally valid row is
/// simply not visible to this actor; it must not suppress permitted
/// siblings on the same source page.
pub(super) fn permits_directory_row(
    state: &AppBrokerState,
    cluster_id: &str,
    actor: &BrokerActor,
    app_id: &str,
    publishing_person: Option<&str>,
    row: &runtime_collab::ActionDirectoryRow,
) -> Result<bool, BrokerError> {
    let question = directory_row_question(row)?;
    if !question.disclosed_to(actor, publishing_person) {
        return Ok(false);
    }
    Ok(state
        .permits_directory_actions(cluster_id, actor, app_id, &[question])?
        .first()
        .is_some_and(|answer| *answer != Answer::Deny))
}

/// What current authority must decide for one directory row: the action
/// whose contract decides the row, where it sits and what kind it is.
pub(super) struct DirectoryQuestion<'a> {
    pub(super) resource_kind: &'a str,
    pub(super) resource: &'a str,
    pub(super) action: &'a str,
    pub(super) field: Option<&'a str>,
    pub(super) kind: ActionKind,
    pub(super) private_view: bool,
    pub(super) shown_here: bool,
}

impl<'a> DirectoryQuestion<'a> {
    /// The question the row's decoded contract asks. Resource-only rows
    /// carry the visibility contract.
    pub(super) fn of(
        resource_kind: &'a str,
        resource: &'a str,
        action: &'a str,
        contract: &'a tilo_actions::ActionContract,
        operation: Option<tilo_actions::OperationKind>,
    ) -> Self {
        Self {
            resource_kind,
            resource,
            action,
            field: contract.field.as_deref(),
            kind: contract.need().kind,
            // Read kind alone does not make a private UI view public.
            // A declared document read, however, discloses document state
            // under the caller's ordinary resource policy, not owner UI.
            // That exception requires a known View kind: a tag alone cannot
            // disclose resource-only metadata with an unknown governing kind.
            // Another read of the record (`review-restore`) discloses it the
            // same way. A control the window draws is its person's pointer
            // and keyboard: whatever it offers is theirs alone.
            private_view: tilo_actions::kind_is_a_drawn_control(resource_kind)
                || ((operation == Some(tilo_actions::OperationKind::View) || operation.is_none())
                    && !contract.is_presence_view()
                    && !(operation == Some(tilo_actions::OperationKind::View)
                        && contract.reads_resource())),
            // An effect that only opens a form or shows a place on its
            // publisher's screen is theirs alone, as a view is.
            shown_here: operation == Some(tilo_actions::OperationKind::Effect)
                && contract.only_shows(),
        }
    }

    pub(super) fn disclosed_to(
        &self,
        actor: &BrokerActor,
        publishing_person: Option<&str>,
    ) -> bool {
        !(self.private_view || self.shown_here)
            || actor
                .actor()
                .person_id()
                .is_some_and(|me| publishing_person == Some(me))
    }

    /// Whether an agent that names this row's action is told it is its
    /// publisher's alone ([`tilo_actions::Availability::shown_here`]),
    /// though it is never listed to it: an effect that only changes what the
    /// publisher's screen shows, not a control or a private view.
    pub(super) fn refused_by_name_to(&self, actor: &BrokerActor) -> bool {
        self.shown_here && !self.private_view && actor.is_agent()
    }
}

/// Validate every capability-bearing field of one untrusted directory row
/// and name the policy question it asks. No authority is read here.
#[allow(
    clippy::too_many_lines,
    reason = "directory row authorization validates every capability-bearing field before the result reaches shell search"
)]
pub(super) fn directory_row_question(
    row: &runtime_collab::ActionDirectoryRow,
) -> Result<DirectoryQuestion<'_>, BrokerError> {
    validate_directory_identifier(
        &row.parent_resource,
        "parent resource",
        DIRECTORY_MAX_IDENTIFIER_BYTES,
        false,
    )?;
    validate_directory_identifier(
        &row.resource,
        "resource",
        DIRECTORY_MAX_IDENTIFIER_BYTES,
        true,
    )?;
    validate_directory_identifier(
        &row.resource_kind,
        "resource kind",
        DIRECTORY_MAX_KIND_BYTES,
        true,
    )?;
    validate_directory_text(
        &row.resource_label,
        "resource label",
        DIRECTORY_MAX_LABEL_BYTES,
        true,
    )?;
    match (&row.action, &row.descriptor) {
        (Some(action), Some(descriptor)) => {
            validate_directory_identifier(action, "action", DIRECTORY_MAX_IDENTIFIER_BYTES, true)?;
            if descriptor.address.resource != row.resource
                || descriptor.address.action != *action
                || descriptor.resource_kind != row.resource_kind
                || descriptor.resource_label != row.resource_label
                || row.has_children
                || row.visibility.as_ref().is_none_or(|visibility| {
                    visibility.action != *action
                        || visibility.contract != descriptor.contract
                        || visibility
                            .governing_kind
                            .is_some_and(|kind| kind != descriptor.kind)
                })
            {
                return Err(BrokerError::failed(
                    "directory action row does not match its descriptor".into(),
                ));
            }
            validate_directory_text(
                &descriptor.action_label,
                "action label",
                DIRECTORY_MAX_LABEL_BYTES,
                true,
            )?;
            if descriptor
                .description
                .as_deref()
                .is_some_and(|description| {
                    description.len() > DIRECTORY_MAX_DESCRIPTION_BYTES
                        || description.contains('\0')
                })
            {
                return Err(BrokerError::failed(
                    "invalid action directory description".into(),
                ));
            }
            match &descriptor.input {
                runtime_collab::InputSpec::None => {}
                runtime_collab::InputSpec::Text {
                    prompt,
                    placeholder,
                    ..
                } => {
                    validate_directory_text(
                        prompt,
                        "input prompt",
                        DIRECTORY_MAX_LABEL_BYTES,
                        true,
                    )?;
                    validate_directory_text(
                        placeholder,
                        "input placeholder",
                        DIRECTORY_MAX_LABEL_BYTES,
                        false,
                    )?;
                }
            }
            let published = published_directory_action(row)?;
            validate_resource_view_descriptors(std::slice::from_ref(&published))
                .map_err(BrokerError::failed)?;
            Ok(DirectoryQuestion::of(
                &row.resource_kind,
                &row.resource,
                action,
                &descriptor.contract,
                Some(descriptor.kind),
            ))
        }
        (None, None) => {
            let Some(visibility) = &row.visibility else {
                return Err(BrokerError::failed(
                    "directory resource row has no visibility contract".into(),
                ));
            };
            validate_directory_identifier(
                &visibility.action,
                "visibility action",
                DIRECTORY_MAX_IDENTIFIER_BYTES,
                true,
            )?;
            Ok(DirectoryQuestion::of(
                &row.resource_kind,
                &row.resource,
                &visibility.action,
                &visibility.contract,
                visibility.governing_kind,
            ))
        }
        _ => Err(BrokerError::failed(
            "directory row mixes resource and action shapes".into(),
        )),
    }
}

pub(super) fn filter_directory_page(
    state: &AppBrokerState,
    cluster_id: &str,
    actor: &BrokerActor,
    app_id: &str,
    publishing_person: Option<&str>,
    mut page: runtime_collab::ActionDirectoryPage,
    max_results: u32,
) -> Result<runtime_collab::ActionDirectoryPage, BrokerError> {
    validate_directory_text(
        &page.revision,
        "directory revision",
        DIRECTORY_MAX_QUERY_REVISION_BYTES,
        false,
    )?;
    if page.next_cursor.len() > DIRECTORY_MAX_CURSOR_BYTES {
        return Err(BrokerError::failed("invalid directory continuation".into()));
    }
    if page.rows.len() > usize::try_from(max_results).unwrap_or(usize::MAX) {
        return Err(BrokerError::failed(
            "application exceeded directory result budget".into(),
        ));
    }
    let page_actions = page
        .rows
        .iter()
        .filter(|row| row.action.is_some())
        .map(published_directory_action)
        .collect::<Result<Vec<_>, _>>()?;
    validate_resource_view_descriptors(&page_actions).map_err(BrokerError::failed)?;
    let questions = page
        .rows
        .iter()
        .map(directory_row_question)
        .collect::<Result<Vec<_>, _>>()?;
    let answers = state.permits_directory_actions(cluster_id, actor, app_id, &questions)?;
    // What is not disclosed to the actor is not listed at all; what is, and its permissions deny,
    // is listed to an agent as not allowed (`AppBrokerState::offered_to`).
    let answers = answers
        .into_iter()
        .zip(&questions)
        .map(|(answer, question)| {
            question
                .disclosed_to(actor, publishing_person)
                .then_some(answer)
        })
        .collect::<Vec<_>>();
    drop(questions);
    // Listed when the actor may take it, or would be asked first; an action
    // asking first asks for the confirmation the person gives on their
    // own device.
    page.rows = page
        .rows
        .into_iter()
        .zip(answers)
        .filter_map(|(mut row, answer)| match answer? {
            Answer::Deny if actor.is_agent() => {
                if let Some(descriptor) = row.descriptor.as_mut() {
                    descriptor.contract.availability =
                        tilo_actions::Availability::not_allowed(None);
                }
                Some(row)
            }
            Answer::Deny => None,
            Answer::Allow => Some(row),
            Answer::Ask => {
                if let Some(descriptor) = row.descriptor.as_mut()
                    && descriptor.contract.confirmation == tilo_actions::ConfirmationPolicy::None
                {
                    descriptor.contract.confirmation = tilo_actions::ConfirmationPolicy::Confirm;
                }
                Some(row)
            }
        })
        .collect();
    Ok(page)
}

/// Convert the already validated, exact directory row into the inert action
/// shape used by the invocation lifecycle.  This deliberately accepts only
/// an action row: containers are discoverable but never invokable.
pub(super) fn published_directory_action(
    row: &runtime_collab::ActionDirectoryRow,
) -> Result<ActionDescriptor, BrokerError> {
    let action = row
        .action
        .as_deref()
        .ok_or_else(|| BrokerError::failed("directory container is not invokable".into()))?;
    let descriptor = row
        .descriptor
        .as_ref()
        .ok_or_else(|| BrokerError::failed("directory action has no descriptor".into()))?;
    if descriptor.address.resource != row.resource || descriptor.address.action != action {
        return Err(BrokerError::failed(
            "directory descriptor address changed during conversion".into(),
        ));
    }
    if descriptor
        .semantic_identity
        .as_ref()
        .is_some_and(|identity| !identity.is_valid() || identity.kind != descriptor.resource_kind)
    {
        return Err(BrokerError::failed(
            "invalid directory resource semantic identity".into(),
        ));
    }
    let mut action = descriptor.clone();
    // Where it runs is not the app's to claim: an action it publishes runs
    // where its invoker does.
    action.locus = tilo_actions::ExecutionLocus::ClientLocal;
    Ok(action)
}

impl AppBrokerState {
    /// Clone the nonblocking bridge used by shell search.  Sending only
    /// enqueues inert values; the broker `LocalSet` rechecks authority when
    /// it later services the request.
    #[must_use]
    pub fn action_directory_request_queue(&self) -> ActionDirectoryRequestQueue {
        self.action_directory_bridge.clone()
    }
    #[track_caller]
    pub(super) fn refresh_action_directory_root_snapshot(&self) {
        let mut roots = self
            .action_directory_roots
            .lock()
            .map(|roots| roots.values().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        roots.sort_by_key(|root| root.peer_id);
        if let Ok(mut snapshot) = self.action_directory_root_snapshot.lock() {
            // A listing's revision names what the catalogue holds: a rebuild that holds the
            // same roots moves nothing, so a page walk is not retired for nothing.
            if snapshot.roots == roots {
                return;
            }
            snapshot.roots = roots;
            snapshot.generation = snapshot.generation.wrapping_add(1);
            tracing::debug!(
                target: "tilo::publications",
                generation = snapshot.generation,
                roots = snapshot.roots.len(),
                cause = %std::panic::Location::caller(),
                "action directory roots changed"
            );
        }
    }
    /// Return one bounded page from the retained directory-root projection.
    /// This never clones or sorts the live registry on a palette query.
    #[must_use]
    pub fn action_directory_root_page(
        &self,
        after_peer: Option<u64>,
        max_results: usize,
    ) -> ActionDirectoryRootPage {
        let limit = max_results.min(Self::DIRECTORY_MAX_RESULTS as usize);
        let Ok(snapshot) = self.action_directory_root_snapshot.lock() else {
            return ActionDirectoryRootPage::default();
        };
        let start = after_peer.map_or(0, |peer| {
            snapshot.roots.partition_point(|root| root.peer_id <= peer)
        });
        let end = start.saturating_add(limit).min(snapshot.roots.len());
        let roots = snapshot.roots.get(start..end).unwrap_or_default().to_vec();
        let next_after_peer = (end < snapshot.roots.len())
            .then(|| {
                snapshot
                    .roots
                    .get(end.saturating_sub(1))
                    .map(|root| root.peer_id)
            })
            .flatten();
        ActionDirectoryRootPage {
            roots,
            next_after_peer,
            generation: snapshot.generation,
        }
    }
    /// Compatibility convenience for consumers that need just the first
    /// bounded page. New consumers should retain `next_after_peer` when
    /// presenting deeper root navigation.
    #[must_use]
    pub fn action_directory_roots(&self) -> Vec<ActionDirectoryRoot> {
        self.action_directory_root_page(None, Self::DIRECTORY_MAX_RESULTS as usize)
            .roots
    }
    /// `invoke`, handed over from a thread that must not wait for its admission: entered
    /// directly, never through the routing method that would hand it over again. Dispatch
    /// checks the original ownership. It blocks on the admission's journal write and on what
    /// the action does, so it runs on a thread that may block, never the broker's loop.
    pub(super) fn invoke_bridged(self: &Arc<Self>, invoke: EagerActionInvokeRequest) {
        let EagerActionInvokeRequest {
            caller,
            own_peer,
            launch,
            origin,
            request,
            reply,
        } = invoke;
        if reply.is_abandoned() {
            return;
        }
        action_provider::answer_with(
            self.invoke_eager(&caller, own_peer, launch.as_ref(), Some(&origin), &request),
            reply,
        );
    }
    /// Take the broker's turn once: run what other threads handed over, then
    /// drain a bounded batch on the broker `LocalSet`. The loop takes the turn
    /// each time it wakes, and a test that drives the broker takes it here.
    /// This function must only be called by the accept-loop `LocalSet`: it
    /// starts the Rc-backed RPCs there, while the request sender is safe for
    /// compositor threads.
    #[allow(
        clippy::too_many_lines,
        reason = "the bounded bridge deliberately keeps request validation, LocalSet dispatch, and reply delivery in one ordered drain turn"
    )]
    pub(super) fn take_turn(self: &Arc<Self>, directories: &Rc<LocalActionDirectoryRegistry>) {
        const MAX_DRAIN_PER_TICK: usize = ActionDirectoryRequestQueue::CAPACITY;
        for work in std::mem::take(&mut *self.turn_work.handed.lock_recover()) {
            work(self);
        }
        for _ in 0..MAX_DRAIN_PER_TICK {
            let request = match directories.bridge_rx.borrow().try_recv() {
                Ok(request) => request,
                Err(
                    std::sync::mpsc::TryRecvError::Empty
                    | std::sync::mpsc::TryRecvError::Disconnected,
                ) => break,
            };
            let state = Arc::clone(self);
            let directories = Rc::clone(directories);
            tokio::task::spawn_local(super::load::named(
                super::load::Running::DirectoryAsk,
                async move {
                    match request {
                        // Admission waits for its journal write, and an app's open for the
                        // launcher: both block, so they run beside this loop, which goes on
                        // serving every app meanwhile.
                        ActionDirectoryBridgeRequest::InvokeEager(invoke) => {
                            tokio::task::spawn_blocking(move || state.invoke_bridged(*invoke));
                        }
                        ActionDirectoryBridgeRequest::Query {
                            actor,
                            cluster_id,
                            query,
                            reply,
                        } => {
                            if reply.is_closed() {
                                return;
                            }
                            let response = reply
                                .awaited(state.query_action_directory_for_actor(
                                    &directories,
                                    &actor,
                                    &cluster_id,
                                    &query,
                                ))
                                .await
                                .and_then(|result| {
                                    result.map(ActionDirectoryBridgeResponse::Page).map_err(
                                        |reason| {
                                            tracing::warn!(
                                                %reason,
                                                peer = query.peer_id,
                                                "an app's action directory page was refused"
                                            );
                                            ActionDirectoryBridgeError::Refused(reason)
                                        },
                                    )
                                });
                            reply.send(response);
                        }
                        ActionDirectoryBridgeRequest::Resolve {
                            actor,
                            cluster_id,
                            peer_id,
                            revision,
                            resource,
                            action,
                            reply,
                        } => {
                            if reply.is_closed() {
                                return;
                            }
                            let response = reply
                                .awaited(state.resolve_action_directory_for_actor(
                                    &directories,
                                    &actor,
                                    &cluster_id,
                                    peer_id,
                                    (&revision, &resource, &action),
                                    true,
                                ))
                                .await
                                .and_then(|result| {
                                    result
                                        .map(ActionDirectoryBridgeResponse::Resolution)
                                        .map_err(ActionDirectoryBridgeError::Refused)
                                });
                            reply.send(response);
                        }
                        // A call naming a row the app's surface moved off: what the app offers at
                        // that address now, or `None` once it offers none.
                        ActionDirectoryBridgeRequest::Describe {
                            peer_id,
                            resource,
                            action,
                            reply,
                        } => {
                            let described =
                                state.describe_action(&directories, peer_id, &resource, &action);
                            state.finish_describe(peer_id, &reply, described.await);
                        }
                    }
                },
            ));
        }
    }
    /// Shell-local counterpart to the wire `queryActionDirectory` method.
    /// It forwards one selected live directory only, preserving the same
    /// broker budgets and current permission checks without synthesising an
    /// eager cross-app catalogue for every shell keystroke.
    ///
    /// An app publishes a change by building its next directory and swapping
    /// it in whole; while the swap is in flight the app answers that it is
    /// publishing, or the registration is being replaced. Neither is a
    /// refusal: the ask is put again until the answerer's own deadline
    /// ([`DirectoryReply::patience`]) gives up, and only an answer that is no
    /// republish is passed on.
    #[allow(
        clippy::future_not_send,
        reason = "the registered directory handle is Rc-backed and is awaited on the shell LocalSet"
    )]
    pub(super) async fn query_action_directory_for_actor(
        &self,
        directories: &LocalActionDirectoryRegistry,
        actor: &BrokerActor,
        cluster_id: &str,
        query: &runtime_collab::ActionDirectoryQuery,
    ) -> Result<runtime_collab::ActionDirectoryPage, String> {
        if query.peer_id == 0
            || query.max_results == 0
            || query.max_bytes == 0
            || query.max_work == 0
        {
            return Err("directory query requires one peer and non-zero budgets".into());
        }
        validate_directory_query_input(query).map_err(|error| error.to_string())?;
        // Watched from before the first lookup: a removal between it and an ask's wait wakes
        // the ask, which ends with the owner it was going to hear from.
        let mut removals = directories.removals();
        loop {
            // Watched from before the lookup: a publication between the two wakes this ask.
            let mut republications = directories.republications();
            let Ok(registered) = directories.registered(query.peer_id, cluster_id) else {
                // No registration stands for it: the window that answered the directory closed,
                // and the call is refused there rather than waiting a hung owner out.
                return Err(APP_DIRECTORY_GONE.into());
            };
            // The ask answers from `registered`; one whose connection goes away ends with it,
            // so a replay never waits out an owner that is no longer there.
            let answered = tokio::select! {
                answered = self.registered_directory_page(&registered, actor, query) => answered,
                changed = removals.changed() => {
                    if changed.is_err() {
                        return Err("the application's directories are gone".into());
                    }
                    continue;
                }
            };
            match answered {
                Ok(page) => return Ok(page),
                Err(Unserved::Refused(reason)) => return Err(reason),
                Err(Unserved::Stale) => {
                    return Err(super::directory_pagination::STALE_CONTINUATION.into());
                }
                Err(Unserved::BetweenRevisions) => {
                    // The app is publishing its next revision: it wakes this when it has, and a
                    // connection that goes away meanwhile wakes this too, which asks again.
                    tokio::select! {
                        changed = republications.changed() => {
                            if changed.is_err() {
                                return Err("the application's directories are gone".into());
                            }
                        }
                        changed = removals.changed() => {
                            if changed.is_err() {
                                return Err("the application's directories are gone".into());
                            }
                        }
                    }
                }
            }
        }
    }

    /// The page `query` asks of `registered`, or why it cannot answer one yet.
    #[allow(
        clippy::future_not_send,
        reason = "the registered directory handle is Rc-backed and is awaited on the shell LocalSet"
    )]
    async fn registered_directory_page(
        &self,
        registered: &RegisteredActionDirectory,
        actor: &BrokerActor,
        query: &runtime_collab::ActionDirectoryQuery,
    ) -> Result<runtime_collab::ActionDirectoryPage, Unserved> {
        let max_results = query.max_results.min(Self::DIRECTORY_MAX_RESULTS);
        let max_bytes = query.max_bytes.min(Self::DIRECTORY_MAX_BYTES);
        let max_work = query.max_work.min(Self::DIRECTORY_MAX_WORK);
        let max_depth = query.max_depth.min(Self::DIRECTORY_MAX_DEPTH);
        // A continuation names a page of the directory as it was read. One
        // this host did not issue is malformed; one it issued for a page read
        // before the app published a change names a page whose source cursor
        // belongs to the revision it read, so it is refused as stale and the
        // caller reads the level from its first page.
        let cursor = match registered.pagination.source_cursor(
            actor,
            &query.revision,
            &query.needle,
            &query.parent_resource,
            &query.cursor,
        ) {
            Ok(cursor) => cursor,
            Err(directory_pagination::CursorRefusal::Malformed) => {
                return Err(Unserved::Refused(
                    "the directory cursor is malformed".into(),
                ));
            }
            Err(directory_pagination::CursorRefusal::ReadBeforeAChange) => {
                return Err(Unserved::Stale);
            }
        };
        let page = registered
            .directory
            .query(
                runtime_collab::ActionDirectoryQuery {
                    peer_id: query.peer_id,
                    revision: query.revision.clone(),
                    cursor,
                    needle: query.needle.clone(),
                    parent_resource: query.parent_resource.clone(),
                    max_results,
                    max_bytes,
                    max_work,
                    max_depth,
                    resource_name: query.resource_name.clone(),
                },
                max_bytes,
            )
            .await
            .map_err(unserved)?;
        let mut page = filter_directory_page(
            self,
            &registered.route.cluster_id,
            actor,
            &registered.app_id,
            registered.publishing_person.as_deref(),
            page,
            max_results,
        )
        .map_err(|error| Unserved::Refused(error.to_string()))?;
        if !query.resource_name.is_empty() {
            // A name lookup is answered whole; no cursor continues it.
            page.next_cursor.clear();
        }
        registered
            .pagination
            .shield(actor, &query.needle, &query.parent_resource, &mut page);
        Ok(page)
    }

    /// Shell-local exact re-resolution. A `Found` row is policy-checked at
    /// this instant; callers must never execute from an earlier page cache.
    #[allow(
        clippy::future_not_send,
        reason = "the registered directory handle is Rc-backed and is awaited on the shell LocalSet"
    )]
    pub(super) async fn resolve_action_directory_for_actor(
        &self,
        directories: &LocalActionDirectoryRegistry,
        actor: &BrokerActor,
        cluster_id: &str,
        peer_id: u64,
        target: (&str, &str, &str),
        naming: bool,
    ) -> Result<runtime_collab::ActionDirectoryResolution, String> {
        let (revision, resource, action) = target;
        validate_directory_target_input(cluster_id, revision, resource, action, None)
            .map_err(|error| error.to_string())?;
        let mut removals = directories.removals();
        loop {
            let mut republications = directories.republications();
            let Ok(registered) = directories.registered(peer_id, cluster_id) else {
                return Err(APP_DIRECTORY_GONE.into());
            };
            // A resolution whose connection goes away ends with it, as a page's ask does.
            let answered = tokio::select! {
                answered = self.registered_directory_resolution(
                    &registered,
                    actor,
                    (revision, resource, action),
                    naming,
                ) => answered,
                changed = removals.changed() => {
                    if changed.is_err() {
                        return Err("the application's directories are gone".into());
                    }
                    continue;
                }
            };
            match answered {
                Ok(resolution) => return Ok(resolution),
                Err(Unserved::Refused(reason)) => return Err(reason),
                // A resolution names no page, so no continuation is stale here.
                Err(Unserved::Stale | Unserved::BetweenRevisions) => {
                    tokio::select! {
                        changed = republications.changed() => {
                            if changed.is_err() {
                                return Err("the application's directories are gone".into());
                            }
                        }
                        changed = removals.changed() => {
                            if changed.is_err() {
                                return Err("the application's directories are gone".into());
                            }
                        }
                    }
                }
            }
        }
    }

    /// What the app publishing `peer_id`'s directory offers now at `resource`/`action`, as its
    /// own directory resolves it: a row a listing read before the page moved on is looked up
    /// again, and admitted from the answer when the app still offers it. `None` once it offers
    /// no such row or its connection goes; the app's next revision is waited for, never a clock.
    #[allow(
        clippy::future_not_send,
        reason = "the registered directory handle is Rc-backed and is awaited on the broker LocalSet"
    )]
    pub(super) async fn describe_action(
        &self,
        directories: &LocalActionDirectoryRegistry,
        peer_id: u64,
        resource: &str,
        action: &str,
    ) -> Option<Described> {
        loop {
            let mut removals = directories.removals();
            let mut republications = directories.republications();
            let registered = directories.lookup(peer_id)?;
            let answered = tokio::select! {
                answered = registered.directory.resolve(
                    ("", resource, action),
                    false,
                    Self::DIRECTORY_MAX_BYTES,
                ) => answered,
                changed = removals.changed() => {
                    if changed.is_err() {
                        return None;
                    }
                    continue;
                }
            };
            match answered {
                Ok(runtime_collab::ActionDirectoryResolution::Found { row, .. })
                    if row.resource == resource && row.action.as_deref() == Some(action) =>
                {
                    let descriptor = published_directory_action(&row).ok()?;
                    if descriptor.address.resource != resource
                        || descriptor.address.action != action
                    {
                        return None;
                    }
                    // The app and route it published as: the row is admitted against the app
                    // that offers it, as a row read on its surface would be.
                    let surface = PublishedSurface {
                        peer_id,
                        app_id: registered.app_id.clone(),
                        route: registered.route.clone(),
                        actions: vec![descriptor.clone()],
                        live: true,
                    };
                    return Some((surface, descriptor));
                }
                // The app is between revisions: its next one answers.
                Ok(runtime_collab::ActionDirectoryResolution::Unavailable) => {}
                Err(reason) if runtime_collab::unready(&reason) => {}
                // It offers no row there now, or could not answer: the call is unknown as it
                // was.
                _ => return None,
            }
            tokio::select! {
                changed = republications.changed() => {
                    if changed.is_err() {
                        return None;
                    }
                }
                changed = removals.changed() => {
                    if changed.is_err() {
                        return None;
                    }
                }
            }
        }
    }

    /// Keep that the app at `peer_id` is asked what it offers at one address, so its
    /// connection's end answers the wait at once, with no ([`Self::end_invocations`]).
    pub(super) fn begin_describe(&self, peer_id: u64, reply: &PendingDescribe) {
        if let Ok(mut pending) = self.pending_describes.lock() {
            pending.entry(peer_id).or_default().push(Arc::clone(reply));
        }
    }

    /// Answer one describe: `described` as the app said it, or `None` once it offers none. A
    /// second answer, after the connection's end answered it, changes nothing.
    pub(super) fn finish_describe(
        &self,
        peer_id: u64,
        reply: &PendingDescribe,
        described: Option<Described>,
    ) {
        let completer = reply.lock().ok().and_then(|mut reply| reply.take());
        if let Some(completer) = completer {
            completer.complete(described);
        }
        if let Ok(mut pending) = self.pending_describes.lock()
            && let Some(asks) = pending.get_mut(&peer_id)
        {
            asks.retain(|kept| !Arc::ptr_eq(kept, reply));
        }
    }

    /// The resolution of `target` in `registered`, or why it cannot answer one
    /// yet.
    #[allow(
        clippy::future_not_send,
        reason = "the registered directory handle is Rc-backed and is awaited on the shell LocalSet"
    )]
    async fn registered_directory_resolution(
        &self,
        registered: &RegisteredActionDirectory,
        actor: &BrokerActor,
        (revision, resource, action): (&str, &str, &str),
        naming: bool,
    ) -> Result<runtime_collab::ActionDirectoryResolution, Unserved> {
        let decoded = registered
            .directory
            .resolve(
                (revision, resource, action),
                false,
                Self::DIRECTORY_MAX_BYTES,
            )
            .await
            .map_err(unserved)?;
        match decoded {
            runtime_collab::ActionDirectoryResolution::Found {
                row,
                revision: resolved,
            } if row.resource == resource
                && row.action.as_deref() == Some(action)
                && permits_directory_row(
                    self,
                    &registered.route.cluster_id,
                    actor,
                    &registered.app_id,
                    registered.publishing_person.as_deref(),
                    &row,
                )
                .map_err(|error| Unserved::Refused(error.to_string()))? =>
            {
                // A named revision is the one resolved; only an empty one
                // takes the owner's word for which revision it read, and
                // only in the shape a caller could have named itself.
                let resolved = if revision.is_empty() {
                    resolved.filter(|resolved| {
                        validate_directory_identifier(
                            resolved,
                            "resolved revision",
                            DIRECTORY_MAX_QUERY_REVISION_BYTES,
                            true,
                        )
                        .is_ok()
                    })
                } else {
                    Some(revision.to_owned())
                };
                Ok(runtime_collab::ActionDirectoryResolution::Found {
                    row,
                    revision: resolved,
                })
            }
            // An agent naming an effect only the publisher's screen shows is
            // told whose it is; it is never listed to it, nor started.
            runtime_collab::ActionDirectoryResolution::Found { mut row, .. }
                if naming
                    && row.resource == resource
                    && row.action.as_deref() == Some(action)
                    && directory_row_question(&row)
                        .is_ok_and(|question| question.refused_by_name_to(actor)) =>
            {
                if let Some(descriptor) = row.descriptor.as_mut() {
                    descriptor.contract.availability = tilo_actions::Availability::shown_here();
                }
                Ok(runtime_collab::ActionDirectoryResolution::Found {
                    row,
                    revision: (!revision.is_empty()).then(|| revision.to_owned()),
                })
            }
            runtime_collab::ActionDirectoryResolution::Found { .. } => {
                Ok(runtime_collab::ActionDirectoryResolution::NotFound)
            }
            // The app had no directory to resolve against at this instant:
            // it is between revisions, and the next one answers.
            runtime_collab::ActionDirectoryResolution::Unavailable => {
                Err(Unserved::BetweenRevisions)
            }
            other => Ok(other),
        }
    }
    /// Resolve only a retained pre-input snapshot; never used for delivery.
    #[expect(
        clippy::future_not_send,
        reason = "directory capabilities are Rc-backed on the broker LocalSet"
    )]
    pub(super) async fn resolve_local_document_directory_for_actor(
        &self,
        directories: &LocalActionDirectoryRegistry,
        actor: &BrokerActor,
        cluster_id: &str,
        peer_id: u64,
        target: (&str, &str, &str),
    ) -> Result<runtime_collab::ActionDirectoryResolution, String> {
        let (revision, resource, action) = target;
        validate_directory_target_input(cluster_id, revision, resource, action, None)
            .map_err(|error| error.to_string())?;
        if revision.is_empty() {
            return Err("local admission requires an exact retained revision".into());
        }
        let registered = directories
            .registered(peer_id, cluster_id)
            .map_err(|error| error.to_string())?;
        let decoded = registered
            .directory
            .resolve(
                (revision, resource, action),
                true,
                Self::DIRECTORY_MAX_BYTES,
            )
            .await?;
        match decoded {
            runtime_collab::ActionDirectoryResolution::Found {
                row,
                revision: resolved,
            } if resolved.as_deref() == Some(revision)
                && row.resource == resource
                && row.action.as_deref() == Some(action)
                && permits_directory_row(
                    self,
                    cluster_id,
                    actor,
                    &registered.app_id,
                    registered.publishing_person.as_deref(),
                    &row,
                )
                .map_err(|error| error.to_string())? =>
            {
                Ok(runtime_collab::ActionDirectoryResolution::Found {
                    row,
                    revision: resolved,
                })
            }
            runtime_collab::ActionDirectoryResolution::Found { .. } => {
                Ok(runtime_collab::ActionDirectoryResolution::NotFound)
            }
            other => Ok(other),
        }
    }
    /// Decide validated directory rows against the current workspace
    /// authority, not the authority that existed when a cursor was issued.
    /// Every row of one page is decided on one committed sample, whatever
    /// the page's length; the borrow ends before the reply is serialized.
    pub(super) fn permits_directory_actions(
        &self,
        cluster_id: &str,
        actor: &BrokerActor,
        app_id: &str,
        questions: &[DirectoryQuestion<'_>],
    ) -> Result<Vec<Answer>, BrokerError> {
        let now = self.policy_now_ns().map_err(BrokerError::failed)? / 1_000_000_000;
        let membership = self.membership.as_ref().ok_or_else(|| {
            BrokerError::failed("the action broker has no workspace authority".into())
        })?;
        membership
            .decide_in_workspace(cluster_id, |workspace| {
                let workspace = workspace
                    .ok_or_else(|| "the application workspace is no longer hosted".to_string())?;
                Ok::<Vec<Answer>, String>(
                    questions
                        .iter()
                        .map(|question| {
                            let node = tilo_actions::action_node(
                                &workspace.policy.node(),
                                app_id,
                                question.resource_kind,
                                question.resource,
                                question.field,
                                question.action,
                            );
                            actor.answer_in(workspace, &node, question.kind, now)
                        })
                        .collect(),
                )
            })
            .and_then(std::convert::identity)
            .map_err(BrokerError::failed)
    }
}
