//! A device's one record of each invocation it was asked for, by the invocation's id: who asked,
//! what they asked, in which workspace, when, how it stands, and the provider it runs at.
//!
//! However the device is asked about an invocation afterwards (on the connection that started it,
//! from another device of the person, over `/v1` or MCP, or as one of [`WORKSPACE_INVOCATIONS_PROVIDER`]'s actions),
//! it answers from this record, and the record asks the provider the call went to — on a thread
//! of its own ([`Invocations::refresh`]), never on the thread that answers that provider: a
//! provider the person's shell serves is reached over the link that reads these records. A host
//! that hands a call on to another host records where it went ([`Invocations::record`] again), so
//! following, cancelling and waiting reach the host that runs it with no map of its own.
//!
//! [`WORKSPACE_INVOCATIONS_PROVIDER`]: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER

#![cfg_attr(
    test,
    allow(
        clippy::string_slice,
        clippy::unreachable,
        reason = "in a test these are the assertion, not a hazard"
    )
)]

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use tilo_action_calls::settle_with;
use tilo_action_services::workspace_invocations::{
    CANCEL, Origin, RETRY, Spend, UNDO, WaitingReason,
};
use tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER;
use tilo_actions::remote::secret_arguments::{
    SecretAnswers, SecretParameters, secret_arguments, without_secrets,
};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, Completer,
    InvocationReceipt, InvocationState, InvokeArgument, InvokeRequest, MAX_CATALOGUE_PAGE,
    MAX_REMOTE_WAIT, Pending, ReceiptStatus, RemoteActionTarget, ResourceWake, RunningTool,
    pending,
};
use tilo_actions::{ActionFailure, InvocationId, InvocationUpdate};

/// How `invocation` ends when it was refused at its admission: `error` says why.
#[must_use]
pub fn failed(invocation: InvocationId, error: &ActionCallError) -> InvocationState {
    InvocationState::new(
        invocation,
        InvocationUpdate::Failed {
            invocation,
            error: ActionFailure {
                code: error.code().to_owned(),
                message: error.to_string(),
                details: None,
                retryable: false,
            },
        },
    )
}

/// How `invocation` ended, as the receipt it was answered with at once says: `None` for one
/// still running. A refusal ends the call without it running.
#[must_use]
pub fn ended_as(
    invocation: InvocationId,
    answered: &Result<InvocationReceipt, ActionCallError>,
) -> Option<InvocationState> {
    let status = match answered {
        Ok(receipt) => &receipt.status,
        Err(error) => return Some(failed(invocation, error)),
    };
    let update = match status {
        ReceiptStatus::Completed { output } => InvocationUpdate::Succeeded {
            invocation,
            output: output.clone(),
        },
        ReceiptStatus::Failed { error } => InvocationUpdate::Failed {
            invocation,
            error: error.clone(),
        },
        ReceiptStatus::Cancelled { message } => InvocationUpdate::Cancelled {
            invocation,
            message: message.clone(),
        },
        ReceiptStatus::Rejected { error } => return Some(failed(invocation, error)),
        ReceiptStatus::Accepted => return None,
    };
    Some(InvocationState::new(invocation, update))
}

/// Whether `caller` may write the resource an invocation was made from
/// ([`Recorded::origin`]): what a provider's own grant check answers at the moment it is
/// asked, so a person's access to that resource decides it then, never as it was.
pub type OriginWrites<'a> = dyn Fn(&Caller, &Origin) -> bool + 'a;

/// The most invocations a device keeps a record of; the oldest goes first.
const KEPT: usize = 4096;

/// How many of a provider's answers [`Invocations::refresh`] gathers before it keeps them
/// under one hold of the device's lock, rather than one hold for each.
const REFRESH_BATCH: usize = 32;

/// Why an invocation is not run again from its record: it keeps none of what it was asked with
/// that may be secret.
pub const NOT_KEPT: &str = "what it was asked with is not kept with its record: ask for it again";

/// Facet attached to a retried invocation's [`tilo_actions::ActionContext`] naming the original
/// invocation id, so once-only turns know an explicit user retry asked to run again.
pub const RETRY_FACET: &str = "tilo.retry_of";

pub use tilo_action_services::workspace_invocations::NO_HISTORY;

/// `state`, with what a secret answer said replaced by the word that it was given.
fn given(mut state: InvocationState) -> InvocationState {
    if let tilo_actions::InvocationUpdate::Succeeded { output, .. } = &mut state.update {
        *output = tilo_actions::ActionOutput {
            value: Some(serde_json::json!({ "given": true })),
            resources: Vec::new(),
        };
    }
    state
}

/// Where an invocation runs: the provider, and the caller it runs as there.
pub type Route = (Arc<dyn ActionProvider + Send + Sync>, Caller);

struct Delivery {
    route: Option<Route>,
    completed: bool,
}

impl Delivery {
    const UNROUTED: Self = Self {
        route: None,
        completed: false,
    };
    const COMPLETED_WRITE: Self = Self {
        route: None,
        completed: true,
    };

    fn routed(route: Route) -> Self {
        Self {
            route: Some(route),
            completed: false,
        }
    }
}

/// A call on a device-only resource remains observable by its caller, but never appears
/// among the workspace's invocations, even as a child of a listed call.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visibility {
    Workspace,
    Caller,
}

/// A provider took its part back, with or without a value to return.
#[derive(Clone)]
struct TakenBack(Option<serde_json::Value>);

/// One invocation as the device recorded it.
#[derive(Clone)]
pub struct Recorded {
    /// Who asked for it.
    pub caller: Caller,
    /// Who the workspace names as having asked: the same caller, or the agent the person's
    /// device handed the run to, which the caller alone does not say. Display only; who may
    /// follow and stop the call is [`Self::caller`].
    pub asked: Caller,
    pub request: InvokeRequest,
    /// The arguments [`Self::request`] was asked with that the record keeps none of, by name:
    /// those its action declares secret, or all where no descriptor of it was found.
    pub sealed: Vec<String>,
    /// The workspace it acts in, when it acts in one.
    pub workspace: Option<String>,
    visibility: Visibility,
    /// When it was asked for and when it ended, in ms since the epoch.
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    /// How it stood when last asked.
    pub state: Option<InvocationState>,
    /// How often its state was seen to change: what a follower waits past.
    pub changes: u64,
    /// It was answered as waiting for its person, and has not ended since: the call goes on and
    /// ends once they decide.
    pub waiting: bool,
    /// The resource the call was made from, when it named one: the caller's `$from`, else the
    /// conversation its turn belongs to. Whoever may write it may stop the invocation or run it
    /// again.
    pub origin: Option<Origin>,
    /// The invocation this one runs again, when it is a retry: the same action, arguments and
    /// caller, under a new id.
    pub retries: Option<InvocationId>,
    /// What a model call it made cost, as the model endpoint wrote it.
    pub spend: Option<Spend>,
    /// Whose calls are its steps, for one that works through calls of its own (an agent's
    /// turn): the execution they are made under, and the resource whose calls are not steps
    /// of it (the conversation its reply is written into) ([`Invocations::note_steps_under`]).
    pub steps_under: Option<(uuid::Uuid, String)>,
    /// What it changed was taken back, through its record's own history.
    pub undone: bool,
    /// Its own provider succeeded, even if another call it made still needs a retry.
    admission: Arc<()>,
    reversing: Reversal,
    own_taken: Option<TakenBack>,
    read: ReadState,
    /// Its answer is a secret ([`tilo_actions::SECRET_ANSWER_TAG`]): the record keeps neither what it
    /// was asked with nor what it answered, only that it was answered.
    pub secret: bool,
    /// Why it waits with no device running it yet ([`Invocations::record_waiting`]): it has no
    /// route until a device takes it, and then this is cleared.
    pub waiting_reason: Option<WaitingReason>,
    /// The device that carries it out: this one for a call it runs, another for one that device
    /// took ([`Invocations::record_elsewhere`]), `None` while no device runs it yet.
    pub executing_device: Option<[u8; 32]>,
    /// Where it runs. Absent while no device runs it here or after
    /// the part that supplied its provider has shut down.
    route: Option<Route>,
    /// How often the device itself said how it stands ([`Invocations::answered`]): what its
    /// provider was asked before that says is older, and is not kept over it.
    told: u64,
    /// Where it was recorded in the device's order of records: what the oldest ended record
    /// that the bound on kept records takes is found by, without reading the others.
    seq: u64,
}

/// A tool call an agent's session runs, as the device keeps it: how it stands, and
/// what its person stops.
struct ToolRun {
    invocation: InvocationId,
    inner: Mutex<RunState>,
    /// The person asked for it to stop, kept apart from the answer they hold: a call that
    /// answered in the same breath ends cancelled all the same.
    stopped: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// Everything one tool call's record answers, under one lock: its state, the stop the
/// session holds an answer to, and the readers waiting on it to move.
struct RunState {
    /// How it stands: running until the session says how it ended.
    state: InvocationState,
    /// Resolves the stop its person asked for, so the session answers the tool cancelled.
    stop: Option<tilo_actions::remote::Completer<Result<(), ActionCallError>>>,
    /// Readers waiting on it to move: told once it ended.
    changed: Vec<tilo_actions::remote::Completer<()>>,
}

impl ToolRun {
    fn started(invocation: InvocationId) -> Self {
        Self {
            invocation,
            inner: Mutex::new(RunState {
                state: InvocationState::new(
                    invocation,
                    tilo_actions::InvocationUpdate::Accepted { invocation },
                ),
                stop: None,
                changed: Vec::new(),
            }),
            stopped: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    /// Whether its person asked for it to stop.
    fn stop_noted(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        std::sync::Arc::clone(&self.stopped)
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, RunState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn state(&self) -> InvocationState {
        self.inner().state.clone()
    }

    /// The answer to the person's stop: ready at once once the call ended and there is nothing
    /// to stop.
    fn stopped(&self) -> Pending<Result<(), ActionCallError>> {
        let (complete, stopped) = pending();
        let mut inner = self.inner();
        if inner.state.update.is_terminal() || inner.stop.is_some() {
            drop(inner);
            complete.complete(Ok(()));
            return stopped;
        }
        inner.stop = Some(complete);
        stopped
    }

    /// Stop the call: the session answers it cancelled, and it ends.
    fn stop(&self) -> Pending<Result<(), ActionCallError>> {
        self.stopped
            .store(true, std::sync::atomic::Ordering::Release);
        let asked = self.inner().stop.take();
        if let Some(asked) = asked {
            asked.complete(Ok(()));
        }
        Pending::ready(Ok(()))
    }

    /// The call ended: `stopped` where its person stopped it. A reader following it is told.
    fn finish(&self, stopped: bool) {
        let mut inner = self.inner();
        if inner.state.update.is_terminal() {
            return;
        }
        let invocation = self.invocation;
        inner.state = InvocationState::new(
            invocation,
            if stopped {
                tilo_actions::InvocationUpdate::Cancelled {
                    invocation,
                    message: Some("its person stopped it".to_owned()),
                }
            } else {
                tilo_actions::InvocationUpdate::Succeeded {
                    invocation,
                    output: tilo_actions::ActionOutput::default(),
                }
            },
        );
        let waiting = std::mem::take(&mut inner.changed);
        drop(inner);
        for changed in waiting {
            changed.complete(());
        }
    }

    /// Resolves once the call ends.
    fn changed(&self) -> Pending<()> {
        let (complete, changed) = pending();
        let mut inner = self.inner();
        if inner.state.update.is_terminal() {
            drop(inner);
            complete.complete(());
            return changed;
        }
        inner.changed.push(complete);
        changed
    }
}

/// The provider a tool call's record names: it answers how the call stands and stops it as its
/// person asks, and runs no action itself.
struct ToolRoute(std::sync::Arc<ToolRun>);

impl ActionProvider for ToolRoute {
    fn query(
        &self,
        _caller: &Caller,
        _query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Err(ActionCallError::Unavailable {
            reason: "a tool call is no action of a provider".to_owned(),
        }))
    }

    fn invoke(
        &self,
        _caller: &Caller,
        _request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        Pending::ready(Err(ActionCallError::Unavailable {
            reason: "a tool call is no action of a provider".to_owned(),
        }))
    }

    fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
        Some(self.0.state())
    }

    fn next_change(&self, _caller: &Caller, _id: &InvocationId) -> Option<Pending<()>> {
        Some(self.0.changed())
    }

    fn cancel(&self, _caller: &Caller, _id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        self.0.stop()
    }
}

/// Where a read or a listing takes up the work it does past the device's lock, as a test
/// watches it ([`Invocations::past_the_lock`]): the device whose lock it is.
#[cfg(test)]
type PastTheLock = Arc<dyn Fn(&Invocations) + Send + Sync>;

/// The invocations one device was asked for.
#[derive(Default)]
pub struct Invocations {
    kept: Arc<Mutex<Kept>>,
    /// What each call's action declares secret, as the device's dispatch reads it from its
    /// registry of actions ([`Self::keep_no_secrets`]): no record here keeps those arguments.
    secrets: std::sync::OnceLock<SecretParameters>,
    /// Whether each call's action answers a secret, as the device's dispatch reads its
    /// declaration ([`Self::keep_secret_answers`]): no record here keeps its answer.
    answers: std::sync::OnceLock<SecretAnswers>,
    /// This device's key, once its embedder named it ([`Self::runs_on`]): what every call it
    /// runs names as the device that carries it out.
    device: std::sync::OnceLock<[u8; 32]>,
    /// What a test watches a read or a listing take up where it no longer holds the device's
    /// lock ([`Self::past_the_lock`]): production sets none.
    #[cfg(test)]
    past_the_lock: Option<PastTheLock>,
}

/// A status provider follows an accepted call until the provider running it
/// answers directly. The latter still owns its history and retries.
struct Following {
    execution: Route,
    finished: Box<dyn FnOnce() + Send>,
}

#[derive(Default)]
struct Kept {
    observations: Vec<std::sync::Weak<dyn CloseObservation>>,
    following: HashMap<InvocationId, Following>,
    /// Shutdown is final for this log. A late response must not reconnect
    /// it to a provider of the previous person.
    routes_closed: bool,
    by_id: HashMap<InvocationId, Arc<Recorded>>,
    /// Every record kept, by where it was recorded: what a listing reads, oldest first.
    order: BTreeMap<u64, InvocationId>,
    /// The ended records that the bound on kept records may take, by where they were recorded:
    /// the first is the one the bound takes.
    ended: BTreeMap<u64, InvocationId>,
    /// Where the next record goes in `order` ([`Recorded::seq`]).
    next_seq: u64,
    /// Readers of a workspace's invocations, by the workspace: each woken once by the next
    /// invocation recorded there or heard to change ([`Invocations::watch`]).
    watching: Vec<(String, ResourceWake)>,
    /// The records [`Invocations::refresh`] asks a provider about now: each is asked once at a
    /// time, so a reader that reads again while its answer is on the way asks no second time.
    refreshing: std::collections::HashSet<InvocationId>,
}

impl Kept {
    /// The record of `id`, as it stands now, kept alive past the lock: taking it is all a reader
    /// does under the lock, and copying what it holds, filtering or serialising it is done once
    /// the lock is back.
    fn record(&self, id: &InvocationId) -> Option<Arc<Recorded>> {
        self.by_id.get(id).cloned()
    }

    /// The ended record the bound takes next: the oldest one still kept, and where it was
    /// recorded. An id whose record is gone, or was recorded again since, is passed over.
    fn take_ended(&mut self) -> Option<(u64, InvocationId)> {
        while let Some((seq, id)) = self.ended.pop_first() {
            let Some(recorded) = self.by_id.get(&id) else {
                continue;
            };
            if recorded.seq == seq && recorded.ended_ms.is_some() {
                return Some((seq, id));
            }
        }
        None
    }
}

/// Keep `state` as how `id` stands, as its provider says: a change is counted, an ending ends
/// the record, and the readers of its workspace are named to wake when it moved.
fn heard(
    kept: &mut Kept,
    id: &InvocationId,
    state: Option<InvocationState>,
    secret: bool,
) -> Vec<ResourceWake> {
    let ended = state
        .as_ref()
        .is_some_and(|state| state.update.is_terminal());
    let Some(recorded) = kept.by_id.get_mut(id) else {
        return Vec::new();
    };
    let recorded = Arc::make_mut(recorded);
    let state = if secret { state.map(given) } else { state };
    let moved = recorded.state.as_ref() != state.as_ref();
    if moved {
        recorded.changes = recorded.changes.saturating_add(1);
    }
    if ended && recorded.ended_ms.is_none() {
        recorded.ended_ms = Some(tilo_clock::unix_now_ms());
        kept.ended.insert(recorded.seq, *id);
    }
    recorded.state = state;
    let workspace = recorded.workspace.clone();
    match workspace {
        Some(workspace) if moved => {
            let (woken, still) = std::mem::take(&mut kept.watching)
                .into_iter()
                .partition(|(watched, _)| *watched == workspace);
            kept.watching = still;
            woken.into_iter().map(|(_, wake)| wake).collect()
        }
        _ => Vec::new(),
    }
}

/// Keep how each of `answered` stands, as its provider said, under one hold of the device's
/// lock: what [`Invocations::refresh`] gathered for the records it asked about.
fn kept_refreshed(
    kept: &Mutex<Kept>,
    answered: &mut Vec<(InvocationId, Option<InvocationState>, bool, u64)>,
) {
    if answered.is_empty() {
        return;
    }
    let mut held = kept.lock().unwrap_or_else(PoisonError::into_inner);
    let mut woken = Vec::new();
    for (id, state, secret, told) in answered.drain(..) {
        held.refreshing.remove(&id);
        // The device said how it stands since its provider was asked: that is newer.
        let current = held
            .by_id
            .get(&id)
            .is_some_and(|recorded| recorded.told == told);
        if current {
            woken.extend(heard(&mut held, &id, state, secret));
        }
    }
    drop(held);
    for wake in woken {
        wake.wake();
    }
}

/// A single live admission. Keeps no arguments or caller data.
#[derive(Clone)]
pub struct ReadAttempt(Arc<()>);

#[derive(Clone)]
enum ReadState {
    Unknown,
    Pending(ReadAttempt),
    Completed,
}

impl Invocations {
    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Check under the same lock as the change. Once the old providers
    /// have gone, their calls must not become waiting or remote calls.
    fn routing(&self) -> Option<std::sync::MutexGuard<'_, Kept>> {
        let kept = self.kept();
        (!kept.routes_closed).then_some(kept)
    }

    /// The part that served these calls has ended. Keep the receipts but
    /// release their providers, which can themselves hold this log. Even
    /// a completed invocation normally needs its route for undo or retry.
    pub fn close_routes(&self) {
        let mut kept = self.kept();
        kept.routes_closed = true;
        let observations = std::mem::take(&mut kept.observations);
        let following = std::mem::take(&mut kept.following);
        let routes = kept
            .by_id
            .values_mut()
            .filter(|entry| entry.route.is_some())
            .filter_map(|entry| Arc::make_mut(entry).route.take())
            .collect::<Vec<_>>();
        // A provider's teardown may itself finish calls in this log.
        drop(kept);
        drop(routes);
        for observation in observations.into_iter().filter_map(|weak| weak.upgrade()) {
            observation.close();
        }
        for follow in following.into_values() {
            (follow.finished)();
        }
    }

    /// Where a read or a listing takes up the work it does past the device's lock: deciding
    /// the caller it continues, copying the records and routes it answers with. A test's hook
    /// runs here and finds the lock free.
    #[cfg(test)]
    fn past_the_lock(&self) {
        if let Some(hook) = &self.past_the_lock {
            hook(self);
        }
    }

    /// Where a read or a listing takes up the work it does past the device's lock: production
    /// has nothing to do there.
    #[cfg(not(test))]
    #[expect(
        clippy::unused_self,
        reason = "a read and a listing call it the same in a test and out of one"
    )]
    fn past_the_lock(&self) {}

    /// Keep none of the arguments `secrets` names for a call's action, from now on: they reach
    /// the provider in the call alone, and one run again from its record is refused for want
    /// of them. Named once, by the device's dispatch.
    pub fn keep_no_secrets(&self, secrets: SecretParameters) {
        let _ = self.secrets.set(secrets);
    }

    /// Decide whether a call's action answers a secret ([`tilo_actions::SECRET_ANSWER_TAG`]) by
    /// `answers`, from now on: its declaration, as the device's dispatch reads it, keeps every
    /// record of the call from holding its answer, whoever asked and wherever it was dispatched.
    /// Named once, by the device's dispatch.
    pub fn keep_secret_answers(&self, answers: SecretAnswers) {
        let _ = self.answers.set(answers);
    }

    /// `request` as its record keeps it: without the arguments its action declares secret, or
    /// any where no descriptor of it is found, beside their names. A call of the vault's add by
    /// its address through the action registry carries the add's own arguments inside its
    /// `arguments`, and keeps none of the add's secrets either.
    fn journaled(&self, request: &InvokeRequest) -> (InvokeRequest, Vec<String>) {
        let names = self.secrets.get().map_or_else(Vec::new, |secrets| {
            secret_arguments(request, secrets(&request.target))
        });
        let (mut kept, taken) = without_secrets(request, &names);
        let mut sealed: Vec<String> = taken.keys().cloned().collect();
        if tilo_action_services::vault::calls_by_address(request, "add")
            && let Some(secrets) = self.secrets.get()
            && let InvokeArgument::Json(arguments) = &mut kept.argument
            && let Some(serde_json::Value::Object(inner)) = arguments.get_mut("arguments")
        {
            let add = tilo_action_services::vault::vault_target("add");
            let names = secrets(&add).unwrap_or_else(|| inner.keys().cloned().collect());
            for name in names {
                if inner.remove(&name).is_some() {
                    sealed.push(format!("arguments.{name}"));
                }
            }
        }
        (kept, sealed)
    }

    /// Follow an accepted call until the device answers it directly or records
    /// a new route. A completion can race the initial acceptance.
    pub fn follow_while_running(
        &self,
        id: InvocationId,
        observer: Route,
        finished: impl FnOnce() + Send + 'static,
    ) {
        let mut kept = self.kept();
        if !kept.routes_closed
            && !kept.following.contains_key(&id)
            && let Some(entry) = kept.by_id.get_mut(&id)
            && entry.ended_ms.is_none()
            && let Some(route) = Arc::make_mut(entry).route.as_mut()
        {
            let execution = std::mem::replace(route, observer);
            kept.following.insert(
                id,
                Following {
                    execution,
                    finished: Box::new(finished),
                },
            );
        } else {
            drop(kept);
            finished();
        }
    }

    /// Record that `caller` asked for `request` in `workspace`, running at `route`, as `asked`
    /// names the asking. Recorded again, the invocation keeps who asked and when, and runs
    /// where it was handed on to.
    pub fn record(
        &self,
        caller: &Caller,
        asked: &Caller,
        request: &InvokeRequest,
        workspace: Option<&str>,
        route: Route,
    ) {
        self.recorded(
            caller,
            asked,
            request,
            workspace,
            Delivery::routed(route),
            None,
        );
    }

    /// Record that `caller` asked for `request` in `workspace`, and that no device runs it yet,
    /// for `reason`: its person reads it as waiting, and why. Once a device takes it, recording it
    /// with its route ([`Self::record`]) turns this record into the run, under the same id.
    pub fn record_waiting(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        workspace: Option<&str>,
        reason: WaitingReason,
    ) {
        self.recorded(caller, caller, request, workspace, Delivery::UNROUTED, None);
        let Some(mut kept) = self.routing() else {
            return;
        };
        let Some(recorded) = kept.by_id.get_mut(&request.invocation) else {
            return;
        };
        let recorded = Arc::make_mut(recorded);
        if recorded.route.is_some() || recorded.waiting_reason == Some(reason) {
            return;
        }
        recorded.waiting_reason = Some(reason);
        let woken = woken_in(&mut kept, workspace);
        drop(kept);
        for wake in woken {
            wake.wake();
        }
    }

    /// Record that `caller` asked for `request` in `workspace`, and that `device`, another device
    /// than this one, took it: its person reads which device carries it out, and how it ended
    /// once that device says ([`Self::answered`]). It turns into this device's own run if this
    /// device takes it after all ([`Self::record`]).
    pub fn record_elsewhere(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        workspace: Option<&str>,
        device: [u8; 32],
    ) {
        self.recorded(caller, caller, request, workspace, Delivery::UNROUTED, None);
        let Some(mut kept) = self.routing() else {
            return;
        };
        let Some(recorded) = kept.by_id.get_mut(&request.invocation) else {
            return;
        };
        let recorded = Arc::make_mut(recorded);
        if recorded.route.is_some() || recorded.executing_device == Some(device) {
            return;
        }
        recorded.waiting_reason = None;
        recorded.executing_device = Some(device);
        recorded.changes = recorded.changes.saturating_add(1);
        let woken = woken_in(&mut kept, workspace);
        drop(kept);
        for wake in woken {
            wake.wake();
        }
    }

    /// How a call another device took ended, as that device kept it ([`Self::record_elsewhere`]):
    /// a call this device runs is told how it stands by its own route, never by this.
    pub fn ended_elsewhere(&self, state: InvocationState) {
        let id = state.invocation();
        let Some(mut kept) = self.routing() else {
            return;
        };
        let elsewhere = kept.by_id.get(&id).is_some_and(|recorded| {
            recorded.route.is_none() && recorded.executing_device.is_some()
        });
        if !elsewhere || !state.update.is_terminal() {
            return;
        }
        let woken = heard(&mut kept, &id, Some(state), false);
        drop(kept);
        for wake in woken {
            wake.wake();
        }
    }

    /// This device's key: every call it runs from now on names it as the device that carries the
    /// call out. Set once; a later key is ignored.
    pub fn runs_on(&self, device: [u8; 32]) {
        let _ = self.device.set(device);
    }

    /// Forget `id` while no device runs it yet ([`Self::record_waiting`]): it waits no more, and
    /// a run of it is kept where it runs. One another device took stays, naming that device.
    pub fn forget_waiting(&self, id: &InvocationId) {
        let Some(mut kept) = self.routing() else {
            return;
        };
        let Some(recorded) = kept.by_id.get(id) else {
            return;
        };
        if recorded.route.is_some() || recorded.executing_device.is_some() {
            return;
        }
        let workspace = recorded.workspace.clone();
        let seq = recorded.seq;
        kept.by_id.remove(id);
        kept.order.remove(&seq);
        let woken = woken_in(&mut kept, workspace.as_deref());
        drop(kept);
        for wake in woken {
            wake.wake();
        }
    }

    /// Keep only the address and outcome of a write completed by a device provider.
    /// There is no replay route. A call the dispatch already tracks keeps its own
    /// visibility, state and route, even if this receipt arrives more than once.
    pub fn record_completed_write(
        &self,
        caller: &Caller,
        workspace: &str,
        invocation: InvocationId,
        target: RemoteActionTarget,
    ) {
        let request = InvokeRequest {
            invocation,
            ..InvokeRequest::plain(target, serde_json::Map::new())
        };
        self.recorded(
            caller,
            caller,
            &request,
            Some(workspace),
            Delivery::COMPLETED_WRITE,
            None,
        );
    }

    /// [`Self::record`] for an invocation that runs `retries` again: what a retry records beside
    /// what it runs.
    fn recorded(
        &self,
        caller: &Caller,
        asked: &Caller,
        request: &InvokeRequest,
        workspace: Option<&str>,
        delivery: Delivery,
        retries: Option<InvocationId>,
    ) {
        let Delivery { route, completed } = delivery;
        let id = request.invocation;
        let secret = self.answers_a_secret(request);
        let (mut journaled, sealed) = self.journaled(request);
        if secret {
            // What it was asked with may be as telling as what it answered; neither is kept.
            journaled.argument = InvokeArgument::None;
        }
        let mut recorded = Recorded {
            caller: caller.clone(),
            asked: asked.clone(),
            request: journaled,
            sealed,
            workspace: workspace.map(str::to_owned),
            visibility: Visibility::Workspace,
            started_ms: tilo_clock::unix_now_ms(),
            ended_ms: None,
            state: None,
            changes: 0,
            waiting: false,
            origin: origin_of(caller, request),
            retries,
            spend: None,
            steps_under: None,
            undone: false,
            admission: Arc::new(()),
            reversing: Reversal::Idle,
            own_taken: None,
            read: ReadState::Unknown,
            secret,
            waiting_reason: None,
            executing_device: route.as_ref().and_then(|_| self.device.get().copied()),
            route,
            told: 0,
            seq: 0,
        };
        let Some(mut kept) = self.routing() else {
            return;
        };
        // A new route supersedes the follow (for example, a pending approval).
        if recorded.route.is_some() {
            kept.following.remove(&id);
        }
        if let Some(known) = kept.by_id.get_mut(&id) {
            let known = Arc::make_mut(known);
            // A run that waited for a device turns into the run once one takes it.
            if let Some(route) = recorded.route {
                let waited = known.waiting_reason.take().is_some() || known.route.is_none();
                known.read = ReadState::Unknown;
                known.admission = Arc::new(());
                known.route = Some(route);
                known.executing_device = recorded.executing_device;
                if waited {
                    known.started_ms = recorded.started_ms;
                    let woken = woken_in(&mut kept, workspace);
                    drop(kept);
                    for wake in woken {
                        wake.wake();
                    }
                }
            }
            return;
        }
        let seq = kept.next_seq;
        kept.next_seq = kept.next_seq.saturating_add(1);
        recorded.seq = seq;
        kept.by_id.insert(id, Arc::new(recorded));
        kept.order.insert(seq, id);
        // The bound takes the oldest ended record, and none that still runs: what a device
        // still carries out, or still waits to, is never forgotten under it.
        while kept.order.len() > KEPT {
            let Some((seq, oldest)) = kept.take_ended() else {
                break;
            };
            kept.by_id.remove(&oldest);
            kept.order.remove(&seq);
        }
        let woken = if completed {
            let update = tilo_actions::InvocationUpdate::Succeeded {
                invocation: id,
                output: tilo_actions::ActionOutput::default(),
            };
            heard(
                &mut kept,
                &id,
                Some(InvocationState::new(id, update)),
                false,
            )
        } else {
            woken_in(&mut kept, workspace)
        };
        drop(kept);
        for wake in woken {
            wake.wake();
        }
    }

    /// Whether `request`'s action answers a secret ([`Self::keep_secret_answers`]): kept out of
    /// every record of it, its answer and its arguments alike.
    fn answers_a_secret(&self, request: &InvokeRequest) -> bool {
        self.answers.get().map_or_else(
            || tilo_action_services::vault::answers_secret(request),
            |answers| answers(request),
        )
    }

    /// Wake `wake` once `workspace`'s invocations next change: another is recorded there, or
    /// one that has not ended changes at the provider it runs at. What a reader that follows a
    /// workspace's invocations waits on before it reads them again; watched before that read,
    /// so nothing recorded between the two is missed.
    ///
    /// Each provider is asked for its next change on a thread of its own: one a person's shell
    /// serves is reached over the link that reads these records, and asking it there would wait
    /// on the read it answers. A change landing before its ask is taken up reads at the
    /// deadline the reader named, never later.
    pub fn watch(&self, workspace: &str, wake: &ResourceWake) {
        let records: Vec<Arc<Recorded>> = {
            let mut kept = self.kept();
            kept.watching.retain(|(_, waiting)| waiting.waiting());
            kept.watching.push((workspace.to_owned(), wake.clone()));
            kept.by_id.values().cloned().collect()
        };
        let going: Vec<(InvocationId, Route)> = records
            .iter()
            .filter(|recorded| {
                recorded.workspace.as_deref() == Some(workspace) && recorded.ended_ms.is_none()
            })
            .filter_map(|recorded| Some((recorded.request.invocation, recorded.route.clone()?)))
            .collect();
        if going.is_empty() {
            return;
        }
        let wake = wake.clone();
        std::thread::spawn(move || {
            for (id, (provider, runs_as)) in going {
                if let Some(changed) = provider.next_change(&runs_as, &id) {
                    let wake = wake.clone();
                    changed.then(move |_| wake.wake());
                }
            }
        });
    }

    /// `caller`'s session starts the tool `tool` under `id` in `workspace`: kept as a call of
    /// the agent's tools, so its person reads it while it runs and may stop it. The answer the
    /// session holds around the tool's own work says how that ended.
    #[must_use]
    pub fn tool_started(
        &self,
        caller: &Caller,
        workspace: &str,
        id: InvocationId,
        tool: &str,
    ) -> RunningTool {
        let run = std::sync::Arc::new(ToolRun::started(id));
        let request = InvokeRequest {
            invocation: id,
            context: Some(tilo_actions::ActionContext {
                group: Some(tilo_actions::WorkGroup {
                    id: tool.to_owned(),
                    label: Some(tool.to_owned()),
                    kind: "agent-tool".to_owned(),
                    declared_id: None,
                    session: None,
                }),
                ..tilo_actions::ActionContext::default()
            }),
            ..InvokeRequest::plain(
                tilo_action_services::agent_tools::target(tilo_action_services::agent_tools::CALL),
                serde_json::Map::new(),
            )
        };
        let route: Route = (
            std::sync::Arc::new(ToolRoute(std::sync::Arc::clone(&run))),
            caller.clone(),
        );
        self.record(caller, caller, &request, Some(workspace), route);
        let ended = std::sync::Arc::clone(&run);
        RunningTool::new(run.stopped(), run.stop_noted(), move |stopped| {
            ended.finish(stopped);
        })
    }

    /// The record of `id`, as `caller` may read it: `None` when the device was not asked for it,
    /// or not by `caller` ([`Caller::continues`]): a call is followed and stopped by the caller
    /// that made it, never by another execution of the same person.
    #[must_use]
    pub fn get(&self, caller: &Caller, id: &InvocationId) -> Option<Recorded> {
        let recorded = self.kept().record(id);
        self.readable(caller, recorded)
    }

    /// Where `id`, which `caller` continues, runs: the provider and the caller it runs as.
    /// `None` for a call `caller` owns no record of, and for one no device runs yet.
    #[must_use]
    pub fn route_of(&self, caller: &Caller, id: &InvocationId) -> Option<Route> {
        self.get(caller, id)?.route
    }

    /// `recorded` as `caller` reads it, decided and copied past the device's lock: whether
    /// `caller` continues the record's caller copies both callers to compare them without
    /// their names, and a read that did that under the lock would hold it against every call
    /// the device carries.
    fn readable(&self, caller: &Caller, recorded: Option<Arc<Recorded>>) -> Option<Recorded> {
        self.past_the_lock();
        recorded
            .filter(|recorded| caller.continues(&recorded.caller))
            .map(|recorded| (*recorded).clone())
    }

    /// Whether `id`, a call this device recorded, ended: `None` for a call it keeps no record of.
    /// Whose call it is is not asked: the device's own writer asks it of every call it admits.
    #[must_use]
    pub fn ended(&self, id: &InvocationId) -> Option<bool> {
        let recorded = self.kept().record(id)?;
        Some(
            recorded
                .state
                .as_ref()
                .is_some_and(|state| state.update.is_terminal()),
        )
    }

    /// How `id` stands, as the device last heard it: its caller follows it, and anyone else
    /// reads nothing. What the provider says now is asked behind this answer
    /// ([`Self::refresh`]): the next read carries it.
    #[must_use]
    pub fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        let recorded = self.get(caller, id)?;
        self.refresh(&[*id]);
        recorded.state
    }

    /// Every workspace-visible invocation this device was asked for in `workspace`, oldest first, each as the
    /// device last heard it stands: what a listing of the workspace's invocations reads. The
    /// providers are asked behind this answer ([`Self::refresh`]), and a reader following the
    /// workspace hears of what they say through [`Self::watch`].
    ///
    /// This is the records alone, as the device keeps them. Which of them a caller may read is
    /// not decided here: the reader of a listing admits its caller and checks each record's
    /// address against what that caller's grants allow, before it reads this.
    #[must_use]
    pub fn listed(&self, workspace: &str) -> Vec<Recorded> {
        let ids: Vec<InvocationId> = {
            let kept = self.kept();
            kept.order
                .values()
                .filter(|id| {
                    kept.by_id.get(*id).is_some_and(|recorded| {
                        recorded.visibility == Visibility::Workspace
                            && recorded.workspace.as_deref() == Some(workspace)
                    })
                })
                .copied()
                .collect()
        };
        self.refresh(&ids);
        // What each record holds is copied once the lock is back, a batch at a time: a reader
        // listing every record leaves the device free to answer the calls it lists, without
        // holding a record that a call ending meanwhile would have to copy.
        let mut listed = Vec::with_capacity(ids.len());
        for batch in ids.chunks(64) {
            let records: Vec<Arc<Recorded>> = {
                let kept = self.kept();
                batch.iter().filter_map(|id| kept.record(id)).collect()
            };
            // Admission can resolve a device-only resource while the provider is refreshed.
            listed.extend(
                records
                    .iter()
                    .filter(|recorded| recorded.visibility == Visibility::Workspace)
                    .map(|recorded| self.copied(recorded)),
            );
        }
        listed
    }

    /// One workspace-visible record, with the same visibility checks as
    /// [`Self::listed`] before and after refreshing its provider. The reader
    /// must still apply the caller's current grants to the record.
    #[must_use]
    pub fn listed_one(&self, workspace: &str, id: &InvocationId) -> Option<Recorded> {
        let visible = || {
            self.kept().record(id).filter(|recorded| {
                recorded.visibility == Visibility::Workspace
                    && recorded.workspace.as_deref() == Some(workspace)
            })
        };
        visible()?;
        self.refresh(&[*id]);
        visible().map(|recorded| self.copied(&recorded))
    }

    /// `recorded` copied, past the device's lock: what a listing answers with, a batch of
    /// records taken under the lock and their copies made once it is back.
    fn copied(&self, recorded: &Recorded) -> Recorded {
        self.past_the_lock();
        recorded.clone()
    }

    /// The dispatch resolved this call to a resource kept only on its author's device.
    /// Keep its route and answer for the original caller, outside any workspace listing.
    pub fn keep_on_device(&self, workspace: &str, id: &InvocationId) {
        if let Some(recorded) = self.kept().by_id.get_mut(id)
            && recorded.workspace.as_deref() == Some(workspace)
        {
            Arc::make_mut(recorded).visibility = Visibility::Caller;
        }
    }

    /// Bind a record read to this delivery only. A replacement admission
    /// invalidates the previous answer even when its request is identical.
    pub fn admit_read(
        &self,
        request: &InvokeRequest,
        workspace: &str,
        caller: &Caller,
        contract: &tilo_actions::ActionContract,
    ) -> Option<ReadAttempt> {
        let mut kept = self.kept();
        let row = Arc::make_mut(kept.by_id.get_mut(&request.invocation)?);
        row.read = ReadState::Unknown;
        if row.workspace.as_deref() != Some(workspace)
            || row.route.as_ref().map(|route| &route.1) != Some(caller)
            || row.secret
            || !row.sealed.is_empty()
            || contract.kind != tilo_actions::ActionKind::Read
            || !contract.reads_resource()
            || !contract.effects.is_empty()
            || contract.can_be_undone()
            || contract.leaves()
            || contract
                .tags
                .iter()
                .any(|tag| tag == tilo_actions::IRREVERSIBLE_TAG)
            || contract.field.is_some()
            || contract.creates.is_some()
        {
            return None;
        }
        // The admitted call carries evidence in its context that the
        // earlier record need not have. Compare the call, never use that
        // evidence as identity. The route caller above is authenticated.
        let mut recorded = row.request.clone();
        if let (Some(before), Some(after)) = (&mut recorded.context, &request.context) {
            before.signed.clone_from(&after.signed);
        }
        if !recorded.same_invocation(request) {
            return None;
        }
        let attempt = ReadAttempt(Arc::new(()));
        row.read = ReadState::Pending(attempt.clone());
        drop(kept);
        Some(attempt)
    }

    /// Only a successful terminal from the same live admission qualifies.
    pub fn completed_read(&self, id: &InvocationId, attempt: &ReadAttempt) {
        if let Some(row) = self.kept().by_id.get_mut(id)
            && let ReadState::Pending(current) = &row.read
            && Arc::ptr_eq(&current.0, &attempt.0)
        {
            Arc::make_mut(row).read = ReadState::Completed;
        }
    }

    /// Note that the model call `id` made cost `spend`: what the model endpoint writes as it
    /// answers, so the listing says what a run paid for.
    pub fn note_spend(&self, id: &InvocationId, spend: Spend) {
        if let Some(recorded) = self.kept().by_id.get_mut(id) {
            Arc::make_mut(recorded).spend = Some(spend);
        }
    }

    /// Note that the calls made under `execution` are the steps of `id`, all but those of the
    /// resource `leaves_out`: what an agent's turn says of the calls its tools make, so its
    /// record lists them, and not the writes of its own reply.
    pub fn note_steps_under(&self, id: &InvocationId, execution: uuid::Uuid, leaves_out: &str) {
        if let Some(recorded) = self.kept().by_id.get_mut(id) {
            Arc::make_mut(recorded).steps_under = Some((execution, leaves_out.to_owned()));
        }
    }

    /// Forget what every record already kept of a secret answer: each of an action whose
    /// declaration answers a secret ([`Self::keep_secret_answers`]) keeps only that it was given.
    /// What the device's dispatch calls once it names them, so a record written before the
    /// declaration carried the tag holds none of the answer either.
    pub fn drop_secret_answers(&self) {
        let answers = self.answers.get();
        let mut kept = self.kept();
        for recorded in kept.by_id.values_mut() {
            let recorded = Arc::make_mut(recorded);
            let secret = recorded.secret
                || answers.is_some_and(|answers| answers(&recorded.request))
                || tilo_action_services::vault::answers_secret(&recorded.request);
            if secret {
                recorded.secret = true;
                recorded.request.argument = InvokeArgument::None;
                recorded.state = recorded.state.take().map(given);
            }
        }
    }

    /// Note that `id` answers a secret ([`tilo_actions::SECRET_ANSWER_TAG`]): its record forgets what
    /// it was asked with, and keeps of its answer only that it was given. The secret reaches its
    /// caller in the receipt alone.
    pub fn keep_secret(&self, id: &InvocationId) {
        if let Some(recorded) = self.kept().by_id.get_mut(id) {
            let recorded = Arc::make_mut(recorded);
            recorded.secret = true;
            recorded.request.argument = InvokeArgument::None;
            recorded.state = recorded.state.take().map(given);
        }
    }

    /// Note that `id` was answered as waiting for its person: the call goes on and ends once
    /// they decide.
    pub fn note_waiting(&self, id: &InvocationId) {
        if let Some(recorded) = self.kept().by_id.get_mut(id) {
            Arc::make_mut(recorded).waiting = true;
        }
    }

    /// Ask each of `ids` how it stands at the provider it runs at, on a thread of its own: the
    /// reader is answered from the store now ([`Self::listed`], [`Self::observe`]), what the
    /// provider says is kept here, and the workspace's readers are woken ([`Self::watch`]).
    ///
    /// Never asked on the thread that answered it: a provider a person's shell serves is reached
    /// over the very link that reads these records, so asking it there would wait on the read it
    /// answers. A record already ended, or already being asked about, is not asked again.
    fn refresh(&self, ids: &[InvocationId]) {
        // Each record to ask is claimed under the lock; its route, and the caller it is asked
        // as, are taken past it, so no provider's caller is copied while the device is held.
        let asking: Vec<(InvocationId, Arc<Recorded>)> = {
            let mut kept = self.kept();
            let mut asking = Vec::new();
            for id in ids {
                let Some(recorded) = kept.record(id) else {
                    continue;
                };
                // One no device runs yet has no provider to ask.
                if recorded.route.is_none() || recorded.ended_ms.is_some() {
                    continue;
                }
                if !kept.refreshing.insert(*id) {
                    continue;
                }
                asking.push((*id, recorded));
            }
            drop(kept);
            asking
        };
        let mut going = Vec::with_capacity(asking.len());
        for (id, recorded) in asking {
            self.past_the_lock();
            match recorded.route.clone() {
                Some(route) => going.push((id, route, recorded.secret, recorded.told)),
                // No device runs it any more: nothing is asked, and nothing waits on an ask.
                None => {
                    self.kept().refreshing.remove(&id);
                }
            }
        }
        if going.is_empty() {
            return;
        }
        let kept = Arc::clone(&self.kept);
        std::thread::spawn(move || {
            let mut answered = Vec::with_capacity(REFRESH_BATCH);
            for (id, (provider, runs_as), secret, told) in going {
                let state = provider.observe(&runs_as, &id);
                answered.push((id, state, secret, told));
                // Kept in a batch, so the device is taken once for many answers rather than
                // once for each: a reader of its records is not kept behind the asks.
                if answered.len() >= REFRESH_BATCH {
                    kept_refreshed(&kept, &mut answered);
                }
            }
            kept_refreshed(&kept, &mut answered);
        });
    }

    /// `state`, how its call stands as the device itself knows it: as its provider answered it
    /// when it was sent, or as the device's own dispatch keeps it (asked, sent again on its
    /// person's yes, declined). What the record reads from now on, never what its provider was
    /// asked before: a call answered at once by a provider that keeps nothing of it to follow
    /// ends here, and one whose person answered its question no longer reads as asking them.
    pub fn answered(&self, state: InvocationState) {
        let id = state.invocation();
        let mut kept = self.kept();
        let follow = if state.update.is_terminal() {
            kept.following.remove(&id)
        } else {
            None
        };
        let Some(recorded) = kept.by_id.get_mut(&id) else {
            return;
        };
        let recorded = Arc::make_mut(recorded);
        // A terminal answer stops refreshes. Restore the execution route now,
        // even when nobody ever polled the status provider.
        let finished = follow.map(|follow| {
            let observer = recorded.route.replace(follow.execution);
            (observer, follow.finished)
        });
        recorded.told = recorded.told.saturating_add(1);
        if !matches!(
            state.update,
            tilo_actions::InvocationUpdate::Progress { .. }
        ) {
            recorded.waiting = false;
        }
        let secret = recorded.secret;
        let woken = heard(&mut kept, &id, Some(state), secret);
        drop(kept);
        if let Some((_observer, finished)) = finished {
            finished();
        }
        for wake in woken {
            wake.wake();
        }
    }

    /// What resolves when `id` next changes, at the provider it runs at.
    #[must_use]
    pub fn next_change(&self, caller: &Caller, id: &InvocationId) -> Option<Pending<()>> {
        let (provider, runs_as) = self.get(caller, id)?.route?;
        provider.next_change(&runs_as, id)
    }

    /// The answer to `request` when it asks one of [`WORKSPACE_INVOCATIONS_PROVIDER`]'s invocations to stop
    /// ([`CANCEL`]), to run again ([`RETRY`]), or to take back what it changed ([`UNDO`]): the
    /// invocation is the resource, by its id. `None` for any other request, a read included: a
    /// record is read through the record API, never as an action.
    ///
    /// A call is stopped, run again or taken back by its caller, by the person its agent works
    /// for, or by whoever `may_write_origin` says may write the resource it was made from.
    /// Anyone else is refused in words a person reads.
    ///
    /// Taking it back is the person's own act, not a run's: it rewrites the records under their
    /// name, where stopping a call or running it again only ends or starts one of theirs. So the
    /// person answers for a take-back as themselves, never through another live run of theirs,
    /// which borrows none of what this one wrote ([`Caller::continues`]).
    #[must_use]
    pub fn answer(
        self: &Arc<Self>,
        caller: &Caller,
        request: &InvokeRequest,
        may_write_origin: &OriginWrites<'_>,
    ) -> Option<Pending<Result<InvocationReceipt, ActionCallError>>> {
        let target = &request.target;
        let action = target.address.action.as_str();
        if target.provider != WORKSPACE_INVOCATIONS_PROVIDER
            || ![CANCEL, RETRY, UNDO].contains(&action)
        {
            return None;
        }
        let found = uuid::Uuid::parse_str(&target.address.resource)
            .ok()
            .and_then(|id| self.find(&InvocationId(id)));
        // Taken back, a work group's calls go as one: an agent session's run.
        let asked = match found {
            Some(recorded) => vec![recorded],
            None if action == UNDO => self.of_group(caller, &target.address.resource),
            None => Vec::new(),
        };
        let Some(recorded) = asked.first().cloned() else {
            return Some(Pending::ready(Err(ActionCallError::UnknownInvocation)));
        };
        if let Some(recorded) = asked
            .iter()
            .find(|recorded| !Self::may_manage(caller, recorded, may_write_origin, action == UNDO))
        {
            let verb = match action {
                RETRY => "run it again",
                UNDO => "take it back",
                _ => "stop it",
            };
            return Some(Pending::ready(Err(refused(verb, recorded.origin.as_ref()))));
        }
        if action == RETRY {
            return Some(Self::retry(self, &recorded, request.invocation));
        }
        if action == UNDO {
            let invocation = request.invocation;
            let taken = Self::take_back(self, &asked);
            let (complete, answer) = pending();
            taken.then(move |done| {
                complete.complete(match done {
                    Some(Ok(value)) => Ok(InvocationReceipt {
                        invocation,
                        status: ReceiptStatus::Completed {
                            output: tilo_actions::ActionOutput {
                                value,
                                ..tilo_actions::ActionOutput::default()
                            },
                        },
                    }),
                    Some(Err(error)) => Err(error),
                    None => Err(ActionCallError::Unavailable {
                        reason: "the record did not answer".into(),
                    }),
                });
            });
            return Some(answer);
        }
        let id = recorded.request.invocation;
        let Some((provider, runs_as)) = recorded.route else {
            return Some(Pending::ready(Err(runs_nowhere_yet())));
        };
        let invocation = request.invocation;
        Some(provider.cancel(&runs_as, &id).map(move |stopped| {
            stopped.map(|()| InvocationReceipt {
                invocation,
                status: ReceiptStatus::Completed {
                    output: tilo_actions::ActionOutput::default(),
                },
            })
        }))
    }

    /// Take back what the calls `asked` changed, and say so of their records: their own changes
    /// and those of every call made on their behalf ([`Self::selected`]), each through the
    /// history of the record that call changed. One call, or every call of a work group. They are
    /// taken back only when every one of them was; otherwise the answer says which were and which
    /// were not, and why, and asking again takes back what is left. The answer names what someone
    /// else changed since and stays.
    fn take_back(
        records: &Arc<Self>,
        asked: &[Recorded],
    ) -> Pending<Result<Option<serde_json::Value>, ActionCallError>> {
        let left: Vec<InvocationId> = asked
            .iter()
            .filter(|recorded| !recorded.undone)
            .map(|recorded| recorded.request.invocation)
            .collect();
        if left.is_empty() {
            return Pending::ready(Err(already_taken_back()));
        }
        let (complete, answer) = pending();
        let records = Arc::clone(records);
        let mut kept = records.kept();
        if kept.routes_closed
            || asked.iter().any(|old| {
                kept.by_id.get(&old.request.invocation).is_none_or(|now| {
                    !Arc::ptr_eq(&now.admission, &old.admission)
                        || now.seq != old.seq
                        || now.undone != old.undone
                        || now.workspace != old.workspace
                })
            })
        {
            return Pending::ready(Err(ActionCallError::NotReady));
        }
        let shares = Self::selected(&kept, &left);
        let reserved: HashMap<_, _> = left
            .iter()
            .copied()
            .chain(shares.iter().map(|s| s.invocation))
            .filter_map(|id| {
                kept.by_id
                    .get(&id)
                    .map(|row| (id, (row.seq, row.admission.clone())))
            })
            .collect();
        if reserved.keys().any(|id| {
            kept.by_id
                .get(id)
                .is_none_or(|row| row.reversing != Reversal::Idle)
        }) {
            return Pending::ready(Err(ActionCallError::NotReady));
        }
        for id in reserved.keys() {
            if let Some(row) = kept.by_id.get_mut(id) {
                Arc::make_mut(row).reversing = Reversal::Pending;
            }
        }
        drop(kept);
        let owner = Arc::new(Reservation {
            records: records.clone(),
            reserved,
        });
        taken_in_turn(owner.clone(), shares, Vec::new(), move |outcomes| {
            let mut kept = records.kept();
            if kept.routes_closed {
                drop(kept);
                return complete.complete(Err(ActionCallError::NotReady));
            }
            let current = owner.current(&kept);
            for (&id, &(seq, _)) in &owner.reserved {
                if let Some(row) = kept.by_id.get_mut(&id)
                    && row.seq == seq
                {
                    Arc::make_mut(row).reversing = Reversal::Idle;
                }
            }
            // Lost settlement after dispatch cannot safely authorize a second send.
            for (share, result) in &outcomes {
                if share.sent.load(std::sync::atomic::Ordering::Acquire)
                    && (!current || matches!(result, Err(ActionCallError::Unavailable { .. })))
                    && let Some(row) = kept.by_id.get_mut(&share.invocation)
                    && row.seq == share.seq
                {
                    Arc::make_mut(row).reversing = Reversal::Uncertain;
                }
            }
            let result = if current {
                let result = settled(&outcomes);
                Self::note_taken(&mut kept, &left, &outcomes, result.is_ok());
                result
            } else {
                Err(ActionCallError::NotReady)
            };
            drop(kept);
            complete.complete(result);
        });
        answer
    }

    /// The calls recorded in `caller`'s workspace as work of the group `group`
    /// ([`tilo_actions::WorkGroup::id`]), oldest first: an agent session's run.
    fn of_group(&self, caller: &Caller, group: &str) -> Vec<Recorded> {
        let records: Vec<Arc<Recorded>> = {
            let kept = self.kept();
            kept.order
                .values()
                .filter_map(|id| kept.record(id))
                .collect()
        };
        records
            .into_iter()
            .filter(|recorded| {
                recorded.workspace.as_deref() == caller.workspace()
                    && recorded
                        .request
                        .context
                        .as_ref()
                        .and_then(|context| context.group.as_ref())
                        .is_some_and(|work| work.id == group)
            })
            .map(|recorded| (*recorded).clone())
            .collect()
    }

    /// The calls whose changes taking `ids` back takes back, newest first: `ids` themselves, and
    /// every call made on their behalf ([`InvokeRequest::on_behalf_of`]), and on theirs, as the
    /// device recorded them. Each is taken back where it ran, by its own invocation id.
    #[cfg(test)]
    fn steps_of(&self, ids: &[InvocationId]) -> Vec<Share> {
        Self::selected(&self.kept(), ids)
    }
    fn selected(kept: &Kept, ids: &[InvocationId]) -> Vec<Share> {
        let (order, records): (Vec<InvocationId>, Vec<Arc<Recorded>>) = {
            (
                kept.order.values().copied().collect(),
                kept.by_id.values().cloned().collect(),
            )
        };
        let mut serving: std::collections::HashSet<InvocationId> = ids.iter().copied().collect();
        loop {
            let before = serving.len();
            for recorded in &records {
                if recorded
                    .request
                    .on_behalf_of
                    .is_some_and(|served| serving.contains(&served))
                {
                    serving.insert(recorded.request.invocation);
                }
            }
            if serving.len() == before {
                break;
            }
        }
        let by_id: HashMap<InvocationId, &Arc<Recorded>> = records
            .iter()
            .map(|recorded| (recorded.request.invocation, recorded))
            .collect();
        order
            .iter()
            .rev()
            .filter(|id| serving.contains(id))
            .filter_map(|id| by_id.get(id))
            // Expand first. A read has no inverse of its own, but a call it
            // made can have one. Keep all management checks on the roots.
            .filter(|row| !matches!(row.read, ReadState::Completed))
            // One no device ran changed nothing to take back.
            .filter_map(|recorded| {
                Some(Share {
                    admission: recorded.admission.clone(),
                    seq: recorded.seq,
                    sent: Arc::default(),
                    invocation: recorded.request.invocation,
                    already_taken: recorded.own_taken.clone(),
                    at: recorded.request.target.provider.clone(),
                    resource: recorded.request.target.address.resource.clone(),
                    route: recorded.route.clone()?,
                })
            })
            .collect()
    }

    /// A refusal leaves that call and every run containing it outstanding.
    /// Keep successful shares so a retry never undoes a provider's work twice.
    fn note_taken(kept: &mut Kept, roots: &[InvocationId], outcomes: &[Outcome], complete: bool) {
        let mut pending = std::collections::HashSet::new();
        for (share, outcome) in outcomes {
            if let Ok(value) = outcome {
                if let Some(row) = kept.by_id.get_mut(&share.invocation) {
                    Arc::make_mut(row).own_taken = Some(TakenBack(value.clone()));
                }
            } else if !matches!(outcome, Err(ActionCallError::Refused { reason }) if reason == NO_HISTORY)
            {
                let mut next = Some(share.invocation);
                while let Some(id) = next {
                    if !pending.insert(id) {
                        break;
                    }
                    next = kept.by_id.get(&id).and_then(|row| row.request.on_behalf_of);
                }
            }
        }
        for (share, outcome) in outcomes {
            if outcome.is_ok()
                && !pending.contains(&share.invocation)
                && let Some(row) = kept.by_id.get_mut(&share.invocation)
            {
                Arc::make_mut(row).undone = true;
            }
        }
        if complete {
            for id in roots {
                if let Some(row) = kept.by_id.get_mut(id) {
                    Arc::make_mut(row).undone = true;
                }
            }
        }
    }

    /// Run `recorded`'s action again under a new invocation id, as the caller that made it and
    /// with the same arguments and on-behalf-of, at the provider it ran at. The new record says
    /// it retries the old one, and the answer to `asked` names the new record's address. A
    /// request its caller signed on another device binds its first id and is not signed again
    /// here: the caller asks for it again from there.
    fn retry(
        records: &Arc<Self>,
        recorded: &Recorded,
        asked: InvocationId,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // A tool call is the session's, not an action with an address to ask again.
        if recorded.request.target.provider == tilo_action_services::agent_tools::PROVIDER {
            return Pending::ready(Err(ActionCallError::Refused {
                reason: "a tool call is not run again from its record: its agent asks it again"
                    .to_owned(),
            }));
        }
        if recorded.request.signed.is_some() {
            return Pending::ready(Err(ActionCallError::Refused {
                reason: "it was asked for from another device: run it again from there".to_owned(),
            }));
        }
        // Run again without what it was asked with, it would not be the call it was.
        if !recorded.sealed.is_empty() {
            return Pending::ready(Err(ActionCallError::Refused {
                reason: NOT_KEPT.to_owned(),
            }));
        }
        let Some(route) = recorded.route.clone() else {
            return Pending::ready(Err(runs_nowhere_yet()));
        };
        let original = recorded.request.invocation;
        let mut request = recorded.request.clone();
        request.invocation = InvocationId::new();
        let context = request
            .context
            .get_or_insert_with(tilo_actions::ActionContext::default);
        context.facets.retain(|facet| facet.key != RETRY_FACET);
        context.facets.push(tilo_actions::ActionFacet::new(
            RETRY_FACET,
            original.0.to_string(),
        ));
        let fresh = request.invocation;
        records.recorded(
            &recorded.caller,
            &recorded.asked,
            &request,
            recorded.workspace.as_deref(),
            Delivery::routed(route.clone()),
            Some(original),
        );
        let (provider, runs_as) = route;
        let records = Arc::clone(records);
        provider.invoke(&runs_as, request).map(move |result| {
            // The outer receipt names the retry. Its own record needs the
            // provider's answer: a synchronous provider may retain no state.
            if let Some(ended) = ended_as(fresh, &result) {
                records.answered(ended);
            }
            result.map(|_| InvocationReceipt {
                invocation: asked,
                status: ReceiptStatus::Completed {
                    output: tilo_actions::ActionOutput {
                        value: Some(serde_json::json!({
                            "invocation": fresh.0.to_string(),
                            "address": format!("{WORKSPACE_INVOCATIONS_PROVIDER}/{}", fresh.0),
                            "retries": original.0.to_string(),
                        })),
                        ..tilo_actions::ActionOutput::default()
                    },
                },
            })
        })
    }

    /// The record of `id`, whoever asked for it: what stopping or running it again reads before
    /// it decides who may.
    fn find(&self, id: &InvocationId) -> Option<Recorded> {
        let recorded = self.kept().record(id);
        recorded.map(|recorded| (*recorded).clone())
    }

    /// Whether `caller` may stop `recorded`, run it again or take it back: it is its caller
    /// ([`Caller::continues`]), the person the agent that made it works for, or someone who may
    /// write the resource it was made from, as `may_write_origin` reads it now.
    ///
    /// `takes_back` says the record's content is taken back, not only the call ended or started
    /// again: that is the person's own act, so their answer is never given through another live
    /// run of theirs than the one that made the call ([`another_run`]).
    fn may_manage(
        caller: &Caller,
        recorded: &Recorded,
        may_write_origin: &OriginWrites<'_>,
        takes_back: bool,
    ) -> bool {
        let person = |owner: &Caller| {
            agent_person_is(caller, owner) && !(takes_back && another_run(caller, recorded))
        };
        caller.continues(&recorded.caller)
            || person(&recorded.caller)
            // A session's call is made by its person's connection and asked as the agent the
            // session runs: the person it works for may stop it either way.
            || person(&recorded.asked)
            || recorded
                .origin
                .as_ref()
                .is_some_and(|origin| may_write_origin(caller, origin))
    }

    /// Stop every call still running in `workspace` that the agent `agent` made, as `caller`
    /// (the person the agent works for) asks: each at the provider it runs at, through
    /// [`Self::cancel`], and only those `caller` may manage.
    #[must_use]
    pub fn stop_agent(
        &self,
        caller: &Caller,
        workspace: &str,
        agent: &tilo_member_types::MemberId,
        may_write_origin: &OriginWrites<'_>,
    ) -> Vec<Pending<Result<(), ActionCallError>>> {
        let ids: Vec<InvocationId> = {
            let kept = self.kept();
            kept.order
                .values()
                .filter_map(|id| {
                    let recorded = kept.by_id.get(id)?;
                    if recorded.workspace.as_deref() != Some(workspace)
                        || recorded.ended_ms.is_some()
                        || !(recorded.caller.acting().member_id() == Some(agent)
                            || recorded.asked.acting().member_id() == Some(agent))
                    {
                        return None;
                    }
                    Some(*id)
                })
                .collect()
        };
        ids.into_iter()
            .filter_map(|id| self.cancel(caller, &id, may_write_origin))
            .collect()
    }

    /// Stop `id` at the provider it runs at, for a caller that may manage it. `None` when the
    /// device was asked for no such invocation.
    #[must_use]
    pub fn cancel(
        &self,
        caller: &Caller,
        id: &InvocationId,
        may_write_origin: &OriginWrites<'_>,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        let recorded = self.find(id)?;
        if !Self::may_manage(caller, &recorded, may_write_origin, false) {
            return Some(Pending::ready(Err(refused(
                "stop it",
                recorded.origin.as_ref(),
            ))));
        }
        let Some((provider, runs_as)) = recorded.route else {
            return Some(Pending::ready(Err(runs_nowhere_yet())));
        };
        Some(provider.cancel(&runs_as, id))
    }
}

/// An unavailable answer after dispatch is not evidence that a retry is safe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reversal {
    Idle,
    Pending,
    Uncertain,
}
struct Reservation {
    records: Arc<Invocations>,
    reserved: HashMap<InvocationId, (u64, Arc<()>)>,
}
impl Reservation {
    fn current(&self, kept: &Kept) -> bool {
        !kept.routes_closed
            && self.reserved.iter().all(|(id, (seq, stamp))| {
                kept.by_id
                    .get(id)
                    .is_some_and(|r| r.seq == *seq && Arc::ptr_eq(stamp, &r.admission))
            })
    }
}
/// One call whose changes an invocation's take-back takes back: its invocation id, the provider
/// it ran at and the resource it acted on, and the route it runs at.
struct Share {
    admission: Arc<()>,
    seq: u64,
    sent: Arc<std::sync::atomic::AtomicBool>,
    invocation: InvocationId,
    already_taken: Option<TakenBack>,
    at: String,
    resource: String,
    route: Route,
}

/// How taking back one share went: the share, and what its record answered or why it refused.
type Outcome = (Share, Result<Option<serde_json::Value>, ActionCallError>);

/// Take back `shares` one after the other, from the first, and call `done` with how each went.
fn taken_in_turn(
    owner: Arc<Reservation>,
    mut shares: Vec<Share>,
    mut outcomes: Vec<Outcome>,
    done: impl FnOnce(Vec<Outcome>) + Send + 'static,
) {
    while let Some(TakenBack(value)) = shares
        .first_mut()
        .and_then(|share| share.already_taken.take())
    {
        outcomes.push((shares.remove(0), Ok(value)));
    }
    if shares.is_empty() {
        done(outcomes);
        return;
    }
    let share = shares.remove(0);
    let at = TakeBack {
        at: &share.at,
        root: None,
        near: Some(&share.resource),
    };
    // A stale reservation or pre-dispatch deadline ends this traversal. A provider refusal
    // or a dispatched operation still settles through the usual retry accounting.
    let stop_traversal = Arc::new(std::sync::atomic::AtomicBool::new(false));
    lookup_history(
        &share.route,
        &at,
        &share.invocation.0.to_string(),
        None,
        Some(stop_traversal.clone()),
        Some(Dispatch {
            admission: share.admission.clone(),
            owner: owner.clone(),
            id: share.invocation,
            seq: share.seq,
            sent: share.sent.clone(),
        }),
    )
    .then(move |taken| {
        let taken = taken.unwrap_or_else(|| {
            Err(ActionCallError::Unavailable {
                reason: "the record did not answer".into(),
            })
        });
        outcomes.push((share, taken));
        if stop_traversal.load(std::sync::atomic::Ordering::Acquire) {
            done(outcomes);
        } else {
            taken_in_turn(owner, shares, outcomes, done);
        }
    });
}

/// The answer to an invocation's take-back from how each of its `outcomes` went: what the records
/// say someone else changed since and stays, by record, once every one was taken back; else
/// which records were taken back and which were not, and why. A record that offers no history
/// changed nothing to take back, unless none does.
fn settled(outcomes: &[Outcome]) -> Result<Option<serde_json::Value>, ActionCallError> {
    let none_kept = |error: &ActionCallError| matches!(error, ActionCallError::Refused { reason } if reason == NO_HISTORY);
    if outcomes
        .iter()
        .all(|(_, taken)| taken.as_ref().is_err_and(none_kept))
    {
        return Err(ActionCallError::Refused {
            reason: NO_HISTORY.to_owned(),
        });
    }
    let named = |share: &Share| share.at.clone();
    let mut kept = serde_json::Map::new();
    let (mut taken, mut refused) = (Vec::new(), Vec::new());
    for (share, outcome) in outcomes {
        match outcome {
            Ok(value) => {
                taken.push(named(share));
                if let Some(stays) = value.as_ref().and_then(|value| value.get("kept")) {
                    kept.insert(named(share), stays.clone());
                }
            }
            Err(error) if none_kept(error) => {}
            Err(error) => refused.push(format!("{}: {error}", named(share))),
        }
    }
    if refused.is_empty() {
        return Ok((!kept.is_empty()).then(|| serde_json::json!({ "kept": kept })));
    }
    let taken = if taken.is_empty() {
        "nothing was taken back".to_owned()
    } else {
        format!("taken back in {}", taken.join(", "))
    };
    Err(ActionCallError::Refused {
        reason: format!(
            "{taken}; not taken back in {}. Ask again to take back the rest",
            refused.join("; ")
        ),
    })
}

/// Where a run is taken back: `at` is the provider whose record holds the changes, `root` the
/// address prefix of the history action there when the provider keeps many records (a session's
/// own services), and `near` the resource the call acted on, whose own history (or the one
/// nearest it) is asked when the provider offers several.
pub struct TakeBack<'a> {
    pub at: &'a str,
    pub root: Option<&'a str>,
    pub near: Option<&'a str>,
}

/// Take back what the run `run` changed, through the record's own history, where `at` says.
/// `step` names the one change of that record to take back, as the record's own history names
/// it; absent to take back the run's whole share of the record. The answer is what the record
/// said it did.
///
/// The store's change history knows which changes a run made, so nothing is rebuilt here: the
/// record publishes the history verb `undo` with an `invocation` argument, and this runs it as
/// the route's caller. `#undo` and a decline both ask it, keyed by the invocation. The answer
/// says how taking it back went, not only that the verb was admitted: a host that runs it apart
/// is followed until it ends.
pub fn take_back_run(
    route: &Route,
    at: &TakeBack<'_>,
    run: &str,
    step: Option<&str>,
) -> Pending<Result<Option<serde_json::Value>, ActionCallError>> {
    lookup_history(route, at, run, step, None, None)
}

fn lookup_history(
    route: &Route,
    at: &TakeBack<'_>,
    run: &str,
    step: Option<&str>,
    stop_traversal: Option<Arc<std::sync::atomic::AtomicBool>>,
    dispatch: Option<Dispatch>,
) -> Pending<Result<Option<serde_json::Value>, ActionCallError>> {
    let (provider, runs_as) = route.clone();
    let query = CatalogueQuery {
        provider: Some(at.at.to_owned()),
        needle: UNDO.to_owned(),
        max_results: MAX_CATALOGUE_PAGE,
        ..CatalogueQuery::default()
    };
    let (complete, answer) = pending();
    HistorySearch {
        dispatch,
        stop_traversal,
        route: (provider, runs_as),
        query,
        root: at.root.map(str::to_owned),
        near: at.near.map(str::to_owned),
        seen: std::collections::BTreeSet::new(),
        rows: Vec::new(),
        until: tilo_clock::now()
            .checked_add(MAX_REMOTE_WAIT)
            .unwrap_or_else(tilo_clock::now),
        run: run.to_owned(),
        step: step.map(str::to_owned),
        complete,
    }
    .next();
    answer
}

// The provider may retain its answer indefinitely. Leave only an empty
// slot there when this log closes. Drop continuations outside both locks.
trait CloseObservation: Send + Sync {
    fn close(&self);
}
struct Observation<T>(Mutex<Option<Completer<T>>>);
impl<T: Send + 'static> Observation<T> {
    fn register(records: &Invocations) -> (Option<Arc<Self>>, Pending<T>) {
        let (send, answer) = pending();
        let slot = Arc::new(Self(Mutex::new(Some(send))));
        let Some(mut kept) = records.routing() else {
            return (None, answer);
        };
        kept.observations.retain(|weak| weak.strong_count() != 0);
        let erased: Arc<dyn CloseObservation> = slot.clone();
        kept.observations.push(Arc::downgrade(&erased));
        drop(kept);
        (Some(slot), answer)
    }
}
impl<T> Observation<T> {
    fn take(&self) -> Option<Completer<T>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}
impl<T: Send> CloseObservation for Observation<T> {
    fn close(&self) {
        drop(self.take());
    }
}

#[derive(Clone)]
struct ScopedRoute {
    provider: Arc<dyn ActionProvider + Send + Sync>,
    records: Arc<Invocations>,
}
impl ScopedRoute {
    fn observe_until_close<T: Send + 'static>(&self, source: Pending<T>) -> Pending<T> {
        let (slot, answer) = Observation::register(&self.records);

        let Some(slot) = slot else {
            return answer;
        };
        let interest = Arc::downgrade(&slot);
        source.then_while_wanted(
            move |result| {
                if let (Some(send), Some(value)) = (slot.take(), result) {
                    send.complete(value);
                }
            },
            move || {
                interest.upgrade().is_some_and(|slot| {
                    slot.0
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .as_ref()
                        .is_some_and(|send| !send.is_abandoned())
                })
            },
        );
        answer
    }
}
// settle_with owns a provider while its change signal is parked. Scope
// that signal too, so shutdown wakes the wait without cancelling the action.
impl ActionProvider for ScopedRoute {
    fn query(
        &self,
        c: &Caller,
        q: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        self.observe_until_close(self.provider.query(c, q))
    }
    fn invoke(
        &self,
        c: &Caller,
        q: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.observe_until_close(self.provider.invoke(c, q))
    }
    fn observe(&self, c: &Caller, id: &InvocationId) -> Option<InvocationState> {
        drop(self.records.routing()?);
        self.provider.observe(c, id)
    }
    fn next_change(&self, c: &Caller, id: &InvocationId) -> Option<Pending<()>> {
        drop(self.records.routing()?);
        self.provider
            .next_change(c, id)
            .map(|p| self.observe_until_close(p))
    }
    fn cancel(&self, c: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        self.provider.cancel(c, id)
    }
}

struct Dispatch {
    admission: Arc<()>,
    owner: Arc<Reservation>,
    id: InvocationId,
    seq: u64,
    sent: Arc<std::sync::atomic::AtomicBool>,
}
impl Dispatch {
    fn current(&self, route: &Route, send: bool) -> bool {
        let kept = self.owner.records.kept();
        let valid = self.owner.current(&kept)
            && kept.by_id.get(&self.id).is_some_and(|row| {
                Arc::ptr_eq(&row.admission, &self.admission)
                    && row.seq == self.seq
                    && row.reversing == Reversal::Pending
                    && row.route.as_ref().is_some_and(|(provider, caller)| {
                        Arc::ptr_eq(provider, &route.0) && caller == &route.1
                    })
            });
        if valid && send {
            self.sent.store(true, std::sync::atomic::Ordering::Release);
        }
        drop(kept);
        valid
    }
}
struct HistorySearch {
    stop_traversal: Option<Arc<std::sync::atomic::AtomicBool>>,
    dispatch: Option<Dispatch>,
    route: Route,
    query: CatalogueQuery,
    root: Option<String>,
    near: Option<String>,
    seen: std::collections::BTreeSet<Vec<u8>>,
    rows: Vec<tilo_actions::remote::CatalogueRow>,
    until: tilo_clock::time::Instant,
    run: String,
    step: Option<String>,
    complete: Completer<Result<Option<serde_json::Value>, ActionCallError>>,
}

impl HistorySearch {
    fn provider(&self) -> Arc<dyn ActionProvider + Send + Sync> {
        if let Some(dispatch) = &self.dispatch {
            Arc::new(ScopedRoute {
                provider: self.route.0.clone(),
                records: dispatch.owner.records.clone(),
            })
        } else {
            self.route.0.clone()
        }
    }
    fn expire(self) {
        if let Some(stop_traversal) = self.stop_traversal {
            stop_traversal.store(true, std::sync::atomic::Ordering::Release);
        }
        self.complete.complete(Err(ActionCallError::Unavailable {
            reason: "History lookup timed out before Undo was sent".into(),
        }));
    }
    fn next(self) {
        use tilo_actions::remote::PendingPoll;
        if self.complete.is_abandoned() {
            return;
        }
        if tilo_clock::now() >= self.until {
            return self.expire();
        }
        if self
            .dispatch
            .as_ref()
            .is_some_and(|d| !d.current(&self.route, false))
        {
            if let Some(stop) = self.stop_traversal {
                stop.store(true, std::sync::atomic::Ordering::Release);
            }
            return self.complete.complete(Err(ActionCallError::NotReady));
        }
        let mut lookup = self.route.0.query(&self.route.1, self.query.clone());
        match lookup.poll_ready() {
            PendingPoll::Ready(value) => self.received(Some(value)),
            PendingPoll::Abandoned => self.received(None),
            PendingPoll::Waiting => {
                drop(tilo_rt::app().spawn(async move {
                    use std::pin::Pin;
                    use std::task::Poll;
                    // Own the pending answer, so expiry releases the provider's interest.
                    let result = {
                        let mut shutdown = self
                            .dispatch
                            .as_ref()
                            .map(|d| Observation::<()>::register(&d.owner.records));
                        let mut gone = std::pin::pin!(self.complete.abandoned());
                        let mut timer = std::pin::pin!(tilo_rt::sleep(
                            self.until.saturating_duration_since(tilo_clock::now())
                        ));
                        std::future::poll_fn(|cx| {
                            if shutdown
                                .as_mut()
                                .is_some_and(|(_, signal)| Pin::new(signal).poll(cx).is_ready())
                            {
                                return Poll::Ready(Some(None));
                            }
                            if gone.as_mut().poll(cx).is_ready()
                                || timer.as_mut().poll(cx).is_ready()
                            {
                                return Poll::Ready(None);
                            }
                            Pin::new(&mut lookup).poll(cx).map(Some)
                        })
                        .await
                    };
                    drop(lookup);
                    if self.complete.is_abandoned() {
                        return;
                    }
                    match result {
                        Some(value) => self.received(value),
                        None => self.expire(),
                    }
                }));
            }
        }
    }
    fn received(self, answer: Option<Result<CataloguePage, ActionCallError>>) {
        if self.complete.is_abandoned() {
            return;
        }
        if tilo_clock::now() >= self.until {
            return self.expire();
        }
        match answer.unwrap_or(Err(ActionCallError::NotReady)) {
            Err(error) => self.complete.complete(Err(error)),
            Ok(page) => self.page(page),
        }
    }

    fn page(mut self, page: CataloguePage) {
        let incomplete = || ActionCallError::Unavailable {
            reason: "The record's history could not be verified".into(),
        };
        if let Some(reason) = page.unavailable {
            return self
                .complete
                .complete(Err(ActionCallError::Unavailable { reason }));
        }
        if page.stale_cursor
            || page.exhausted != page.next_cursor.is_empty()
            || (page.exhausted && page.budget_exhausted)
            || self
                .query
                .revision
                .as_ref()
                .is_some_and(|rev| rev != &page.revision)
            || page.rows.len() > self.query.max_results as usize
            || page
                .rows
                .iter()
                .any(|r| Some(&r.provider) != self.query.provider.as_ref() || r.offered.is_some())
        {
            return self.complete.complete(Err(incomplete()));
        }
        if let Some(address) = self.query.target.take() {
            let [row] = page.rows.as_slice() else {
                return self.complete.complete(Err(incomplete()));
            };
            if !page.exhausted
                || !row.action.as_ref().is_some_and(|a| {
                    a.address == address
                        && a.contract.availability.is_available()
                        && a.params.iter().any(|p| p.name == "invocation")
                })
            {
                return self.complete.complete(Err(incomplete()));
            }
            return self.invoke(row.provider.clone(), address, page.revision);
        }
        let earlier = self.rows.len();
        self.rows.extend(
            page.rows
                .into_iter()
                .filter(|r| r.action.as_ref().is_some_and(|a| a.address.action == UNDO)),
        );
        if !page.exhausted {
            // A work-limited page can carry a valid continuation. Bound even
            // providers which issue distinct cursors without making progress.
            if page.revision.is_empty()
                || self.seen.len() >= 15
                || !self.seen.insert(page.next_cursor.clone())
            {
                return self.complete.complete(Err(incomplete()));
            }
            self.query.cursor = page.next_cursor;
            self.query.revision = Some(page.revision);
            return self.next();
        }
        let (provider, address) =
            match undo_action(&self.rows, self.root.as_deref(), self.near.as_deref()) {
                Ok(target) => target,
                Err(error) => return self.complete.complete(Err(error)),
            };
        // Only a target retained from an older page needs re-resolution.
        // A final-page offer is already current, just as on a single page.
        if self.rows.iter().take(earlier).any(|row| {
            row.action
                .as_ref()
                .is_some_and(|action| action.address == address)
        }) {
            self.query =
                CatalogueQuery::resolve(&RemoteActionTarget { provider, address }, page.revision);
            self.rows.clear();
            return self.next();
        }
        self.invoke(provider, address, page.revision);
    }

    fn invoke(mut self, provider: String, address: tilo_actions::ActionAddress, revision: String) {
        if self.complete.is_abandoned() {
            return;
        }
        let mut arguments = serde_json::Map::new();
        arguments.insert(
            "invocation".to_owned(),
            serde_json::Value::String(std::mem::take(&mut self.run)),
        );
        if let Some(step) = self.step.take() {
            arguments.insert("step".to_owned(), serde_json::Value::String(step));
        }
        let mut request = InvokeRequest::plain(RemoteActionTarget { provider, address }, arguments);
        // Only a single unversioned legacy page can have no revision here.
        request.revision = (!revision.is_empty()).then_some(revision);
        if tilo_clock::now() >= self.until {
            return self.expire();
        }
        if !self.complete.is_abandoned() {
            if self
                .dispatch
                .as_ref()
                .is_some_and(|d| !d.current(&self.route, true))
            {
                if let Some(stop) = self.stop_traversal {
                    stop.store(true, std::sync::atomic::Ordering::Release);
                }
                return self.complete.complete(Err(ActionCallError::NotReady));
            }
            asked_until_ended(
                &(self.provider(), self.route.1.clone()),
                request,
                self.complete,
            );
        }
    }
}

/// Take back what the invocation `record` changed through its record's `undo` on the workspace's
/// invocations, or what every call of the work group `record` names changed: an agent session's
/// run. The answer is the record's, once it ended.
pub fn undo_recorded(
    route: &Route,
    record: &str,
) -> Pending<Result<Option<serde_json::Value>, ActionCallError>> {
    let target = RemoteActionTarget {
        provider: WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
        address: tilo_actions::ActionAddress::new(record.to_owned(), UNDO),
    };
    let (complete, answer) = pending();
    asked_until_ended(
        route,
        InvokeRequest::plain(target, serde_json::Map::new()),
        complete,
    );
    answer
}

/// Run `request` at `route`, and complete `complete` with how it went once it ended.
fn asked_until_ended(
    route: &Route,
    request: InvokeRequest,
    complete: Completer<Result<Option<serde_json::Value>, ActionCallError>>,
) {
    let (provider, runs_as) = route.clone();
    let following = Arc::clone(&provider);
    let across = runs_as.clone();
    provider
        .invoke(&runs_as, request)
        .then(move |answered| match answered {
            None => complete.complete(Err(ActionCallError::Unavailable {
                reason: "the record did not answer".into(),
            })),
            Some(Err(error)) => complete.complete(Err(error)),
            // A record whose host keeps its history apart admits the verb before it runs it:
            // the caller hears how taking it back went once the changes are gone.
            Some(Ok(receipt)) => followed(following, across, receipt, complete),
        });
}

/// Complete `done` with how taking back `receipt` went, once what it admitted ended: a host that
/// only accepted the record's `undo` is followed at `provider`, for as long as it runs, until it
/// says how it went ([`tilo_action_calls::settle_with`]). A provider that cannot say how it stands leaves it
/// running.
fn followed(
    provider: Arc<dyn ActionProvider + Send + Sync>,
    runs_as: Caller,
    receipt: InvocationReceipt,
    done: Completer<Result<Option<serde_json::Value>, ActionCallError>>,
) {
    if !matches!(receipt.status, ReceiptStatus::Accepted) || done.is_abandoned() {
        done.complete(taken(receipt.status));
        return;
    }
    let now = tilo_clock::now();
    let until = now.checked_add(MAX_REMOTE_WAIT).unwrap_or(now);
    settle_with(&provider, &runs_as, receipt.invocation, None, until).then(move |state| {
        match state.flatten() {
            // Still running when a wait ran out: follow it again, as long as it runs.
            Some(state) if !state.is_terminal() && tilo_clock::now() >= until => {
                followed(provider, runs_as, state.receipt(), done);
            }
            Some(state) => done.complete(taken(state.receipt().status)),
            None => done.complete(taken(ReceiptStatus::Accepted)),
        }
    });
}

/// Prefer the exact resource. A shared byte prefix cannot distinguish
/// unrelated records, so tied alternatives must remain ambiguous.
fn undo_action(
    rows: &[tilo_actions::remote::CatalogueRow],
    root: Option<&str>,
    near: Option<&str>,
) -> Result<(String, tilo_actions::ActionAddress), ActionCallError> {
    let mut found: Option<(bool, bool, &tilo_actions::remote::CatalogueRow)> = None;
    let mut tied = false;
    for row in rows {
        let Some(action) = &row.action else {
            continue;
        };
        if action.address.action != UNDO
            || root.is_some_and(|root| !action.address.resource.starts_with(root))
        {
            continue;
        }
        let named = action.params.iter().any(|param| param.name == "invocation");
        let rank = (named, near == Some(action.address.resource.as_str()));
        if found.is_none_or(|(named, shared, _)| rank > (named, shared)) {
            tied = false;
            found = Some((rank.0, rank.1, row));
        } else if found.is_some_and(|(named, shared, _)| rank == (named, shared)) {
            tied = true;
        }
    }
    let (named, _, row) = found.ok_or_else(|| ActionCallError::Refused {
        reason: NO_HISTORY.to_owned(),
    })?;
    let action = row.action.as_ref().ok_or(ActionCallError::NotReady)?;
    if tied || !named || !action.contract.availability.is_available() {
        return Err(ActionCallError::NotReady);
    }
    Ok((row.provider.clone(), action.address.clone()))
}

/// How taking back ended, and what the record said it did.
fn taken(status: ReceiptStatus) -> Result<Option<serde_json::Value>, ActionCallError> {
    match status {
        ReceiptStatus::Completed { output } => Ok(output.value),
        ReceiptStatus::Failed { error } => Err(ActionCallError::Refused {
            reason: error.message,
        }),
        ReceiptStatus::Rejected { error } => Err(error),
        ReceiptStatus::Cancelled { .. } => Err(ActionCallError::Refused {
            reason: "taking it back was stopped".into(),
        }),
        ReceiptStatus::Accepted => Err(ActionCallError::Unavailable {
            reason: "taking it back is still running".into(),
        }),
    }
}

/// Why an invocation whose changes are gone is not taken back again.
fn already_taken_back() -> ActionCallError {
    ActionCallError::Refused {
        reason: "what this invocation changed is already taken back".into(),
    }
}

/// The resource `caller` made `request` from, when the call named one: its `$from`, else the
/// conversation the caller's turn belongs to.
fn origin_of(caller: &Caller, request: &InvokeRequest) -> Option<Origin> {
    if let InvokeArgument::Json(arguments) = &request.argument
        && let Some(from) = arguments
            .get(tilo_actions::params::FROM_ARGUMENT)
            .and_then(tilo_actions::params::MadeFrom::from_json)
        && let Some(origin) = Origin::parse(&from.resource, Some(&from.kind))
    {
        return Some(origin);
    }
    caller
        .turn()
        .and_then(|turn| Origin::parse(&turn.conversation, None))
}

/// Why an invocation that waits for a device is neither stopped nor run again from its record:
/// no device runs it yet. Stopping their work on a device, or allowing one, is what moves it.
fn runs_nowhere_yet() -> ActionCallError {
    ActionCallError::Refused {
        reason: "it waits for a device you allow, and runs on none yet".to_owned(),
    }
}

/// The readers of `workspace`'s invocations, taken from `kept` to be woken: something there
/// changed.
fn woken_in(kept: &mut Kept, workspace: Option<&str>) -> Vec<ResourceWake> {
    let Some(workspace) = workspace else {
        return Vec::new();
    };
    let (woken, still) = std::mem::take(&mut kept.watching)
        .into_iter()
        .partition(|(watched, _)| watched == workspace);
    kept.watching = still;
    woken.into_iter().map(|(_, wake)| wake).collect()
}

/// Whether `caller` is the person `owner` works for, when `owner` is an agent's caller.
fn agent_person_is(caller: &Caller, owner: &Caller) -> bool {
    let Some(person) = owner.acting_for_person() else {
        return false;
    };
    let acting = caller.acting();
    acting.person_id() == Some(person)
        && !acting.is_agent()
        && !acting.is_bot()
        && acting.app().is_none()
}

/// Whether `caller` is a live run of the person's other than the live run that made `recorded`'s
/// call: a second connection of theirs borrows none of what the first wrote, as it borrows none
/// of the invocations it made ([`Caller::continues`]). A call an agent's own caller made ran in
/// no run of theirs, so any of them answers for it.
fn another_run(caller: &Caller, recorded: &Recorded) -> bool {
    caller.execution_is_live()
        && recorded.caller.execution_is_live()
        && caller.execution_id() != recorded.caller.execution_id()
}

/// Why `caller` may not `verb` an invocation: who may, and the resource that decides it.
fn refused(verb: &str, origin: Option<&Origin>) -> ActionCallError {
    let may = match origin {
        Some(origin) => format!(
            "the caller who made this invocation, the person its agent works for, or someone \
             who may write {} may",
            origin.address()
        ),
        None => {
            "the caller who made this invocation, or the person its agent works for, may".to_owned()
        }
    };
    ActionCallError::Refused {
        reason: format!("only {may} {verb}"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use tilo_actions::remote::{
        CataloguePage, CatalogueQuery, InvokeArgument, PendingPoll, RemoteActionTarget,
    };
    use tilo_actions::{ActionOutput, InvocationUpdate};

    /// A host that runs every invocation until it is stopped, and whose record takes a run's
    /// writes back through its own history `undo`.
    #[derive(Default)]
    struct Runs {
        accepted: Mutex<Option<Pending<()>>>,
        after_write: Mutex<Option<Pending<()>>>,
        current: Mutex<Option<String>>,
        pages: Mutex<std::collections::VecDeque<Pending<Result<CataloguePage, ActionCallError>>>>,
        refuse: AtomicBool,
        attempts: std::sync::atomic::AtomicUsize,
        stopped: AtomicBool,
        /// The writes still in effect, each by the invocation it was one of, oldest first.
        written: Mutex<Vec<(String, String)>>,
    }

    impl Runs {
        /// The writes the invocation `id` made, as the record keeps them.
        fn writes(&self, id: &InvocationId) -> Vec<String> {
            self.written
                .lock()
                .unwrap()
                .iter()
                .filter(|(of, _)| of == &id.0.to_string())
                .map(|(_, what)| what.clone())
                .collect()
        }
    }

    impl ActionProvider for Runs {
        fn next_change(&self, _: &Caller, _: &InvocationId) -> Option<Pending<()>> {
            self.accepted.lock().unwrap().take()
        }
        fn query(
            &self,
            _: &Caller,
            query: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            let queued = self.pages.lock().unwrap().pop_front();
            if let Some(page) = queued {
                return page;
            }
            let mut page = CataloguePage {
                exhausted: true,
                ..Default::default()
            };
            if query.provider.as_deref() == Some("terminal") {
                page.rows
                    .push(tilo_actions::remote::CatalogueRow::for_action(
                        "terminal",
                        "terminal",
                        tilo_actions::ActionDescriptor {
                            address: tilo_actions::ActionAddress::new("tl:terminal:", UNDO),
                            semantic_identity: None,
                            resource_kind: "terminal".into(),
                            resource_label: "Terminal".into(),
                            action_label: "Undo".into(),
                            keywords: Vec::new(),
                            did: None,
                            icon: None,
                            description: None,
                            state: tilo_actions::ActionState::default(),
                            locus: tilo_actions::ExecutionLocus::ClientLocal,
                            kind: tilo_actions::OperationKind::Effect,
                            contract: tilo_actions::ActionContract::default(),
                            input: tilo_actions::InputSpec::None,
                            params: vec![tilo_actions::ActionParam::optional(
                                "invocation",
                                tilo_actions::ParamType::Text,
                                "The invocation whose changes are taken back.",
                            )],
                            view: None,
                        },
                    ));
            }
            Pending::ready(Ok(page))
        }

        fn invoke(
            &self,
            _: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
            if request.target.address.action != UNDO {
                return Pending::ready(Err(ActionCallError::UnknownAction));
            }
            if *self.current.lock().unwrap() != request.revision {
                return Pending::ready(Err(ActionCallError::StaleRevision));
            }
            self.attempts.fetch_add(1, Ordering::SeqCst);
            if self.refuse.load(Ordering::SeqCst) {
                return Pending::ready(Err(ActionCallError::NotPermitted));
            }
            let InvokeArgument::Json(arguments) = &request.argument else {
                return Pending::ready(Err(ActionCallError::InvalidRequest {
                    reason: "the undo names no invocation".into(),
                }));
            };
            let named = arguments
                .get("invocation")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            // The store's history knows which changes the run made: exactly those go.
            self.written.lock().unwrap().retain(|(of, _)| of != named);
            if self.accepted.lock().unwrap().is_some() {
                return Pending::ready(Ok(InvocationReceipt {
                    invocation: request.invocation,
                    status: ReceiptStatus::Accepted,
                }));
            }
            let receipt = Ok(InvocationReceipt {
                invocation: request.invocation,
                status: ReceiptStatus::Completed {
                    output: ActionOutput::default(),
                },
            });
            let delayed = self.after_write.lock().unwrap().take();
            if let Some(waiting) = delayed {
                return waiting.map(move |()| receipt);
            }
            Pending::ready(receipt)
        }

        fn observe(&self, _: &Caller, id: &InvocationId) -> Option<InvocationState> {
            let update = if self.stopped.load(Ordering::SeqCst) {
                InvocationUpdate::Succeeded {
                    invocation: *id,
                    output: ActionOutput::default(),
                }
            } else {
                InvocationUpdate::Accepted { invocation: *id }
            };
            Some(InvocationState::new(*id, update))
        }

        fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
            self.stopped.store(true, Ordering::SeqCst);
            Pending::ready(Ok(()))
        }
    }

    fn request() -> InvokeRequest {
        InvokeRequest {
            argument: InvokeArgument::Text("make".into()),
            ..InvokeRequest::plain(
                RemoteActionTarget {
                    provider: "terminal".into(),
                    address: tilo_actions::ActionAddress::new("terminal", "run"),
                },
                serde_json::Map::new(),
            )
        }
    }

    /// The request of one of a record's actions: stopping it, running it again, taking it back.
    fn record_action(id: &InvocationId, action: &str) -> InvokeRequest {
        let mut request = request();
        request.invocation = InvocationId::new();
        request.target = RemoteActionTarget {
            provider: WORKSPACE_INVOCATIONS_PROVIDER.into(),
            address: tilo_actions::ActionAddress::new(id.0.to_string(), action),
        };
        request.argument = InvokeArgument::None;
        request
    }

    /// Record two writes of the run `id` in `runs`' history, as an action it ran made them.
    fn made(runs: &Runs, id: &InvocationId, first: &str, second: &str) {
        let mut written = runs.written.lock().unwrap();
        written.push((id.0.to_string(), first.to_owned()));
        written.push((id.0.to_string(), second.to_owned()));
    }

    /// How `answer` took a record action: ready, without a provider to wait on.
    fn answered(
        invocations: &Arc<Invocations>,
        caller: &Caller,
        request: &InvokeRequest,
        never: &OriginWrites<'_>,
    ) -> Result<InvocationReceipt, ActionCallError> {
        invocations
            .answer(caller, request, never)
            .expect("the record answers its own action")
            .poll_ready()
            .ready()
    }

    trait Ready<T> {
        fn ready(self) -> T;
    }

    impl<T: std::fmt::Debug> Ready<T> for PendingPoll<T> {
        fn ready(self) -> T {
            match self {
                PendingPoll::Ready(value) => value,
                other => panic!("the answer was ready, not {other:?}"),
            }
        }
    }

    /// How `id` stands once the device heard its provider: a listing answers from the store and
    /// asks the provider behind that answer ([`Invocations::refresh`]), so a test waits for what
    /// it asked for.
    fn heard(
        invocations: &Invocations,
        workspace: &str,
        id: &InvocationId,
        until: impl Fn(&InvocationState) -> bool,
    ) -> InvocationState {
        let deadline = std::time::Instant::now()
            .checked_add(std::time::Duration::from_secs(10))
            .expect("ten seconds fits in an Instant");
        loop {
            let state = invocations
                .listed(workspace)
                .into_iter()
                .find(|recorded| recorded.request.invocation == *id)
                .and_then(|recorded| recorded.state)
                .filter(&until);
            if let Some(state) = state {
                return state;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the device never heard how {id:?} stood"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn completed_device_writes_are_once_only_and_leave_tracked_calls_alone() {
        let calls = Invocations::default();
        let person = Caller::local_person("Ada").in_workspace("garden");
        let call = request();
        let record = || {
            calls.record_completed_write(&person, "garden", call.invocation, call.target.clone());
        };
        record();
        record();
        let rows = calls.listed("garden");
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.request.invocation, call.invocation);
        assert!(matches!(row.request.argument, InvokeArgument::None));
        assert!(row.route.is_none() && row.ended_ms.is_some());
        assert_eq!(row.changes, 1);
        assert!(calls.listed("orchard").is_empty());

        let forwarded = request();
        calls.record_elsewhere(&person, &forwarded, Some("garden"), [5; 32]);
        calls.keep_on_device("garden", &forwarded.invocation);
        calls.record_completed_write(
            &person,
            "garden",
            forwarded.invocation,
            forwarded.target.clone(),
        );
        assert_eq!(calls.listed("garden").len(), 1);
        let original = calls.get(&person, &forwarded.invocation).unwrap();
        assert_eq!(original.executing_device, Some([5; 32]));
        assert!(original.ended_ms.is_none());
        assert_eq!(original.request.argument, forwarded.argument);
        let id = forwarded.invocation;
        let refused = InvocationState::new(
            id,
            InvocationUpdate::Cancelled {
                invocation: id,
                message: Some(tilo_actions::remote::asked::DECLINED.to_owned()),
            },
        );
        calls.answered(refused.clone());
        calls.record_completed_write(&person, "garden", id, forwarded.target);
        assert_eq!(calls.get(&person, &id).unwrap().state, Some(refused));
        assert_eq!(calls.listed("garden").len(), 1);
    }

    #[test]
    fn closing_a_log_releases_its_providers_and_rejects_late_routes() {
        let calls = Invocations::default();
        calls.runs_on([4; 32]);
        let person = Caller::local_person("ada").in_workspace("w1");
        let call = request();
        let invocation = call.invocation;
        let runs = Arc::new(Runs::default());
        let previous = Arc::downgrade(&runs);
        calls.record(&person, &person, &call, Some("w1"), (runs, person.clone()));
        let done = InvocationState::new(
            invocation,
            InvocationUpdate::Succeeded {
                invocation,
                output: tilo_actions::ActionOutput::default(),
            },
        );
        calls.answered(done.clone());
        assert!(calls.route_of(&person, &call.invocation).is_some());
        assert!(previous.upgrade().is_some());
        calls.close_routes();
        assert!(previous.upgrade().is_none());
        calls.record_waiting(&person, &call, Some("w1"), WaitingReason::NoAllowedDevice);
        calls.record_elsewhere(&person, &call, Some("w1"), [5; 32]);
        calls.ended_elsewhere(InvocationState::new(
            invocation,
            InvocationUpdate::Cancelled {
                invocation,
                message: None,
            },
        ));
        let original = calls.get(&person, &invocation).unwrap();
        assert_eq!(original.executing_device, Some([4; 32]));
        assert!(original.waiting_reason.is_none());
        assert_eq!(original.state, Some(done));
        for late in [&call, &request()] {
            let runs = Arc::new(Runs::default());
            let previous = Arc::downgrade(&runs);
            calls.record(&person, &person, late, Some("w1"), (runs, person.clone()));
            assert!(calls.route_of(&person, &late.invocation).is_none());
            assert!(previous.upgrade().is_none());
        }
    }

    /// A tool call an agent's session runs is an invocation of the agent's: listed while it
    /// runs, and stopped when its person stops the agent, which the session answers cancelled.
    #[test]
    fn a_running_tool_call_is_listed_and_its_person_stops_it() {
        let invocations = Arc::new(Invocations::default());
        let root = [1u8; 32];
        let agent = Caller::delegated_agent("claude", root, [2u8; 32]).in_workspace("w1");
        let person = Caller::local_person(hex::encode(root)).in_workspace("w1");
        let id = InvocationId::new();
        let mut run = invocations.tool_started(&agent, "w1", id, "tilo_watch");

        let listed = invocations.listed("w1");
        assert_eq!(listed.len(), 1, "the agent's call is listed");
        assert_eq!(
            listed[0].asked.acting().member_id(),
            agent.acting().member_id(),
            "as the agent's"
        );
        let running = heard(&invocations, "w1", &id, |state| !state.update.is_terminal());
        assert!(!running.update.is_terminal(), "and it is still running");

        // The person stops the agent: what it was running is stopped, and the session answers it
        // cancelled.
        let member = agent
            .acting()
            .member_id()
            .expect("an agent is a member")
            .clone();
        let never = |_: &Caller, _: &Origin| false;
        let stopping = invocations.stop_agent(&person, "w1", &member, &never);
        assert_eq!(stopping.len(), 1, "the stop reaches the running call");
        let mut stopping = stopping.into_iter().next().expect("one stop");
        assert!(
            matches!(stopping.poll_ready(), PendingPoll::Ready(Ok(()))),
            "the call is stopped"
        );
        assert!(matches!(
            run.stopped.poll_ready(),
            PendingPoll::Ready(Ok(()))
        ));
        run.ended(true);

        let settled = heard(&invocations, "w1", &id, |state| state.update.is_terminal());
        assert!(
            matches!(settled.update, InvocationUpdate::Cancelled { .. }),
            "the call ended cancelled"
        );
        let ended = invocations
            .listed("w1")
            .into_iter()
            .find(|recorded| recorded.request.invocation == id)
            .expect("the call is still kept");
        assert!(ended.ended_ms.is_some(), "and says when");
    }

    /// A call a person's own connection made for the agent it runs is the agent's too: stopping
    /// the agent stops it.
    #[test]
    fn stopping_an_agent_stops_a_call_its_session_made_as_the_person() {
        let invocations = Arc::new(Invocations::default());
        let root = [1u8; 32];
        let agent = Caller::delegated_agent("claude", root, [2u8; 32]).in_workspace("w1");
        let person = Caller::local_person(hex::encode(root)).in_workspace("w1");
        let runs = Arc::new(Runs::default());
        let request = request();
        let id = request.invocation;
        invocations.record(
            &person,
            &agent,
            &request,
            Some("w1"),
            (runs.clone(), agent.clone()),
        );

        let member = agent
            .acting()
            .member_id()
            .expect("an agent is a member")
            .clone();
        let never = |_: &Caller, _: &Origin| false;
        let stopping = invocations.stop_agent(&person, "w1", &member, &never);
        assert_eq!(stopping.len(), 1, "the agent's call is stopped");
        let mut stopping = stopping.into_iter().next().expect("one stop");
        assert!(matches!(stopping.poll_ready(), PendingPoll::Ready(Ok(()))));
        assert!(
            runs.stopped.load(Ordering::SeqCst),
            "the provider it runs at was told"
        );
        assert!(invocations.get(&person, &id).is_some());
    }

    /// A call is recorded as every call is, and its record keeps none of the arguments its
    /// action declares secret: not the secret, not the note, not a field's value. What is safe
    /// to say of it stays.
    #[test]
    fn a_call_is_recorded_without_what_its_action_declares_secret() {
        let invocations = Arc::new(Invocations::default());
        let params = [
            tilo_actions::ActionParam::required("kind", tilo_actions::ParamType::Text, "kind"),
            tilo_actions::ActionParam::required("title", tilo_actions::ParamType::Text, "title"),
            tilo_actions::ActionParam::required(
                "secret",
                tilo_actions::ParamType::Secret,
                "secret",
            ),
            tilo_actions::ActionParam::optional("notes", tilo_actions::ParamType::Secret, "notes"),
            tilo_actions::ActionParam::optional(
                "fields",
                tilo_actions::ParamType::Secret,
                "fields",
            ),
        ];
        let target = tilo_action_services::vault::vault_target("add");
        let described = target.clone();
        // The registry's own `call` is described too: its address and arguments are no secrets.
        invocations.keep_no_secrets(Arc::new(move |asked: &RemoteActionTarget| {
            if asked.provider == tilo_actions::remote::ACTIONS_PROVIDER {
                return Some(Vec::new());
            }
            (*asked == described)
                .then(|| tilo_actions::remote::secret_arguments::secret_parameters(&params))
        }));
        let asked = Caller::local_person("ada").in_new_execution();
        let mut request = request();
        request.target = target;
        let serde_json::Value::Object(arguments) = serde_json::json!({
            "kind": "login",
            "belongsTo": ["https://bank.example"],
            "title": "Bank",
            "secret": "made-up-password-0451",
            "notes": "made-up-recovery-words",
            "fields": [{"label": "PIN", "value": "made-up-pin-7351"}],
        }) else {
            unreachable!("an object");
        };
        // Passwords' code calls the same add by its address, through the action registry.
        let mut called = request.clone();
        called.invocation = InvocationId::new();
        called.target = RemoteActionTarget {
            provider: tilo_actions::remote::ACTIONS_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new("actions", "call"),
        };
        let mut by_address = serde_json::Map::new();
        by_address.insert("address".into(), "tilo.vault/vault#add".into());
        by_address.insert("arguments".into(), arguments.clone().into());
        called.argument = InvokeArgument::Json(by_address);
        request.argument = InvokeArgument::Json(arguments);
        let runs = Arc::new(Runs::default());
        invocations.record(&asked, &asked, &request, Some("w1"), (runs, asked.clone()));
        let runs = Arc::new(Runs::default());
        invocations.record(&asked, &asked, &called, Some("w1"), (runs, asked.clone()));
        let kept = invocations.get(&asked, &request.invocation).unwrap();
        let kept_call = invocations.get(&asked, &called.invocation).unwrap();
        let written = serde_json::to_string(&kept.request).unwrap()
            + &serde_json::to_string(&kept_call.request).unwrap()
            + &invocations
                .listed("w1")
                .iter()
                .map(|listed| serde_json::to_string(&listed.request).unwrap())
                .collect::<String>();
        for secret in [
            "made-up-password-0451",
            "made-up-recovery-words",
            "made-up-pin-7351",
        ] {
            assert!(!written.contains(secret), "{written}");
        }
        assert!(written.contains("https://bank.example"), "{written}");
        assert!(written.contains("Bank"), "{written}");
    }

    /// A call of an action described nowhere on the device is recorded with none of what it
    /// was asked with, its text included, only the names of what it left out; run again from
    /// its record, it is refused, saying to ask for it again.
    #[test]
    fn a_call_of_an_undescribed_action_is_recorded_without_its_arguments() {
        let invocations = Arc::new(Invocations::default());
        invocations.keep_no_secrets(Arc::new(|_: &RemoteActionTarget| None));
        let asked = Caller::local_person("ada").in_new_execution();
        let mut request = request();
        request.argument = InvokeArgument::Text("made-up-passphrase-3317".into());
        let id = request.invocation;
        let runs = Arc::new(Runs::default());
        invocations.record(&asked, &asked, &request, Some("w1"), (runs, asked.clone()));
        let kept = invocations.get(&asked, &id).unwrap();
        assert_eq!(kept.request.argument, InvokeArgument::None);
        assert_eq!(
            kept.sealed,
            [tilo_actions::remote::secret_arguments::TEXT_ARGUMENT]
        );
        let listed = invocations
            .listed("w1")
            .iter()
            .map(|listed| serde_json::to_string(&listed.request).unwrap())
            .collect::<String>();
        assert!(!listed.contains("made-up-passphrase-3317"), "{listed}");
        let never = |_: &Caller, _: &Origin| false;
        match answered(&invocations, &asked, &record_action(&id, RETRY), &never) {
            Err(ActionCallError::Refused { reason }) => assert_eq!(reason, NOT_KEPT),
            other => panic!("run again without what it was asked with: {other:?}"),
        }
    }

    #[derive(Default)]
    struct RetryRuns {
        received: Mutex<Vec<InvokeRequest>>,
        reply: Mutex<Option<Result<ReceiptStatus, ActionCallError>>>,
    }

    impl ActionProvider for RetryRuns {
        fn query(
            &self,
            _: &Caller,
            _: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            Pending::ready(Ok(CataloguePage::default()))
        }
        fn invoke(
            &self,
            _: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
            let invocation = request.invocation;
            self.received.lock().unwrap().push(request);
            let answer = self.reply.lock().unwrap().take().unwrap_or_else(|| {
                Ok(ReceiptStatus::Completed {
                    output: ActionOutput::default(),
                })
            });
            Pending::ready(answer.map(|status| InvocationReceipt { invocation, status }))
        }
        fn observe(&self, _: &Caller, _: &InvocationId) -> Option<InvocationState> {
            None
        }
        fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Ok(()))
        }
    }

    /// Explicit user retry attaches [`RETRY_FACET`] naming the original invocation so once-only
    /// turns know to bypass a prior `Done` record.
    #[test]
    fn explicit_retry_tags_request_with_retry_facet() {
        let invocations = Arc::new(Invocations::default());
        let asked = Caller::local_person("ada").in_new_execution();
        let request = request();
        let original = request.invocation;
        let runs = Arc::new(RetryRuns::default());
        invocations.record(
            &asked,
            &asked,
            &request,
            Some("w1"),
            (Arc::clone(&runs) as _, asked.clone()),
        );
        let never = |_: &Caller, _: &Origin| false;
        let receipt = answered(
            &invocations,
            &asked,
            &record_action(&original, RETRY),
            &never,
        )
        .expect("retry succeeds");
        let ReceiptStatus::Completed { output } = receipt.status else {
            panic!("expected completed receipt");
        };
        let fresh_str = output
            .value
            .as_ref()
            .and_then(|v| v.get("invocation"))
            .and_then(serde_json::Value::as_str)
            .expect("retry returns new invocation id");
        let fresh = InvocationId(uuid::Uuid::parse_str(fresh_str).unwrap());
        let retried = invocations.get(&asked, &fresh).expect("retried recorded");
        assert_eq!(retried.retries, Some(original));
        assert!(retried.ended_ms.is_some());
        assert!(
            matches!(retried.state.unwrap().update, InvocationUpdate::Succeeded { invocation, .. } if invocation == fresh)
        );
        let facets = {
            let received = runs.received.lock().unwrap();
            assert_eq!(received.len(), 1, "provider received the retried request");
            received[0]
                .context
                .as_ref()
                .expect("retry sets context")
                .facets
                .clone()
        };
        assert!(
            facets
                .iter()
                .any(|f| f.key == RETRY_FACET && f.value == original.0.to_string()),
            "retry facet should reference original invocation: {facets:?}"
        );

        // Only an accepted call needs a subsequent update. A dispatch error
        // still reaches the requester and must not leave a running record.
        for reply in [
            Ok(ReceiptStatus::Accepted),
            Ok(ReceiptStatus::Rejected {
                error: ActionCallError::NotPermitted,
            }),
            Ok(ReceiptStatus::Cancelled { message: None }),
            Err(ActionCallError::NotPermitted),
        ] {
            *runs.reply.lock().unwrap() = Some(reply.clone());
            let result = answered(
                &invocations,
                &asked,
                &record_action(&original, RETRY),
                &never,
            );
            let id = runs.received.lock().unwrap().last().unwrap().invocation;
            let row = invocations.get(&asked, &id).unwrap();
            assert_eq!(row.retries, Some(original));
            if let Err(error) = &reply {
                assert_eq!(&result.unwrap_err(), error);
                assert!(row.ended_ms.is_some());
                assert!(
                    matches!(row.state.unwrap().update, InvocationUpdate::Failed { invocation, .. } if invocation == id)
                );
            } else if matches!(reply, Ok(ReceiptStatus::Cancelled { .. })) {
                assert!(row.ended_ms.is_some());
                assert!(
                    matches!(row.state.unwrap().update, InvocationUpdate::Cancelled { invocation, .. } if invocation == id)
                );
            } else if matches!(reply, Ok(ReceiptStatus::Rejected { .. })) {
                assert!(row.ended_ms.is_some());
                assert!(
                    matches!(row.state.unwrap().update, InvocationUpdate::Failed { invocation, .. } if invocation == id)
                );
            } else {
                assert!(result.is_ok());
                assert!(row.ended_ms.is_none());
                invocations.answered(InvocationState::new(
                    id,
                    InvocationUpdate::Succeeded {
                        invocation: id,
                        output: ActionOutput::default(),
                    },
                ));
                assert!(invocations.get(&asked, &id).unwrap().ended_ms.is_some());
            }
        }
        assert_eq!(runs.received.lock().unwrap().len(), 5);
    }

    #[test]
    fn a_failed_retry_returns_its_address_and_keeps_the_providers_error() {
        let invocations = Arc::new(Invocations::default());
        let caller = Caller::local_person("ada").in_new_execution();
        let original = request();
        let runs = Arc::new(RetryRuns::default());
        invocations.record(
            &caller,
            &caller,
            &original,
            Some("w1"),
            (Arc::clone(&runs) as _, caller.clone()),
        );
        let error = ActionFailure {
            code: "busy".into(),
            message: "The terminal is busy".into(),
            details: Some(serde_json::json!({ "queue": 2 })),
            retryable: true,
        };
        *runs.reply.lock().unwrap() = Some(Ok(ReceiptStatus::Failed {
            error: error.clone(),
        }));

        let retry = record_action(&original.invocation, RETRY);
        let receipt = answered(&invocations, &caller, &retry, &|_, _| false).unwrap();
        assert_eq!(receipt.invocation, retry.invocation);
        let ReceiptStatus::Completed { output } = receipt.status else {
            panic!("the retry command returns the new record");
        };
        let fresh = {
            let received = runs.received.lock().unwrap();
            assert_eq!(received.len(), 1, "the provider must receive one retry");
            received[0].invocation
        };
        assert_ne!(fresh, original.invocation);
        assert_ne!(fresh, retry.invocation);
        let answer = output.value.unwrap();
        assert_eq!(answer["invocation"], fresh.0.to_string());
        assert_eq!(answer["retries"], original.invocation.0.to_string());
        assert_eq!(
            answer["address"],
            format!("{WORKSPACE_INVOCATIONS_PROVIDER}/{}", fresh.0)
        );
        let row = invocations.get(&caller, &fresh).unwrap();
        assert_eq!(row.retries, Some(original.invocation));
        assert!(row.ended_ms.is_some());
        assert_eq!(
            row.state.unwrap().update,
            InvocationUpdate::Failed {
                invocation: fresh,
                error,
            }
        );
    }

    /// A vault reveal and a cloud mount's sign-in answer secrets, asked of their provider or
    /// through the action registry by address, so their records keep only that they were
    /// answered.
    #[test]
    fn a_vault_reveal_is_recorded_as_answering_a_secret() {
        use tilo_action_services::vault::answers_secret;
        use tilo_action_services::vault::vault_target;
        use tilo_actions::remote::ACCOUNTS_PROVIDER;
        let invocations = Arc::new(Invocations::default());
        let asked = Caller::local_person("ada").in_new_execution();
        let mut reveal = request();
        reveal.target = vault_target("reveal");
        let mut credential = request();
        credential.target = RemoteActionTarget {
            provider: ACCOUNTS_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new("accounts", "cloud-credential"),
        };
        let serde_json::Value::Object(signing_in) = serde_json::json!({
            "account": "files-1",
        }) else {
            unreachable!("an object");
        };
        credential.argument = InvokeArgument::Json(signing_in);
        let mut called = request();
        called.target = RemoteActionTarget {
            provider: "tilo.actions".to_owned(),
            address: tilo_actions::ActionAddress::new("actions", "call"),
        };
        let serde_json::Value::Object(arguments) = serde_json::json!({
            "address": "tilo.workspace/workspace.permissions:w1/vault#reveal",
            "arguments": {"item": "vault.item:00"},
        }) else {
            unreachable!("an object");
        };
        called.argument = InvokeArgument::Json(arguments);
        let mut called_credential = called.clone();
        called_credential.invocation = InvocationId::new();
        let serde_json::Value::Object(signing_in_call) = serde_json::json!({
            "address": "tilo.accounts/accounts#cloud-credential",
            "arguments": {"account": "files-1"},
        }) else {
            unreachable!("an object");
        };
        called_credential.argument = InvokeArgument::Json(signing_in_call);
        let mut listed = called.clone();
        listed.invocation = InvocationId::new();
        let serde_json::Value::Object(listing) = serde_json::json!({
            "address": "tilo.workspace/workspace.permissions:w1/vault#list",
        }) else {
            unreachable!("an object");
        };
        listed.argument = InvokeArgument::Json(listing);
        for (request, secret) in [
            (&reveal, true),
            (&credential, true),
            (&called, true),
            (&called_credential, true),
            (&listed, false),
        ] {
            assert_eq!(answers_secret(request), secret);
            let runs = Arc::new(Runs::default());
            invocations.record(&asked, &asked, request, Some("w1"), (runs, asked.clone()));
            let kept = invocations.get(&asked, &request.invocation).unwrap();
            assert_eq!(kept.secret, secret, "{:?}", request.target);
            if secret {
                assert_eq!(
                    kept.request.argument,
                    InvokeArgument::None,
                    "{:?} keeps none of what it was asked with",
                    request.target
                );
            }
        }
    }

    fn invalid_history_pages(first: &CataloguePage, end: &CataloguePage) -> [CataloguePage; 7] {
        let mut blocked = end.clone();
        blocked.rows[0]
            .action
            .as_mut()
            .unwrap()
            .contract
            .availability = tilo_actions::Availability::Unavailable {
            code: "offline".into(),
            reason: "offline".into(),
        };
        [
            CataloguePage {
                stale_cursor: true,
                ..end.clone()
            },
            CataloguePage {
                revision: "second".into(),
                ..end.clone()
            },
            CataloguePage {
                exhausted: false,
                ..end.clone()
            },
            CataloguePage {
                budget_exhausted: true,
                ..end.clone()
            },
            CataloguePage {
                unavailable: Some("offline".into()),
                ..end.clone()
            },
            first.clone(),
            blocked,
        ]
    }

    fn history_page(provider: &Runs, caller: &Caller) -> CataloguePage {
        let PendingPoll::Ready(Ok(mut end)) = provider
            .query(
                caller,
                CatalogueQuery {
                    provider: Some("terminal".into()),
                    ..Default::default()
                },
            )
            .poll_ready()
        else {
            panic!("history fixture")
        };
        end.revision = "first".into();
        end
    }

    #[test]
    fn history_requires_a_complete_current_unambiguous_offer() {
        let caller = Caller::local_person("ada").in_new_execution();
        let at = TakeBack {
            at: "terminal",
            root: None,
            near: None,
        };
        let provider = Arc::new(Runs::default());
        let route: Route = (provider.clone(), caller.clone());
        let end = history_page(&provider, &caller);
        let first = CataloguePage {
            revision: end.revision.clone(),
            budget_exhausted: true,
            next_cursor: vec![1],
            ..Default::default()
        };
        let offer = |page| {
            provider
                .pages
                .lock()
                .unwrap()
                .push_back(Pending::ready(Ok(page)));
        };
        let refused = || {
            assert!(matches!(
                take_back_run(&route, &at, "one", None).poll_ready(),
                PendingPoll::Ready(Err(_))
            ));
            assert_eq!(provider.attempts.load(Ordering::SeqCst), 0);
        };
        for invalid in invalid_history_pages(&first, &end) {
            offer(first.clone());
            offer(invalid);
            refused();
        }
        for cursor in 1..=16 {
            offer(CataloguePage {
                next_cursor: vec![cursor],
                ..first.clone()
            });
        }
        refused();
        assert!(provider.pages.lock().unwrap().is_empty());
        offer(first.clone());
        provider
            .pages
            .lock()
            .unwrap()
            .push_back(Pending::ready(Err(ActionCallError::NotPermitted)));
        refused();
        let mut duplicate = end.clone();
        duplicate.rows.extend(end.rows.clone());
        offer(duplicate);
        refused();
        let mut wrong = end.clone();
        wrong.rows[0].provider = "other".into();
        offer(wrong);
        refused();
        let mut unnamed = end.clone();
        unnamed.rows[0].action.as_mut().unwrap().params.clear();
        offer(unnamed);
        refused();
        let early = CataloguePage {
            rows: end.rows.clone(),
            ..first
        };
        let last = CataloguePage {
            rows: Vec::new(),
            ..end.clone()
        };
        offer(early.clone());
        offer(last.clone());
        offer(CataloguePage {
            stale_cursor: true,
            ..end.clone()
        });
        refused();
        let (reply, waiting) = pending();
        provider.pages.lock().unwrap().push_back(waiting);
        drop(take_back_run(&route, &at, "one", None));
        reply.complete(Ok(end.clone()));
        assert_eq!(provider.attempts.load(Ordering::SeqCst), 0);
        *provider.current.lock().unwrap() = Some(end.revision.clone());
        offer(early);
        offer(last);
        offer(end);
        assert!(matches!(
            take_back_run(&route, &at, "one", None).poll_ready(),
            PendingPoll::Ready(Ok(_))
        ));
        assert_eq!(provider.attempts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn history_binds_first_middle_and_final_offers_to_their_revision() {
        for position in [0, 7, 15] {
            let provider = Arc::new(Runs::default());
            let caller = Caller::local_person("ada").in_new_execution();
            let route: Route = (provider.clone(), caller.clone());
            let end = history_page(&provider, &caller);
            let at = TakeBack {
                at: "terminal",
                root: None,
                near: None,
            };
            for changed in [true, false] {
                let mut pages = provider.pages.lock().unwrap();
                for index in 0..16 {
                    let mut page = end.clone();
                    if index != position {
                        page.rows.clear();
                    }
                    if index < 15 {
                        page.exhausted = false;
                        page.next_cursor = vec![index + 1];
                    }
                    pages.push_back(Pending::ready(Ok(page)));
                }
                if position < 15 {
                    pages.push_back(Pending::ready(Ok(end.clone())));
                }
                drop(pages);
                *provider.current.lock().unwrap() =
                    Some(if changed { "replacement" } else { "first" }.into());
                let answer = take_back_run(&route, &at, "one", None).poll_ready();
                if changed {
                    assert!(matches!(
                        answer,
                        PendingPoll::Ready(Err(ActionCallError::StaleRevision))
                    ));
                } else {
                    assert!(matches!(answer, PendingPoll::Ready(Ok(_))));
                }
                assert_eq!(
                    provider.attempts.load(Ordering::SeqCst),
                    usize::from(!changed)
                );
                assert!(provider.pages.lock().unwrap().is_empty());
            }
        }
    }

    #[test]
    fn a_similar_prefix_cannot_choose_an_unrelated_history() {
        let caller = Caller::local_person("ada").in_new_execution();
        let provider = Runs::default();
        let mut page = history_page(&provider, &caller);
        let mut other = page.rows[0].clone();
        other.action.as_mut().unwrap().address.resource = "tl:terminal:other".into();
        page.rows.push(other);
        assert!(undo_action(&page.rows, None, Some("tl:terminal:otherwise")).is_err());
        let (_, address) = undo_action(&page.rows, None, Some("tl:terminal:")).unwrap();
        assert_eq!(address.resource, "tl:terminal:");
    }

    #[test]
    fn history_lost_or_denied_at_resolution_never_dispatches() {
        let provider = Arc::new(Runs::default());
        let caller = Caller::local_person("ada").in_new_execution();
        let route: Route = (provider.clone(), caller.clone());
        let end = history_page(&provider, &caller);
        let at = TakeBack {
            at: "terminal",
            root: None,
            near: None,
        };
        let (sender, waiting) = pending();
        drop(sender);
        for answer in [waiting, Pending::ready(Err(ActionCallError::NotPermitted))] {
            let early = CataloguePage {
                exhausted: false,
                next_cursor: vec![1],
                ..end.clone()
            };
            let last = CataloguePage {
                rows: vec![],
                ..end.clone()
            };
            provider.pages.lock().unwrap().extend([
                Pending::ready(Ok(early)),
                Pending::ready(Ok(last)),
                answer,
            ]);
            assert!(matches!(
                take_back_run(&route, &at, "one", None).poll_ready(),
                PendingPoll::Ready(Err(_))
            ));
            assert_eq!(provider.attempts.load(Ordering::SeqCst), 0);
            assert!(provider.pages.lock().unwrap().is_empty());
        }
    }
    #[test]
    fn an_invocation_takes_back_the_writes_its_run_made() {
        let invocations = Arc::new(Invocations::default());
        let never = |_: &Caller, _: &Origin| false;
        let asked = Caller::local_person("ada").in_new_execution();
        let request = request();
        let id = request.invocation;
        let runs = Arc::new(Runs::default());
        invocations.record(
            &asked,
            &asked,
            &request,
            Some("w1"),
            (runs.clone(), asked.clone()),
        );
        made(&runs, &id, "Shipping notes.", " Sent.");
        assert_eq!(runs.writes(&id).len(), 2, "the run made two writes");

        let undone = answered(&invocations, &asked, &record_action(&id, UNDO), &never)
            .expect("its caller takes it back");
        assert!(matches!(undone.status, ReceiptStatus::Completed { .. }));
        assert!(
            runs.writes(&id).is_empty(),
            "both writes the run made are taken back"
        );
        assert!(
            invocations.get(&asked, &id).unwrap().undone,
            "the record says what it changed was taken back"
        );
    }

    fn resource_read() -> tilo_actions::ActionContract {
        tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Read,
            tags: vec![tilo_actions::RESOURCE_READ_TAG.into()],
            ..Default::default()
        }
    }

    #[test]
    fn a_read_group_keeps_its_write_grandchild_and_checks_every_owner() {
        let records = Arc::new(Invocations::default());
        let ada = Caller::local_person("ada")
            .in_workspace("w1")
            .in_new_execution();
        let bob = Caller::local_person("bob")
            .in_workspace("w1")
            .in_new_execution();
        let reads = Arc::new(Runs::default());
        let edits = Arc::new(Runs::default());
        let mut root = request();
        root.context = Some(tilo_actions::ActionContext {
            group: Some(tilo_actions::WorkGroup {
                id: "shipping".into(),
                kind: "session".into(),
                label: None,
                declared_id: None,
                session: None,
            }),
            ..Default::default()
        });
        let mut child = request();
        child.on_behalf_of = Some(root.invocation);
        let record_read = |owner: &Caller, call: &InvokeRequest| {
            records.record(
                owner,
                owner,
                call,
                Some("w1"),
                (reads.clone(), owner.clone()),
            );
            let attempt = records
                .admit_read(call, "w1", owner, &resource_read())
                .unwrap();
            records.completed_read(&call.invocation, &attempt);
        };
        record_read(&ada, &root);
        record_read(&ada, &child);
        let group = || {
            let mut undo = record_action(&root.invocation, UNDO);
            undo.target.address.resource = "shipping".into();
            answered(&records, &ada, &undo, &|_, _| false)
        };
        assert!(matches!(group(),Err(ActionCallError::Refused{reason}) if reason == NO_HISTORY));
        assert!(!records.get(&ada, &root.invocation).unwrap().undone);
        let mut edit = request();
        edit.on_behalf_of = Some(child.invocation);
        records.record(&ada, &ada, &edit, Some("w1"), (edits.clone(), ada.clone()));
        made(&edits, &edit.invocation, "Boxes", "Labels");
        let undo = || {
            answered(
                &records,
                &ada,
                &record_action(&root.invocation, UNDO),
                &|_, _| false,
            )
        };
        edits.refuse.store(true, Ordering::SeqCst);
        assert!(group().is_err());
        assert_eq!(edits.writes(&edit.invocation).len(), 2);
        edits.refuse.store(false, Ordering::SeqCst);
        let mut other = request();
        other.context = root.context.clone();
        record_read(&bob, &other);
        assert!(
            matches!(group(),Err(ActionCallError::Refused{reason}) if reason.starts_with("only the caller"))
        );
        assert_eq!(edits.attempts.load(Ordering::SeqCst), 1);
        undo().unwrap();
        assert!(edits.writes(&edit.invocation).is_empty());
        assert!(undo().is_err());
        assert_eq!(edits.attempts.load(Ordering::SeqCst), 2);
        assert_eq!(reads.attempts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_replaced_or_effectful_read_never_excuses_a_provider() {
        let records = Arc::new(Invocations::default());
        let ada = Caller::local_person("ada").in_new_execution();
        let bob = Caller::local_person("bob").in_new_execution();
        let runs = Arc::new(Runs::default());
        let call = request();
        let record = || records.record(&ada, &ada, &call, Some("w1"), (runs.clone(), ada.clone()));
        record();
        let admit = |req: &InvokeRequest| records.admit_read(req, "w1", &ada, &resource_read());
        assert!(
            records
                .admit_read(&call, "w1", &bob, &resource_read())
                .is_none()
        );
        assert!(
            records
                .admit_read(&call, "w2", &ada, &resource_read())
                .is_none()
        );
        let mut changed = call.clone();
        changed.revision = Some("different".into());
        assert!(admit(&changed).is_none());
        changed = call.clone();
        changed.argument = InvokeArgument::None;
        assert!(admit(&changed).is_none());
        let mut effectful = resource_read();
        effectful
            .effects
            .push(tilo_actions::ActionEffect::undo("tasks"));
        assert!(records.admit_read(&call, "w1", &ada, &effectful).is_none());
        changed = call.clone();
        changed.on_behalf_of = Some(InvocationId::new());
        assert!(admit(&changed).is_none());
        changed = call.clone();
        changed.context = Some(tilo_actions::ActionContext::default());
        assert!(admit(&changed).is_none());
        let mut transport = call.clone();
        transport.wait_ms = Some(100);
        assert!(admit(&transport).is_some());
        let old = admit(&call).unwrap();
        let current = admit(&call).unwrap();
        records.completed_read(&call.invocation, &old);
        assert_eq!(records.steps_of(&[call.invocation]).len(), 1);
        records.completed_read(&call.invocation, &current);
        assert!(records.steps_of(&[call.invocation]).is_empty());
        record();
        records.completed_read(&call.invocation, &current);
        made(&runs, &call.invocation, "Boxes", "Labels");
        answered(
            &records,
            &ada,
            &record_action(&call.invocation, UNDO),
            &|_, _| false,
        )
        .unwrap();
        assert!(runs.writes(&call.invocation).is_empty());
        assert_eq!(runs.attempts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_expired_parent_lookup_keeps_the_completed_child_on_retry() {
        let records = Arc::new(Invocations::default());
        let caller = Caller::local_person("ada").in_new_execution();
        let first = Arc::new(Runs::default());
        let last = Arc::new(Runs::default());
        let parent = request();
        let mut child = request();
        child.on_behalf_of = Some(parent.invocation);
        for (call, provider) in [(&parent, &first), (&child, &last)] {
            records.record(
                &caller,
                &caller,
                call,
                Some("w1"),
                (provider.clone(), caller.clone()),
            );
            made(provider, &call.invocation, "one", "two");
        }
        let (reply, waiting) = pending();
        first.pages.lock().unwrap().push_back(waiting);
        let undo = || {
            records
                .answer(
                    &caller,
                    &record_action(&parent.invocation, UNDO),
                    &|_, _| false,
                )
                .unwrap()
        };
        let group = undo();
        assert!(matches!(
            group.wait_timeout(MAX_REMOTE_WAIT + std::time::Duration::from_secs(2)),
            Ok(Some(Err(ActionCallError::Refused { reason }))) if reason.contains("timed out")
        ));
        assert!(reply.is_abandoned());
        assert_eq!(first.attempts.load(Ordering::SeqCst), 0);
        assert_eq!(first.writes(&parent.invocation).len(), 2);
        assert!(!records.get(&caller, &parent.invocation).unwrap().undone);
        assert!(records.get(&caller, &child.invocation).unwrap().undone);
        assert!(last.writes(&child.invocation).is_empty());
        assert_eq!(last.attempts.load(Ordering::SeqCst), 1);
        assert!(matches!(undo().poll_ready(), PendingPoll::Ready(Ok(_))));
        reply.complete(Ok(history_page(&first, &caller)));
        assert!(matches!(undo().poll_ready(), PendingPoll::Ready(Err(_))));
        assert!(first.writes(&parent.invocation).is_empty());
        assert_eq!(first.attempts.load(Ordering::SeqCst), 1);
        assert_eq!(last.attempts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_silent_lookup_releases_interest_and_stops_before_another_inverse() {
        let records = Arc::new(Invocations::default());
        let caller = Caller::local_person("ada").in_new_execution();
        let first = Arc::new(Runs::default());
        let last = Arc::new(Runs::default());
        let parent = request();
        let mut child = request();
        child.on_behalf_of = Some(parent.invocation);
        for (call, provider) in [(&parent, &first), (&child, &last)] {
            records.record(
                &caller,
                &caller,
                call,
                Some("w1"),
                (provider.clone(), caller.clone()),
            );
            made(provider, &call.invocation, "one", "two");
        }
        let (reply, waiting) = pending();
        last.pages.lock().unwrap().push_back(waiting);
        let undo = || {
            records
                .answer(
                    &caller,
                    &record_action(&parent.invocation, UNDO),
                    &|_, _| false,
                )
                .unwrap()
        };
        let group = undo();
        let route: Route = (last.clone(), caller.clone());
        let at = TakeBack {
            at: "terminal",
            root: None,
            near: None,
        };
        let lookup = || take_back_run(&route, &at, &child.invocation.0.to_string(), None);
        let (silent, waiting) = pending();
        last.pages.lock().unwrap().push_back(waiting);
        let direct = lookup();
        let (cancelled, waiting) = pending();
        last.pages.lock().unwrap().push_back(waiting);
        drop(lookup());
        let mut page = history_page(&last, &caller);
        page.revision.clear();
        cancelled.complete(Ok(page.clone()));
        assert!(matches!(
            direct.wait_timeout(MAX_REMOTE_WAIT + std::time::Duration::from_secs(2)),
            Ok(Some(Err(ActionCallError::Unavailable { .. })))
        ));
        assert!(matches!(
            group.wait_timeout(std::time::Duration::from_secs(2)),
            Ok(Some(Err(ActionCallError::Refused { .. })))
        ));
        assert!(silent.is_abandoned() && reply.is_abandoned());
        let unchanged = || {
            for (call, provider) in [(&parent, &first), (&child, &last)] {
                assert_eq!(provider.attempts.load(Ordering::SeqCst), 0);
                assert_eq!(provider.writes(&call.invocation).len(), 2);
                assert!(!records.get(&caller, &call.invocation).unwrap().undone);
            }
        };
        unchanged();
        reply.complete(Ok(page));
        unchanged();
        drop(silent);
        let (early, waiting) = pending();
        last.pages.lock().unwrap().push_back(waiting);
        let retry = undo();
        let mut current = history_page(&last, &caller);
        current.revision.clear();
        early.complete(Ok(current));
        assert!(matches!(
            retry.wait_timeout(MAX_REMOTE_WAIT),
            Ok(Some(Ok(_)))
        ));
        assert!(matches!(undo().poll_ready(), PendingPoll::Ready(Err(_))));
        for (call, provider) in [(&parent, &first), (&child, &last)] {
            assert_eq!(provider.attempts.load(Ordering::SeqCst), 1);
            assert!(provider.writes(&call.invocation).is_empty());
            assert!(records.get(&caller, &call.invocation).unwrap().undone);
        }
    }
    #[test]
    fn overlapping_explicit_undo() {
        for lookup in [true, false] {
            for detach in [false, true] {
                let records = Arc::new(Invocations::default());
                let caller = Caller::local_person("ada").in_new_execution();
                let provider = Arc::new(Runs::default());
                let call = request();
                records.record(
                    &caller,
                    &caller,
                    &call,
                    Some("w1"),
                    (provider.clone(), caller.clone()),
                );
                made(&provider, &call.invocation, "one", "two");

                let (late, page) = pending();
                let (settle, receipt) = pending();
                if lookup {
                    provider.pages.lock().unwrap().push_back(page);
                } else {
                    *provider.after_write.lock().unwrap() = Some(receipt);
                }
                let ask = |who: &Caller| {
                    records
                        .answer(who, &record_action(&call.invocation, UNDO), &|_, _| false)
                        .unwrap()
                };
                let mut first = ask(&caller);
                assert!(matches!(first.poll_ready(), PendingPoll::Waiting));
                let first = (!detach).then_some(first);
                assert!(if lookup {
                    !late.is_abandoned()
                } else {
                    !settle.is_abandoned()
                });
                assert!(matches!(
                    ask(&Caller::local_person("bea").in_new_execution()).poll_ready(),
                    PendingPoll::Ready(Err(_))
                ));
                let count = || provider.attempts.load(Ordering::SeqCst);
                let undone = || records.get(&caller, &call.invocation).unwrap().undone;
                assert_eq!(count(), usize::from(!lookup));
                assert!(!undone());
                let mut second = ask(&caller);
                assert!(matches!(
                    second.poll_ready(),
                    PendingPoll::Ready(Err(ActionCallError::NotReady))
                ));
                assert_eq!(count(), usize::from(!lookup));
                assert!(!undone());
                if lookup {
                    let mut current = history_page(&provider, &caller);
                    current.revision.clear();
                    late.complete(Ok(current));
                } else {
                    settle.complete(());
                }
                if let Some(first) = first {
                    assert!(matches!(
                        first.wait_timeout(MAX_REMOTE_WAIT),
                        Ok(Some(Ok(_)))
                    ));
                } else {
                    let until = tilo_clock::now() + MAX_REMOTE_WAIT;
                    while !undone() && tilo_clock::now() < until {
                        std::thread::yield_now();
                    }
                }
                assert!(undone());
                assert!(provider.writes(&call.invocation).is_empty());
                assert_eq!(count(), 1);
                assert!(matches!(
                    ask(&caller).poll_ready(),
                    PendingPoll::Ready(Err(ActionCallError::Refused { .. }))
                ));
            }
        }
    }

    #[test]
    fn overlapping_group_child_and_independent_work() {
        for changed in [None, Some(false), Some(true)] {
            let replace = changed.is_some();
            let records = Arc::new(Invocations::default());
            let caller = Caller::local_person("ada")
                .in_workspace("w1")
                .in_new_execution();
            let provider = Arc::new(Runs::default());
            let mut root = request();
            root.context = Some(tilo_actions::ActionContext {
                group: Some(tilo_actions::WorkGroup {
                    id: "shipping".into(),
                    kind: "session".into(),
                    label: None,
                    declared_id: None,
                    session: None,
                }),
                ..Default::default()
            });
            let mut child = request();
            child.on_behalf_of = Some(root.invocation);
            let other = request();
            for call in [&root, &child, &other] {
                records.record(
                    &caller,
                    &caller,
                    call,
                    Some("w1"),
                    (provider.clone(), caller.clone()),
                );
                made(&provider, &call.invocation, "one", "two");
            }
            let ask = |call: &InvokeRequest| records.answer(&caller, call, &|_, _| false).unwrap();
            let mut group = record_action(&root.invocation, UNDO);
            group.target.address.resource = "shipping".into();
            let (reply, page) = pending();
            provider.pages.lock().unwrap().push_back(page);
            let first = ask(&group);
            assert!(matches!(
                ask(&record_action(&child.invocation, UNDO)).poll_ready(),
                PendingPoll::Ready(Err(ActionCallError::NotReady))
            ));
            assert!(matches!(
                ask(&record_action(&other.invocation, UNDO)).poll_ready(),
                PendingPoll::Ready(Ok(_))
            ));
            assert_eq!(provider.attempts.load(Ordering::SeqCst), 1);
            let replacement = Arc::new(Runs::default());
            if let Some(parent) = changed {
                records.record(
                    &caller,
                    &caller,
                    if parent { &root } else { &child },
                    Some("w1"),
                    (replacement.clone(), caller.clone()),
                );
            }
            let mut current = history_page(&provider, &caller);
            current.revision.clear();
            reply.complete(Ok(current));
            let result = first.wait_timeout(MAX_REMOTE_WAIT).ok().flatten().unwrap();
            assert_eq!(result.is_err(), replace);
            assert_eq!(replacement.attempts.load(Ordering::SeqCst), 0);
            assert_eq!(
                provider.attempts.load(Ordering::SeqCst),
                if replace { 1 } else { 3 }
            );
            assert_eq!(provider.writes(&child.invocation).is_empty(), !replace);
            assert_eq!(provider.writes(&root.invocation).is_empty(), !replace);
        }
    }
    fn ended_write(records: &Invocations, caller: &Caller, provider: &Arc<Runs>) -> InvocationId {
        let call = request();
        records.record(
            caller,
            caller,
            &call,
            Some("w1"),
            (provider.clone(), caller.clone()),
        );
        let invocation = call.invocation;
        made(provider, &invocation, "one", "two");
        records.answered(InvocationState::new(
            invocation,
            InvocationUpdate::Succeeded {
                invocation,
                output: ActionOutput::default(),
            },
        ));
        assert_eq!(records.ended(&invocation), Some(true));
        invocation
    }

    #[test]
    fn reservation_at_the_ended_record_bound() {
        for lost in [false, true] {
            let records = Arc::new(Invocations::default());
            let caller = Caller::local_person("ada")
                .in_workspace("w1")
                .in_new_execution();
            let provider = Arc::new(Runs::default());
            let id = ended_write(&records, &caller, &provider);
            let ask = |id| {
                records
                    .answer(&caller, &record_action(&id, UNDO), &|_, _| false)
                    .unwrap()
            };
            let (reply, waiting) = pending();
            *provider.after_write.lock().unwrap() = Some(waiting);
            let mut first = ask(id);
            assert!(matches!(first.poll_ready(), PendingPoll::Waiting));
            let mut held = Some(reply);
            if lost {
                drop(held.take());
                assert!(matches!(first.poll_ready(), PendingPoll::Ready(Err(_))));
            }
            let other = ended_write(&records, &caller, &provider);
            assert!(matches!(ask(other).poll_ready(), PendingPoll::Ready(Ok(_))));
            for _ in 2..KEPT {
                let write = request();
                records.record_completed_write(&caller, "w1", write.invocation, write.target);
            }
            assert_eq!(records.listed("w1").len(), KEPT);
            assert!(matches!(
                ask(id).poll_ready(),
                PendingPoll::Ready(Err(ActionCallError::NotReady))
            ));
            let last = request();
            records.record_completed_write(&caller, "w1", last.invocation, last.target);
            assert_eq!(records.listed("w1").len(), KEPT);
            assert!(records.get(&caller, &id).is_none());
            assert!(matches!(
                ask(id).poll_ready(),
                PendingPoll::Ready(Err(ActionCallError::UnknownInvocation))
            ));
            if let Some(reply) = held {
                assert!(!reply.is_abandoned());
                reply.complete(());
                assert!(matches!(
                    first.poll_ready(),
                    PendingPoll::Ready(Err(ActionCallError::NotReady))
                ));
            }
            assert!(records.get(&caller, &id).is_none());
            assert!(records.get(&caller, &other).unwrap().undone);
            assert_eq!(provider.attempts.load(Ordering::SeqCst), 2);
        }
    }
    #[test]
    fn shutdown_during_history_lookup_or_accepted_wait() {
        for lookup in [true, false] {
            let records = Arc::new(Invocations::default());
            let caller = Caller::local_person("ada")
                .in_workspace("w1")
                .in_new_execution();
            let provider = Arc::new(Runs::default());
            let id = ended_write(&records, &caller, &provider);
            let (page, waiting) = pending();
            let (change, parked) = pending();
            if lookup {
                drop(parked);
                provider.pages.lock().unwrap().push_back(waiting);
            } else {
                drop(waiting);
                *provider.accepted.lock().unwrap() = Some(parked);
            }
            let ask = || {
                records
                    .answer(&caller, &record_action(&id, UNDO), &|_, _| false)
                    .unwrap()
            };
            let mut first = ask();
            assert!(matches!(first.poll_ready(), PendingPoll::Waiting));
            records.close_routes();
            assert!(matches!(
                first.wait_timeout(MAX_REMOTE_WAIT),
                Ok(Some(Err(_)))
            ));
            assert!(matches!(ask().poll_ready(), PendingPoll::Ready(Err(_))));
            assert!(page.is_abandoned() && change.is_abandoned());
            let fresh = Arc::new(Invocations::default());
            let other = Arc::new(Runs::default());
            let new_id = ended_write(&fresh, &caller, &other);
            page.complete(Ok(history_page(&provider, &caller)));
            change.complete(());
            assert_eq!(
                provider.attempts.load(Ordering::SeqCst),
                usize::from(!lookup)
            );
            assert!(!records.get(&caller, &id).unwrap().undone);
            assert!(!fresh.get(&caller, &new_id).unwrap().undone);
            assert_eq!(other.writes(&new_id).len(), 2);
            assert_eq!(other.attempts.load(Ordering::SeqCst), 0);
        }
    }
    #[test]
    fn reservation_after_scope_shutdown() {
        let records = Arc::new(Invocations::default());
        let caller = Caller::local_person("ada")
            .in_workspace("w1")
            .in_new_execution();
        let provider = Arc::new(Runs::default());
        let id = ended_write(&records, &caller, &provider);
        let (reply, waiting) = pending();
        *provider.after_write.lock().unwrap() = Some(waiting);
        let first = records
            .answer(&caller, &record_action(&id, UNDO), &|_, _| false)
            .unwrap();
        drop(first);
        assert_eq!(provider.attempts.load(Ordering::SeqCst), 1);
        let log = Arc::downgrade(&records);
        let route = Arc::downgrade(&provider);
        records.close_routes();
        assert!(records.route_of(&caller, &id).is_none());
        drop(records);
        drop(provider);
        let retained = (
            log.upgrade().is_some(),
            route.upgrade().is_some(),
            !reply.is_abandoned(),
        );
        reply.complete(());
        assert!(log.upgrade().is_none() && route.upgrade().is_none());
        assert_eq!(retained, (false, false, false));
    }
    #[test]
    fn missing_inverse_answer_cannot_reopen_the_share() {
        let records = Arc::new(Invocations::default());
        let caller = Caller::local_person("ada").in_new_execution();
        let provider = Arc::new(Runs::default());
        let call = request();
        records.record(
            &caller,
            &caller,
            &call,
            Some("w1"),
            (provider.clone(), caller.clone()),
        );
        made(&provider, &call.invocation, "one", "two");
        let (reply, waiting) = pending();
        *provider.after_write.lock().unwrap() = Some(waiting);
        let ask = || {
            records
                .answer(&caller, &record_action(&call.invocation, UNDO), &|_, _| {
                    false
                })
                .unwrap()
        };
        let mut first = ask();
        drop(reply);
        assert!(matches!(first.poll_ready(), PendingPoll::Ready(Err(_))));
        assert!(matches!(
            ask().poll_ready(),
            PendingPoll::Ready(Err(ActionCallError::NotReady))
        ));
        assert_eq!(provider.attempts.load(Ordering::SeqCst), 1);
        assert!(!records.get(&caller, &call.invocation).unwrap().undone);
    }
    #[test]
    fn losing_the_answer_after_dispatch_does_not_cancel_the_inverse() {
        let records = Arc::new(Invocations::default());
        let caller = Caller::local_person("ada").in_new_execution();
        let provider = Arc::new(Runs::default());
        let call = request();
        records.record(
            &caller,
            &caller,
            &call,
            Some("w1"),
            (provider.clone(), caller.clone()),
        );
        made(&provider, &call.invocation, "one", "two");
        let (reply, waiting) = pending();
        *provider.after_write.lock().unwrap() = Some(waiting);
        assert_eq!(provider.writes(&call.invocation).len(), 2);
        let mut answer = records
            .answer(&caller, &record_action(&call.invocation, UNDO), &|_, _| {
                false
            })
            .unwrap();
        assert!(matches!(answer.poll_ready(), PendingPoll::Waiting));
        assert_eq!(provider.attempts.load(Ordering::SeqCst), 1);
        assert!(provider.writes(&call.invocation).is_empty());
        assert!(!records.get(&caller, &call.invocation).unwrap().undone);
        drop(answer);
        assert!(!reply.is_abandoned());
        reply.complete(());
        assert!(records.get(&caller, &call.invocation).unwrap().undone);
        assert!(!provider.stopped.load(Ordering::SeqCst));
        assert!(provider.writes(&call.invocation).is_empty());
        assert_eq!(provider.attempts.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn a_partial_undo_retries_only_the_refused_provider() {
        let records = Arc::new(Invocations::default());
        let asked = Caller::local_person("ada").in_new_execution();
        let parent = request();
        let mut child = request();
        child.on_behalf_of = Some(parent.invocation);
        let first = Arc::new(Runs::default());
        let second = Arc::new(Runs::default());
        for (call, provider) in [(&parent, &first), (&child, &second)] {
            records.record(
                &asked,
                &asked,
                call,
                Some("w1"),
                (provider.clone(), asked.clone()),
            );
            made(provider, &call.invocation, "one", "two");
        }
        let undo = || {
            answered(
                &records,
                &asked,
                &record_action(&parent.invocation, UNDO),
                &|_, _| false,
            )
        };
        first.refuse.store(true, Ordering::SeqCst);
        assert!(undo().is_err());
        assert!(!records.get(&asked, &parent.invocation).unwrap().undone);
        assert!(records.get(&asked, &child.invocation).unwrap().undone);
        assert_eq!(first.writes(&parent.invocation).len(), 2);
        assert!(second.writes(&child.invocation).is_empty());
        first.refuse.store(false, Ordering::SeqCst);
        assert!(undo().is_ok());
        assert!(first.writes(&parent.invocation).is_empty());
        assert!(records.get(&asked, &parent.invocation).unwrap().undone);
        assert_eq!(second.attempts.load(Ordering::SeqCst), 1);
        assert!(undo().is_err());
    }

    #[test]
    fn someone_who_may_not_manage_the_run_is_refused_in_words() {
        let invocations = Arc::new(Invocations::default());
        let never = |_: &Caller, _: &Origin| false;
        let asked = Caller::local_person("ada").in_new_execution();
        let request = request();
        let id = request.invocation;
        let runs = Arc::new(Runs::default());
        invocations.record(
            &asked,
            &asked,
            &request,
            Some("w1"),
            (runs.clone(), asked.clone()),
        );
        made(&runs, &id, "Shipping notes.", " Sent.");

        let stranger = Caller::local_person("bob").in_new_execution();
        let refused = answered(&invocations, &stranger, &record_action(&id, UNDO), &never)
            .expect_err("a stranger is refused");
        let ActionCallError::Refused { reason } = &refused else {
            panic!("a stranger is refused in words, not {refused:?}");
        };
        assert!(
            reason.starts_with("only the caller who made this invocation"),
            "{reason}"
        );
        assert!(
            reason.ends_with("take it back"),
            "the refusal names what they may not do: {reason}"
        );
        assert_eq!(runs.writes(&id).len(), 2, "nothing was taken back");
    }

    #[test]
    fn taking_an_invocation_back_twice_is_refused_in_words() {
        let invocations = Arc::new(Invocations::default());
        let never = |_: &Caller, _: &Origin| false;
        let asked = Caller::local_person("ada").in_new_execution();
        let request = request();
        let id = request.invocation;
        let runs = Arc::new(Runs::default());
        invocations.record(
            &asked,
            &asked,
            &request,
            Some("w1"),
            (runs.clone(), asked.clone()),
        );
        made(&runs, &id, "Shipping notes.", " Sent.");
        answered(&invocations, &asked, &record_action(&id, UNDO), &never)
            .expect("the first takes it back");

        let refused = answered(&invocations, &asked, &record_action(&id, UNDO), &never)
            .expect_err("the second is refused");
        let ActionCallError::Refused { reason } = &refused else {
            panic!("a second undo is a refusal in words, not {refused:?}");
        };
        assert_eq!(
            reason, "what this invocation changed is already taken back",
            "a person reads what stands"
        );
    }

    #[test]
    fn an_invocations_person_takes_back_a_run_of_its_agents() {
        let invocations = Arc::new(Invocations::default());
        let never = |_: &Caller, _: &Origin| false;
        let agent = Caller::local_agent("scout", "ada");
        let request = request();
        let id = request.invocation;
        let runs = Arc::new(Runs::default());
        invocations.record(
            &agent,
            &agent,
            &request,
            Some("w1"),
            (runs.clone(), agent.clone()),
        );
        made(&runs, &id, "Shipping notes.", " Sent.");

        let person = Caller::local_person("ada").in_new_execution();
        answered(&invocations, &person, &record_action(&id, UNDO), &never)
            .expect("the person the agent works for takes it back");
        assert!(
            runs.writes(&id).is_empty(),
            "both of the agent's writes went"
        );
    }

    /// A call one live run of a person made for its agent is taken back by the person as
    /// themselves, never through another live run of theirs: that run is a connection of its own.
    /// Stopping the call is not the person's own act, so it stays theirs from anywhere.
    #[test]
    fn another_live_run_of_the_person_does_not_take_its_agents_call_back() {
        let invocations = Arc::new(Invocations::default());
        let never = |_: &Caller, _: &Origin| false;
        let agent = Caller::local_agent("scout", "ada");
        let run = Caller::local_person("ada")
            .in_workspace("w1")
            .in_new_execution();
        let request = request();
        let id = request.invocation;
        let runs = Arc::new(Runs::default());
        invocations.record(
            &run,
            &agent,
            &request,
            Some("w1"),
            (runs.clone(), agent.clone()),
        );
        made(&runs, &id, "Shipping notes.", " Sent.");

        let other = Caller::local_person("ada")
            .in_workspace("w1")
            .in_new_execution();
        assert!(
            !other.continues(&run),
            "another execution is not its caller"
        );
        let refused = answered(&invocations, &other, &record_action(&id, UNDO), &never)
            .expect_err("another run of the person is refused");
        let ActionCallError::Refused { reason } = &refused else {
            panic!("another run of the person is refused in words, not {refused:?}");
        };
        assert!(
            reason.starts_with("only the caller who made this invocation"),
            "{reason}"
        );
        assert_eq!(runs.writes(&id).len(), 2, "nothing was taken back");

        let mut stopping = invocations
            .cancel(&other, &id, &never)
            .expect("the call is recorded");
        assert!(
            matches!(stopping.poll_ready(), PendingPoll::Ready(Ok(()))),
            "stopping it is not taken back, so another run may ask"
        );

        // The person themselves takes it back: their own caller, in no run of its own.
        let person = Caller::local_person("ada").in_workspace("w1");
        answered(&invocations, &person, &record_action(&id, UNDO), &never)
            .expect("the person takes it back");
        assert!(runs.writes(&id).is_empty(), "both writes went");
    }

    #[test]
    fn an_invocation_is_followed_and_stopped_where_it_was_handed_on_to() {
        let invocations = Arc::new(Invocations::default());
        let never = |_: &Caller, _: &Origin| false;
        let asked = Caller::local_person("ada").in_new_execution();
        let request = request();
        let id = request.invocation;
        let here: Arc<Runs> = Arc::default();
        invocations.record(&asked, &asked, &request, Some("w1"), (here, asked.clone()));
        // Handed on to the workspace's host, which runs it as the workspace's caller.
        let there: Arc<Runs> = Arc::default();
        let runs_as = Caller::local_agent("host", "ada");
        invocations.record(
            &asked,
            &asked,
            &request,
            Some("w1"),
            (Arc::clone(&there) as _, runs_as),
        );

        // Its caller follows it where it runs; someone else, or another execution of the same
        // person, reads nothing of it.
        let running = heard(&invocations, "w1", &id, |state| !state.update.is_terminal());
        assert!(!running.update.is_terminal());
        assert!(
            invocations.get(&asked, &id).is_some(),
            "its caller follows it"
        );
        for stranger in [
            Caller::local_person("bob"),
            asked.clone().in_new_execution(),
        ] {
            assert!(invocations.observe(&stranger, &id).is_none());
            assert!(matches!(
                invocations
                    .cancel(&stranger, &id, &never)
                    .expect("the device knows it")
                    .poll_ready(),
                PendingPoll::Ready(Err(ActionCallError::Refused { .. }))
            ));
        }

        let stopped = invocations
            .cancel(&asked, &id, &never)
            .expect("its caller stops it");
        let mut stopped = std::pin::pin!(stopped);
        let answered = std::future::Future::poll(
            stopped.as_mut(),
            &mut std::task::Context::from_waker(std::task::Waker::noop()),
        );
        assert_eq!(answered, std::task::Poll::Ready(Some(Ok(()))));
        assert!(
            there.stopped.load(Ordering::SeqCst),
            "stopped where it runs"
        );
        let ended = heard(&invocations, "w1", &id, |state| state.update.is_terminal());
        assert!(ended.update.is_terminal());
        let recorded = invocations.get(&asked, &id).unwrap();
        assert_eq!(recorded.workspace.as_deref(), Some("w1"));
        assert_eq!(recorded.caller, asked, "who asked stays who asked");
        assert!(recorded.ended_ms.is_some());
        assert_eq!(recorded.changes, 2);

        // A record is read through the record API, never as one of its actions: what a model
        // call it made cost is what the reading carries.
        let mut get = request.clone();
        get.invocation = InvocationId::new();
        get.target = RemoteActionTarget {
            provider: WORKSPACE_INVOCATIONS_PROVIDER.into(),
            address: tilo_actions::ActionAddress::new(id.0.to_string(), "get"),
        };
        assert!(
            invocations.answer(&asked, &request, &never).is_none(),
            "not one of its actions"
        );
        assert!(
            invocations.answer(&asked, &get, &never).is_none(),
            "a record is no action's to read"
        );
        invocations.note_spend(
            &id,
            Spend {
                provider: Some("Models".into()),
                model: Some("judge-small".into()),
                input_tokens: 3,
                output_tokens: 2,
                cost_micros: 4321,
            },
        );
        let spent = invocations.get(&asked, &id).unwrap().spend.unwrap();
        assert_eq!(spent.cost_micros, 4321);
    }

    /// A caller as a device admits one over its link: an agent keyed for its person, named by
    /// the session it runs, confined to `w1` and running in an execution of its own.
    fn linked_caller() -> Caller {
        Caller::delegated_agent("claude", [1u8; 32], [2u8; 32])
            .in_workspace("w1")
            .named("claude")
            .in_new_execution()
    }

    /// A caller as a device admits one over its link: a device redeeming the workspace's
    /// invitation, confined to `w1` and running in an execution of its own. The invitation is
    /// what `Caller::continues` copies with both callers it compares, and a signed one is
    /// kilobytes: a real condition, made large here so what a read copies is unmistakable.
    fn invited_caller(bytes: usize) -> Caller {
        Caller::invited(
            [2u8; 32],
            tilo_actions::remote::Invited {
                invitation: vec![7; bytes],
                issuer: [1u8; 32],
            },
        )
        .in_workspace("w1")
        .in_new_execution()
    }

    /// A record the device keeps of a call `caller` made in `w1`, running at `route`.
    fn kept_record(caller: &Caller, route: Option<Route>) -> Recorded {
        let request = request();
        let invocation = request.invocation;
        Recorded {
            caller: caller.clone(),
            asked: caller.clone(),
            request,
            sealed: Vec::new(),
            workspace: Some("w1".to_owned()),
            visibility: Visibility::Workspace,
            started_ms: 0,
            ended_ms: None,
            state: Some(InvocationState::new(
                invocation,
                InvocationUpdate::Accepted { invocation },
            )),
            changes: 0,
            waiting: false,
            origin: None,
            retries: None,
            spend: None,
            steps_under: None,
            undone: false,
            admission: Arc::new(()),
            reversing: Reversal::Idle,
            own_taken: None,
            read: ReadState::Unknown,
            secret: false,
            waiting_reason: None,
            executing_device: None,
            route,
            told: 0,
            seq: 0,
        }
    }

    /// `kept` with `recorded` added as its newest record, as the device records one.
    fn keeping(kept: &mut Kept, mut recorded: Recorded) -> InvocationId {
        let id = recorded.request.invocation;
        let seq = kept.next_seq;
        kept.next_seq = kept.next_seq.saturating_add(1);
        recorded.seq = seq;
        kept.by_id.insert(id, Arc::new(recorded));
        kept.order.insert(seq, id);
        id
    }

    /// A device keeping `records` calls in `w1`, each as `caller` made it and running at
    /// `runs`: none ended, so the bound the device puts on ended records keeps every one.
    fn device_keeping(
        records: usize,
        caller: &Caller,
        runs: &Arc<impl ActionProvider + Send + Sync + 'static>,
    ) -> Kept {
        let mut kept = Kept::default();
        for _ in 0..records {
            let route: Route = (
                Arc::clone(runs) as Arc<dyn ActionProvider + Send + Sync>,
                caller.clone(),
            );
            keeping(&mut kept, kept_record(caller, Some(route)));
        }
        kept
    }

    /// A provider that holds every ask how a call stands until `release`: a listing's asks
    /// stay unanswered, so its refresh thread asks on and never takes the device's lock while
    /// the listing itself copies records.
    struct Blocks {
        release: Arc<AtomicBool>,
    }

    impl ActionProvider for Blocks {
        fn query(
            &self,
            _: &Caller,
            _: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            Pending::ready(Ok(CataloguePage::default()))
        }

        fn invoke(
            &self,
            _: &Caller,
            _: InvokeRequest,
        ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
            Pending::ready(Err(ActionCallError::Unavailable {
                reason: "a measured provider runs nothing".to_owned(),
            }))
        }

        fn observe(&self, _: &Caller, _: &InvocationId) -> Option<InvocationState> {
            while !self.release.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            None
        }

        fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Ok(()))
        }
    }

    /// A device that notes, each time a read or a listing takes up the work it does past the
    /// device's lock, whether it found the lock free then, and what it noted.
    fn watching() -> (Invocations, Arc<Mutex<Vec<bool>>>) {
        let seen: Arc<Mutex<Vec<bool>>> = Arc::default();
        let hook = {
            let seen = Arc::clone(&seen);
            move |device: &Invocations| {
                let free = !matches!(
                    device.kept.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                );
                seen.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(free);
            }
        };
        (
            Invocations {
                past_the_lock: Some(Arc::new(hook)),
                ..Invocations::default()
            },
            seen,
        )
    }

    /// What a watcher's device noted, taken: each `true` a point where it found the device's
    /// lock free as it took up work past it.
    fn noted(seen: &Mutex<Vec<bool>>) -> Vec<bool> {
        std::mem::take(&mut *seen.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// A device keeps as many calls as it was asked for: a reader listing them all is not a
    /// call's to wait behind. Many calls are read and recorded while one thread lists every
    /// record again and again, and each answers within a small bound of the work it is.
    #[test]
    fn a_listing_does_not_hold_the_device_against_every_call() {
        const RECORDS: usize = 50_000;
        const WORKERS: usize = 8;
        const EACH: usize = 40;
        /// How long a call may take, at the 95th percentile, while everything is listed:
        /// well under a second, and far below one listing of a device keeping this many.
        const BOUND_US: u64 = 200_000;
        let invocations = Arc::new(Invocations::default());
        let caller = linked_caller();
        let runs = Arc::new(Runs::default());
        *invocations.kept() = device_keeping(RECORDS, &caller, &runs);
        let kept = Arc::new(
            invocations
                .kept()
                .order
                .values()
                .copied()
                .collect::<Vec<_>>(),
        );
        let stop = Arc::new(AtomicBool::new(false));
        let samples: Arc<Mutex<Vec<u64>>> = Arc::default();
        std::thread::scope(|scope| {
            let listing = {
                let invocations = Arc::clone(&invocations);
                let stop = Arc::clone(&stop);
                scope.spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        assert!(invocations.listed("w1").len() >= RECORDS);
                    }
                })
            };
            let mut workers = Vec::new();
            for worker in 0..WORKERS {
                let invocations = Arc::clone(&invocations);
                let caller = caller.clone();
                let runs = Arc::clone(&runs);
                let kept = Arc::clone(&kept);
                let samples = Arc::clone(&samples);
                workers.push(scope.spawn(move || {
                    let mut mine = Vec::with_capacity(EACH * 2);
                    for step in 0..EACH {
                        let at = (worker * EACH + step) % kept.len();
                        let started = std::time::Instant::now();
                        // Reading a call the device already keeps: what a follower does.
                        assert!(invocations.get(&caller, &kept[at]).is_some());
                        // And a call of its own, recorded and read back.
                        let request = request();
                        let id = request.invocation;
                        let route: Route = (
                            Arc::clone(&runs) as Arc<dyn ActionProvider + Send + Sync>,
                            caller.clone(),
                        );
                        invocations.record(&caller, &caller, &request, Some("w1"), route);
                        assert!(invocations.get(&caller, &id).is_some());
                        mine.push(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX));
                    }
                    samples
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend(mine);
                }));
            }
            for worker in workers {
                worker.join().expect("a worker's thread");
            }
            stop.store(true, Ordering::Relaxed);
            listing.join().expect("the listing's thread");
        });
        let mut all = std::mem::take(&mut *samples.lock().unwrap_or_else(PoisonError::into_inner));
        all.sort_unstable();
        let at = |percent: usize| all[(all.len() - 1) * percent / 100];
        let (median, p95, worst) = (at(50), at(95), all[all.len() - 1]);
        assert!(
            p95 < BOUND_US,
            "the 95th percentile call waited {p95} us behind the device's own listing \\
             (median {median} us, worst {worst} us)"
        );
    }

    /// A device keeps the calls it was asked for however many they are: reading one, and
    /// listing them all, copy what they hold and ask their providers only once the device's
    /// lock is back. Each of them notes every point where it takes that work up, and finds the
    /// lock free there: a read or a listing that copies its caller or its routes under the
    /// lock holds it against every call the device is carrying.
    #[test]
    fn a_read_and_a_listing_do_not_hold_the_device_lock() {
        const CALLER: usize = 16 * 1024 * 1024;
        const RECORDS: usize = 2_000;
        let heavy = invited_caller(CALLER);
        let runs = Arc::new(Runs::default());

        // One call, whose caller is large: what a follower reads. Deciding whether the reader
        // continues it copies both callers, and copying the record copies it once more.
        let (reading_device, reading_lock) = watching();
        let reading_device = Arc::new(reading_device);
        let reading_id = keeping(
            &mut reading_device.kept(),
            kept_record(&heavy, Some((Arc::clone(&runs) as _, heavy.clone()))),
        );
        assert!(reading_device.get(&heavy, &reading_id).is_some());
        assert_eq!(
            noted(&reading_lock),
            vec![true],
            "a read copied its caller under the device's lock"
        );

        // Many calls, one made by the large caller, all running at a provider that holds its
        // answers: the listing's refresh thread asks on, and never takes the device's lock
        // while the listing copies.
        let release = Arc::new(AtomicBool::new(false));
        let blocks = Arc::new(Blocks {
            release: Arc::clone(&release),
        });
        let (listing_device, listing_lock) = watching();
        let listing_device = Arc::new(listing_device);
        let small = Caller::local_person("ada")
            .in_workspace("w1")
            .in_new_execution();
        *listing_device.kept() = device_keeping(RECORDS, &small, &blocks);
        keeping(
            &mut listing_device.kept(),
            kept_record(&heavy, Some((Arc::clone(&blocks) as _, heavy.clone()))),
        );
        assert!(listing_device.listed("w1").len() > RECORDS);
        release.store(true, Ordering::Relaxed);
        let listing = noted(&listing_lock);
        // Each record's route is taken for its provider, and each record is copied for the
        // answer: every one of them without the lock.
        assert!(
            listing.len() > RECORDS,
            "a listing took up the work of {} records past the lock, fewer than the {} it lists",
            listing.len(),
            RECORDS + 1
        );
        assert!(
            listing.iter().all(|free| *free),
            "a listing copied its routes or its records under the device's lock"
        );
    }
}
