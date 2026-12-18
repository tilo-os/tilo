//! The invocations that hold an engine job: their handlers, their idle deadline, and their
//! cancellation.
//!
//! A job is the device's record (`devices/<device>/jobs/<job>`), kept by the daemon that runs the
//! engine. The call that started it stays open until the job ends, and the daemon ends it here:
//! the job's record names the invocation, its app and workspace and the handlers the app asked
//! for, and this runs them through the one dispatch, as child calls of that invocation.
//!
//! A `done` handler runs once when the job ends; a `progress` handler runs on each move, coalesced
//! so at most one of them is in flight, with a final one before `done`. Each is
//! `{"resource", "action", "arguments"}`: the address of an action the app publishes in its
//! workspace, with the arguments it is called with. The handler's outcome ends the invocation; a
//! job that names no `done` handler ends it with the job's own outcome, and a job that failed or
//! was cancelled ends it as failed or cancelled.
//!
//! While a live job is held the invocation is never expired as idle ([`AppBrokerState::
//! hold_jobs`]), and cancelling it cancels the jobs it started ([`AppBrokerState::
//! serve_job_canceller`]): each reads cancelled with its `done` handler run once, and the
//! invocation answers cancelled.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tilo_actions::remote::{
    ActionCallError, InvocationReceipt, InvocationState, InvokeArgument, InvokeRequest, Pending,
    ReceiptStatus, RemoteActionTarget,
};
use tilo_actions::{ActionAddress, ActionFailure, ActionOutput, InvocationId, InvocationUpdate};
use tilo_lock::MutexRecover as _;

use super::AppBrokerState;

/// The argument of a handler the app left for the job: the job's record goes there.
const JOB_SLOT: &str = "$job";

/// How long a handler's own answer is waited for before its invocation hears it did not come.
const HANDLER_DEADLINE: Duration = Duration::from_secs(300);

/// What the daemon does for a job's invocation: the handlers the app asked for, its hold on the
/// idle deadline, and its cancellation.
pub trait JobEffects: Send + Sync {
    /// The job `record` moved and has not ended: run its `progress` handler, coalesced.
    fn progress(&self, record: &Value);

    /// The job `record` ended: run its final `progress` handler and then its `done` handler once,
    /// and end its invocation with that handler's outcome (or the job's own).
    fn ended(&self, record: &Value);

    /// The invocation `invocation` now runs a live job: never expire it as idle while it does.
    /// `waited`: the run that started the job waits on it, and answers the invocation itself.
    fn hold(&self, invocation: &str, waited: bool);

    /// The last live job of `invocation` ended.
    fn release(&self, invocation: &str);

    /// Wait up to `within` for the invocation `invocation` to run here: a job its action starts
    /// reaches the device before the call that started it may, the two on different links, so a
    /// start decides nothing against a call the device has not been told of yet. Nothing by
    /// default, and nothing once the call runs.
    fn await_call(&self, invocation: &str, within: Duration) {
        let _ = (invocation, within);
    }

    /// Whom a job started under `invocation` acts as: its caller's member and name ([`vouched`]).
    ///
    /// # Errors
    /// The invocation runs no longer, or its caller is not whom `by` names.
    fn actor(&self, invocation: &str, workspace: &str, by: &str) -> Result<Value, String>;
}

impl AppBrokerState {
    /// The invocation `invocation` now runs a live job: it is never expired as idle while it does.
    pub fn hold_jobs(&self, invocation: &str) {
        if let Ok(mut held) = self.job_invocations.lock() {
            held.insert(invocation.to_owned());
        }
    }

    /// The invocation `invocation` runs a live job its run waits on: it is never expired as idle
    /// while the job runs, and a cancel of it goes to its app, whose run stops the job and ends
    /// as cancelled.
    pub fn hold_waited_jobs(&self, invocation: &str) {
        self.hold_jobs(invocation);
        if let Ok(mut waited) = self.waited_invocations.lock() {
            waited.insert(invocation.to_owned());
        }
    }

    /// The last live job of `invocation` ended.
    pub fn release_jobs(&self, invocation: &str) {
        if let Ok(mut held) = self.job_invocations.lock() {
            held.remove(invocation);
        }
        if let Ok(mut waited) = self.waited_invocations.lock() {
            waited.remove(invocation);
        }
    }

    /// Whether `invocation` holds a live job: it is never expired as idle while it does.
    pub(super) fn held_by_job(&self, invocation: &InvocationId) -> bool {
        self.job_invocations
            .lock()
            .is_ok_and(|held| held.contains(&invocation.to_string()))
    }

    /// The update the invocation `invocation` runs under here, or the one it ended with when
    /// this broker took it: what a handler's call was answered with once its run ended.
    fn invocation_update(&self, invocation: &InvocationId) -> Option<InvocationUpdate> {
        if let Ok(pending) = self.pending_invocations.lock()
            && let Some(job) = pending
                .values()
                .find(|job| job.update.invocation() == *invocation)
        {
            return Some(job.update.clone());
        }
        self.completed_invocations
            .lock()
            .ok()
            .and_then(|completed| {
                completed
                    .values()
                    .find(|(_, update)| update.invocation() == *invocation)
                    .map(|(_, update)| update.clone())
            })
    }

    /// What cancels the jobs of a held invocation, once the daemon runs them.
    pub fn serve_job_canceller(&self, cancels: Arc<dyn Fn(&InvocationId) + Send + Sync>) {
        if let Ok(mut canceller) = self.job_canceller.lock() {
            *canceller = Some(cancels);
        }
    }

    /// Cancel the jobs of the held invocation `invocation`, when a daemon runs them: whether it
    /// was held by a job.
    pub(super) fn cancel_held_jobs(&self, invocation: &InvocationId) -> bool {
        if !self.held_by_job(invocation) {
            return false;
        }
        // A run that waits on its job is stopped through its app: it stops the job and ends.
        if self
            .waited_invocations
            .lock()
            .is_ok_and(|waited| waited.contains(&invocation.to_string()))
        {
            return false;
        }
        let cancels = self.job_canceller.lock().ok().and_then(|held| held.clone());
        if let Some(cancels) = cancels {
            cancels(invocation);
        }
        true
    }

    /// The peer the invocation `invocation` runs on, when it runs here.
    fn running_peer(&self, invocation: &InvocationId) -> Option<u64> {
        let mut matching = self
            .pending_invocations
            .lock()
            .ok()?
            .values()
            .filter(|pending| pending.update.invocation() == *invocation)
            .map(|pending| pending.peer_id)
            .take(2)
            .collect::<Vec<_>>();
        (matching.len() == 1).then(|| matching.pop()).flatten()
    }

    /// End the invocation `parent` with `update`, as its app's last update would, answering
    /// whether it was still running. The daemon does this when the job the invocation holds ends.
    pub fn settle_held_invocation(
        self: &Arc<Self>,
        parent: InvocationId,
        update: InvocationUpdate,
    ) -> bool {
        let Some(peer) = self.running_peer(&parent) else {
            return false;
        };
        let Some(job) = self.pending_invocations.lock().ok().and_then(|pending| {
            pending
                .iter()
                .find(|(_, pending)| {
                    pending.peer_id == peer && pending.update.invocation() == parent
                })
                .map(|(id, _)| *id)
        }) else {
            return false;
        };
        let state = Arc::clone(self);
        tilo_rt::part().spawn(async move {
            if let Err(error) = state.apply_invocation_update(peer, job, update, None).await {
                tracing::warn!(%error, "the invocation a job held could not be ended");
            }
        });
        true
    }

    /// A job's handler is a child call admitted as its parent's caller.
    fn invoke_job_handler(
        self: &Arc<Self>,
        job: &Job,
        kind: &str,
        handler: &Value,
    ) -> Option<Pending<Result<InvocationReceipt, ActionCallError>>> {
        let parent = job.invocation;
        let workspace = job.workspace.as_str();
        let app = job.app.as_str();
        let peer = self.running_peer(&parent)?;
        let (caller, _reach) = self.running_for(peer, parent)?;
        let (resource, action) = handler_address(handler)?;
        let arguments = handler_arguments(handler, &job.record);
        // A handler runs whether or not a window of its app is open: an app that publishes
        // nothing here yet is started with no window first.
        if !self.publishes_in(workspace, app)
            && let Some(launcher) = self.services.launcher.as_ref()
            && let Err(error) = launcher.windowless(app, workspace, None, None)
        {
            tracing::warn!(%app, %workspace, %error, "failed to launch windowless app for job handler");
        }
        let request = InvokeRequest {
            asks: false,
            invocation: handler_invocation(job, kind, &resource, &action),
            target: RemoteActionTarget {
                provider: tilo_actions::remote::workspace_provider(workspace),
                address: ActionAddress::new(resource, action),
            },
            argument: InvokeArgument::Json(arguments),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: Some(parent),
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        Some(self.action_invoke_with_origin(&caller, None, None, None, &request))
    }

    /// Whether the app `app` publishes anything in `workspace` now.
    fn publishes_in(&self, workspace: &str, app: &str) -> bool {
        self.publishers.surfaces.lock().is_ok_and(|surfaces| {
            surfaces
                .values()
                .any(|surface| surface.app_id == app && surface.route.cluster_id == workspace)
        })
    }
}

/// The arguments `handler` is invoked with: its own, the job's `record` in each the app left for
/// the job.
fn handler_arguments(handler: &Value, record: &Value) -> serde_json::Map<String, Value> {
    let mut arguments = handler
        .get("arguments")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for argument in arguments.values_mut() {
        if argument.get(JOB_SLOT).is_some() {
            argument.clone_from(record);
        }
    }
    arguments
}

/// The resource and action `handler` names, when it names one.
fn handler_address(handler: &Value) -> Option<(String, String)> {
    let resource = handler.get("resource").and_then(Value::as_str)?.to_owned();
    let action = handler.get("action").and_then(Value::as_str)?.to_owned();
    if resource.is_empty() || action.is_empty() {
        return None;
    }
    Some((resource, action))
}

/// Every live progress report is a new call, even when the job returns to a
/// previous state. Replaying the end must run each final handler just once.
fn handler_invocation(job: &Job, kind: &str, resource: &str, action: &str) -> InvocationId {
    if !job.ended {
        return InvocationId::new();
    }
    let mut hash = blake3::Hasher::new();
    hash.update(b"tilo.engine-job.handler.v2\0");
    hash.update(job.invocation.0.as_bytes());
    for part in [&job.workspace, &job.app, &job.id, kind, resource, action] {
        hash.update(&(part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash.finalize().as_bytes()[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    InvocationId(uuid::Uuid::from_bytes(bytes))
}

/// A job's first words, as the handlers and the end read them.
#[derive(Clone)]
struct Job {
    ended: bool,
    id: String,
    invocation: InvocationId,
    workspace: String,
    app: String,
    record: Value,
}

impl Job {
    fn of(record: &Value, ended: bool) -> Option<Self> {
        Some(Self {
            ended,
            id: record.get("id").and_then(Value::as_str)?.to_owned(),
            invocation: record
                .get("invocation")
                .and_then(Value::as_str)?
                .parse::<InvocationId>()
                .ok()?,
            workspace: record.get("workspace").and_then(Value::as_str)?.to_owned(),
            app: record.get("app").and_then(Value::as_str)?.to_owned(),
            record: record.clone(),
        })
    }

    /// The handler `kind` the app asked for, when it asked for one.
    fn handler(&self, kind: &str) -> Option<&Value> {
        self.record.get(kind).filter(|handler| !handler.is_null())
    }
}

/// The broker's job handlers: what a daemon's `DeviceJobs` calls as its jobs move.
pub struct JobHandlers {
    inner: Arc<Inner>,
}

/// The broker a job's handlers run on, and each job's coalesced `progress` call.
struct Inner {
    broker: Arc<AppBrokerState>,
    reports: Mutex<Reports>,
}

/// A slot exists while one worker owns a job. Only the newest pending
/// report matters. The final one supersedes any pending progress.
#[derive(Default)]
struct Reports(HashMap<String, Option<Job>>);

impl Reports {
    fn submit(&mut self, job: Job) -> Option<Job> {
        use std::collections::hash_map::Entry;
        match self.0.entry(job.id.clone()) {
            Entry::Vacant(slot) => {
                slot.insert(None);
                Some(job)
            }
            Entry::Occupied(mut slot) => {
                if slot.get().as_ref().is_none_or(|pending| !pending.ended) {
                    slot.insert(Some(job));
                }
                None
            }
        }
    }

    fn next(&mut self, id: &str) -> Option<Job> {
        let next = self.0.get_mut(id)?.take();
        if next.is_none() {
            self.0.remove(id);
        }
        next
    }
}

impl JobHandlers {
    /// The handlers of a broker's engine jobs.
    #[must_use]
    pub fn new(broker: &Arc<AppBrokerState>) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(Inner {
                broker: Arc::clone(broker),
                reports: Mutex::default(),
            }),
        })
    }
}

impl Inner {
    /// Run the handler `kind` for `job` and wait for its answer, `None` when the job names no
    /// such handler or the invocation no longer runs.
    fn call(&self, job: &Job, kind: &str) -> Option<InvocationReceipt> {
        let handler = job.handler(kind)?;
        let Some(asked) = self.broker.invoke_job_handler(job, kind, handler) else {
            tracing::warn!(job = %job.id, kind, invocation = %job.invocation, "a job's handler has no running call to run under");
            return None;
        };
        let admitted = match asked.wait_timeout(HANDLER_DEADLINE) {
            Ok(Some(Ok(admitted))) => admitted,
            Ok(Some(Err(error))) => {
                tracing::warn!(job = %job.id, kind, %error, "a job's handler was refused");
                return None;
            }
            Ok(None) | Err(_) => {
                tracing::warn!(job = %job.id, kind, "a job's handler was not answered");
                return None;
            }
        };
        Some(self.outcome(admitted))
    }

    /// What the handler answered: a call the dispatch delivers is taken with
    /// [`ReceiptStatus::Accepted`] and records what the run did when it ends, so a taken handler
    /// is waited on for that update, as the caller that made the call waits.
    fn outcome(&self, admitted: InvocationReceipt) -> InvocationReceipt {
        if !matches!(admitted.status, ReceiptStatus::Accepted) {
            return admitted;
        }
        let invocation = admitted.invocation;
        let Some(deadline) = tilo_clock::now().checked_add(HANDLER_DEADLINE) else {
            return admitted;
        };
        let mut changes = self.broker.invocation_changes();
        loop {
            if let Some(update) = self.broker.invocation_update(&invocation)
                && update.is_terminal()
            {
                return InvocationState::new(invocation, update).receipt();
            }
            let left = deadline.saturating_duration_since(tilo_clock::now());
            if left.is_zero() {
                return admitted;
            }
            // The handler runs on the app's thread: park this one until it ends, or the deadline
            // comes.
            let _ = tilo_rt::part()
                .block_on(async { tokio::time::timeout(left, changes.changed()).await });
        }
    }

    /// Queue on the reporting thread so a fast end cannot overtake progress.
    /// Only the worker waits for the app, never the reporter.
    fn submit(self: &Arc<Self>, record: &Value, ended: bool) {
        let Some(job) = Job::of(record, ended) else {
            return;
        };
        if !ended && job.handler("progress").is_none() {
            return;
        }
        let Some(mut job) = self.reports.lock_recover().submit(job) else {
            return;
        };
        let inner = Arc::clone(self);
        std::thread::spawn(move || {
            loop {
                warn_handler_failure(&job, "progress", inner.call(&job, "progress"));
                if job.ended {
                    inner.finish(&job);
                }
                let Some(next) = inner.reports.lock_recover().next(&job.id) else {
                    return;
                };
                job = next;
            }
        });
    }

    fn finish(&self, job: &Job) {
        if job.record.get(runtime_portal::process_link::JOB_WAITED) == Some(&Value::Bool(true)) {
            warn_handler_failure(job, "done", self.call(job, "done"));
            return;
        }
        let outcome = match self.call(job, "done") {
            Some(receipt) => update_of(job.invocation, receipt),
            None => job_outcome(job.invocation, &job.record),
        };
        self.broker.settle_held_invocation(job.invocation, outcome);
    }
}

impl JobEffects for JobHandlers {
    fn progress(&self, record: &Value) {
        self.inner.submit(record, false);
    }

    fn ended(&self, record: &Value) {
        self.inner.submit(record, true);
    }

    fn hold(&self, invocation: &str, waited: bool) {
        if waited {
            self.inner.broker.hold_waited_jobs(invocation);
        } else {
            self.inner.broker.hold_jobs(invocation);
        }
    }

    /// Wait up to `within` for the call to be admitted here, woken by every change of the
    /// invocations this broker runs rather than by a clock: the app's action starts its job the
    /// moment it runs, while the press that made it the person's is still on its way here.
    fn await_call(&self, invocation: &str, within: Duration) {
        let parsed = tilo_failure::ignored!(
            "a job's invocation is the id its app's action wrote",
            invocation.parse::<InvocationId>()
        );
        let Ok(invocation) = parsed else {
            return;
        };
        let broker = &self.inner.broker;
        if broker.running_peer(&invocation).is_some() {
            return;
        }
        let Some(deadline) = tilo_clock::now().checked_add(within) else {
            return;
        };
        let mut changes = broker.invocation_changes();
        loop {
            let left = deadline.saturating_duration_since(tilo_clock::now());
            if left.is_zero() || broker.running_peer(&invocation).is_some() {
                return;
            }
            // The engine host's thread is no runtime's own: the wait parks it until the call
            // lands here, or the deadline comes.
            let _ = tilo_rt::part()
                .block_on(async { tokio::time::timeout(left, changes.changed()).await });
        }
    }

    fn release(&self, invocation: &str) {
        self.inner.broker.release_jobs(invocation);
    }

    fn actor(&self, invocation: &str, workspace: &str, by: &str) -> Result<Value, String> {
        let broker = &self.inner.broker;
        let invocation = invocation
            .parse()
            .map_err(|_| "the job names no invocation")?;
        let (caller, _) = broker
            .running_peer(&invocation)
            .and_then(|peer| broker.running_for(peer, invocation))
            .ok_or("the call that started the job no longer runs")?;
        vouched(&caller, by, workspace)?;
        let member = caller.acting().member_id();
        Ok(serde_json::json!({"member": member, "name": caller.agent_name()}))
    }
}

/// Refuses a job whose `by` or `workspace`, its app's word, is not whom and where its
/// invocation's `caller` acts.
pub(crate) fn vouched(
    caller: &tilo_actions::remote::Caller,
    by: &str,
    workspace: &str,
) -> Result<(), String> {
    let acting = caller.acting();
    let person = acting.member_id().and_then(|member| {
        member
            .as_agent()
            .map(|(_, person)| person.as_str())
            .or_else(|| member.person_id())
    });
    if Some(by) != person || Some(workspace) != caller.workspace() {
        return Err(format!(
            "the job claims to act for {by}, which the call that started it does not"
        ));
    }
    Ok(())
}

/// What a ended job's own record comes to, for an invocation no handler ends.
fn job_outcome(invocation: InvocationId, record: &Value) -> InvocationUpdate {
    let detail = record.get("detail").cloned().unwrap_or(Value::Null);
    match record.get("state").and_then(Value::as_str) {
        Some("done") => InvocationUpdate::Succeeded {
            invocation,
            output: ActionOutput {
                value: Some(detail),
                ..ActionOutput::default()
            },
        },
        Some("cancelled") => InvocationUpdate::Cancelled {
            invocation,
            message: why(&detail).map(str::to_owned),
        },
        _ => failed(invocation, why(&detail).unwrap_or("the job failed")),
    }
}

/// Why a job's record ended as it did, under `why`, the one field its detail names it in.
fn why(detail: &Value) -> Option<&str> {
    detail.get("why").and_then(Value::as_str)
}

/// What a handler's receipt comes to, as its invocation's ending.
fn update_of(invocation: InvocationId, receipt: InvocationReceipt) -> InvocationUpdate {
    match receipt.status {
        ReceiptStatus::Completed { output } => InvocationUpdate::Succeeded { invocation, output },
        ReceiptStatus::Failed { error } => InvocationUpdate::Failed { invocation, error },
        ReceiptStatus::Rejected { error } => failed(invocation, &error.to_string()),
        ReceiptStatus::Cancelled { message } => InvocationUpdate::Cancelled {
            invocation,
            message,
        },
        ReceiptStatus::Accepted => {
            failed(invocation, "the handler did not answer within the deadline")
        }
    }
}

fn warn_handler_failure(job: &Job, kind: &str, receipt: Option<InvocationReceipt>) {
    if let Some(receipt) = receipt
        && !matches!(receipt.status, ReceiptStatus::Completed { .. })
    {
        tracing::warn!(
            job = %job.id,
            kind,
            status = ?receipt.status,
            "job handler did not complete cleanly"
        );
    }
}

fn failed(invocation: InvocationId, why: &str) -> InvocationUpdate {
    InvocationUpdate::Failed {
        invocation,
        error: ActionFailure {
            code: "job_handler_failed".into(),
            message: why.to_owned(),
            details: None,
            retryable: false,
        },
    }
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
