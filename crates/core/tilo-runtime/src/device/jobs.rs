//! The engine jobs this device runs, kept as its own records: `devices/<device>/jobs/<job>`.
//!
//! An engine job is work an app started and the device does: a cut rendered, a file encoded, a
//! page painted. The process that runs the engine reports each move of a job here, and the daemon
//! keeps it as the device's record, read and followed through the one record API
//! ([`tilo_actions::remote::ResourceReads`]) rather than a second path of its own: the address's
//! workspace is [`tilo_actions::remote::device_record_space`], which no workspace is, its app is
//! [`tilo_actions::remote::DEVICE_JOBS`], and its record is the job's id. A view, a script and an
//! agent read a job as they read a workspace's record, and a held read wakes when it moves.
//!
//! A job is in memory only, because it does not outlive the process that runs it: when that
//! process ends, every job of it that had not ended reads failed. A job that did end stays
//! readable for as long as the device runs, so the answer a person waited for is never taken
//! away.
//!
//! The record is a JSON object, written by the process that runs the engine, with the daemon
//! naming its own fields: `{id, app, workspace, invocation, by, op, state, detail}`, its `state`
//! one of `queued`, `running`, `done`, `failed` or `cancelled`. `invocation` is the call that
//! started the job, and `done` and `progress` are the handlers the app asked to run when the job
//! ends and as it moves ([`JobEffects`]).
//!
//! Who reads a job: the device itself, and any caller who may read the app the job runs in the
//! workspace it runs in ([`DeviceJobs::decided_by`]): the app's own read rule decides, so a job
//! never widens what its app shows.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Map, Value};
use tilo_actions::remote::{
    ActionCallError, Caller, DEVICE_JOBS, RESOURCE_READS_UNAVAILABLE, ReadingAnswer, ReadsAnswer,
    ResourceAddress, ResourceCopy, ResourceReadRequest, ResourceReads, ResourceWake,
    device_job_path, device_record_space,
};
use tilo_lock::{MutexRecover as _, RwLockRecover as _};

use super::workspaces::ServiceWorkspaces;

/// How long a job's start waits for the call that started it to reach the device: the process's
/// action starts the job the moment it runs, and the press that made it the person's travels its
/// own link here, behind whatever that link is still writing.
const CALL_ARRIVES_WITHIN: Duration = Duration::from_secs(2);

/// The device's engine jobs.
pub struct DeviceJobs {
    /// The device whose jobs these are.
    device: [u8; 32],
    /// The jobs as they stand, by id.
    records: Mutex<BTreeMap<String, JobRecord>>,
    /// The jobs a process handed this device that have no record yet ([`Self::making`]), each
    /// with the app whose readers will read it: to them it reads as still arriving, never as
    /// absent.
    making: Mutex<BTreeMap<String, ResourceAddress>>,
    /// Moves on with every job made or forgotten, waking a reader that followed one not yet made.
    revision: tokio::sync::watch::Sender<u64>,
    /// The workspaces this device holds, bound once the daemon runs: what decides whether a
    /// caller may read the app a job runs.
    workspaces: OnceLock<std::sync::Weak<ServiceWorkspaces>>,
    /// What the daemon does for a job's invocation, bound once the broker runs: filled by the
    /// part that serves it, and let go of as that part ends ([`Self::let_go`]), since it reaches
    /// the part's broker back.
    effects: std::sync::RwLock<Option<Arc<dyn JobEffects>>>,
    /// Processes keep this job table. A cancellation can reach a running
    /// process without keeping the whole device alive after shutdown.
    processes: OnceLock<std::sync::Weak<dyn JobProcesses>>,
}

/// One job as it stands, and the counter a reader following it wakes on.
struct JobRecord {
    value: Value,
    /// The process that reported it: which run of its app and workspace, so a later process of
    /// the same app never inherits its jobs.
    process: ProcessKey,
    revision: tokio::sync::watch::Sender<u64>,
}

/// How a job stands to one reader: shown as it stands, still arriving, or absent. A job the
/// reader may not read is absent to them, exactly as one the device holds no record of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Seen {
    Shown,
    Arriving,
    Absent,
}

/// A job the device is making ([`DeviceJobs::making`]): it reads as arriving until this is dropped.
pub struct Making<'a> {
    jobs: &'a DeviceJobs,
    job: String,
}

impl Drop for Making<'_> {
    fn drop(&mut self) {
        self.jobs.making.lock_recover().remove(&self.job);
        self.jobs.created();
    }
}

/// The process a job runs in, as the socket that reported it names us: the app, the workspace
/// and which run of them, never what the job's own record says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessKey {
    pub workspace: String,
    pub app: String,
    /// The process's start generation: two runs of one app in one workspace are two processes.
    pub generation: u64,
}

pub use tilo_app_host::collab_app_broker::JobEffects;

/// The processes that run this device's jobs: what a job cancelled with its invocation is told.
pub trait JobProcesses: Send + Sync {
    /// Stop running job `job` in `process`: the process that reported it, which has not ended.
    fn cancel(&self, process: &ProcessKey, job: &str);
}

/// Whether `state` is one a job does not leave: it ended.
#[must_use]
pub fn ended_state(state: &str) -> bool {
    matches!(state, "done" | "failed" | "cancelled")
}

/// The state `record` says a job is in, `queued` where it names none.
fn state_of(record: &Value) -> &str {
    record
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("queued")
}

/// The invocation `record` names as the one that started its job, when it names one.
fn invocation_of(record: &Value) -> Option<&str> {
    record
        .get("invocation")
        .and_then(Value::as_str)
        .filter(|invocation| !invocation.is_empty())
}

fn unavailable() -> ActionCallError {
    ActionCallError::Unavailable {
        reason: RESOURCE_READS_UNAVAILABLE.into(),
    }
}

impl DeviceJobs {
    /// The jobs of the device whose key is `device`, none yet.
    #[must_use]
    pub fn new(device: [u8; 32]) -> Arc<Self> {
        Arc::new(Self {
            device,
            records: Mutex::new(BTreeMap::new()),
            making: Mutex::new(BTreeMap::new()),
            revision: tokio::sync::watch::Sender::new(0),
            workspaces: OnceLock::new(),
            effects: std::sync::RwLock::new(None),
            processes: OnceLock::new(),
        })
    }

    /// The device whose jobs these are.
    #[must_use]
    pub const fn device(&self) -> [u8; 32] {
        self.device
    }

    /// The workspaces this device holds, bound once the daemon runs: what decides whether a
    /// caller may read a job's app.
    pub(crate) fn bind(&self, workspaces: &Arc<ServiceWorkspaces>) {
        let _ = self.workspaces.set(Arc::downgrade(workspaces));
    }

    /// What the daemon does for a job's invocation, bound once the broker runs.
    pub fn serve_effects(&self, effects: Arc<dyn JobEffects>) {
        *self.effects.write_recover() = Some(effects);
    }

    /// What the daemon does for a job's invocation, while the part that filled it serves.
    fn effects(&self) -> Option<Arc<dyn JobEffects>> {
        self.effects.read_recover().clone()
    }

    /// Let go of what the part that ends filled here: what it answered a job's invocation with
    /// reaches the part's broker back, and a job this device keeps no longer has one.
    pub fn let_go(&self) {
        *self.effects.write_recover() = None;
    }

    /// The processes that run the jobs, bound by the daemon: what a cancelled job is told.
    pub fn serve_processes(&self, processes: std::sync::Weak<dyn JobProcesses>) {
        let _ = self.processes.set(processes);
    }

    /// The job `job` moved, as `process` reported it of its own app. A job never leaves an ended
    /// state, so a move that arrives late cannot take back an answer a person already saw.
    pub fn moved(&self, process: &ProcessKey, job: &str, record: Value) {
        self.moved_for(process, (&process.workspace, &process.app), job, record);
    }

    /// The job `job` moved, as `process` reported it for the app `owner` (`(workspace, app)`)
    /// the daemon admitted it for: the device's engine host runs every app's shared work, and
    /// each job it runs is that app's.
    pub fn moved_for(
        &self,
        process: &ProcessKey,
        (workspace, app): (&str, &str),
        job: &str,
        record: Value,
    ) {
        if job.is_empty() {
            tracing::warn!(
                workspace = %process.workspace,
                app = %process.app,
                "a job says no id and is forgotten"
            );
            return;
        }
        let (value, first, moved, ended) = {
            let mut records = self.records.lock_recover();
            let before = records.get(job).map(|held| held.value.clone());
            if before
                .as_ref()
                .is_some_and(|before| ended_state(state_of(before)))
            {
                return;
            }
            // A job is one record whose fields move: a move that names only what changed keeps
            // the id, the invocation and the handlers the first word said.
            let mut fields = match before.clone() {
                Some(Value::Object(fields)) => fields,
                _ => Map::new(),
            };
            match record {
                Value::Object(record) => fields.extend(record),
                Value::Null => {}
                other => {
                    fields.insert("detail".to_owned(), other);
                }
            }
            let mut record = fields;
            // The job's path names it to whoever reads or stops it, as `engine.start` answered
            // it. Its app and workspace come from the process that runs it, never from what it
            // says of itself.
            record.insert(
                "id".to_owned(),
                Value::String(device_job_path(&self.device, job)),
            );
            record.insert("app".to_owned(), Value::String(app.to_owned()));
            record.insert("workspace".to_owned(), Value::String(workspace.to_owned()));
            let value = Value::Object(record);
            let state = state_of(&value).to_owned();
            let ended = ended_state(&state);
            let first = before.is_none();
            let moved = before
                .as_ref()
                .is_some_and(|before| state_of(before) != state);
            match records.get_mut(job) {
                Some(held) => {
                    held.value = value.clone();
                    held.revision
                        .send_modify(|revision| *revision = revision.wrapping_add(1));
                }
                None => {
                    records.insert(
                        job.to_owned(),
                        JobRecord {
                            value: value.clone(),
                            process: process.clone(),
                            revision: tokio::sync::watch::Sender::new(0),
                        },
                    );
                }
            }
            drop(records);
            (value, first, moved, ended)
        };
        self.created();
        let Some(effects) = self.effects() else {
            return;
        };
        let invocation = invocation_of(&value).map(str::to_owned);
        if ended {
            effects.ended(&value);
            if let Some(invocation) = &invocation
                && !self.invocation_live(invocation)
            {
                effects.release(invocation);
            }
        } else {
            if let Some(invocation) = &invocation {
                let waited =
                    value.get(runtime_portal::process_link::JOB_WAITED) == Some(&Value::Bool(true));
                effects.hold(invocation, waited);
            }
            // A job's first word is its start; every move after it is progress.
            if moved && !first {
                effects.progress(&value);
            }
        }
    }

    /// The process `process` ended: every job of it that had not ended reads failed, because a
    /// job does not outlive the process that runs it.
    pub fn ended_process(&self, process: &ProcessKey) {
        let ended: Vec<Value> = {
            let mut records = self.records.lock_recover();
            let mut ended = Vec::new();
            for held in records.values_mut() {
                if held.process != *process || ended_state(state_of(&held.value)) {
                    continue;
                }
                let mut record = match held.value.clone() {
                    Value::Object(record) => record,
                    _ => Map::new(),
                };
                record.insert("state".to_owned(), Value::String("failed".to_owned()));
                record.insert(
                    "detail".to_owned(),
                    serde_json::json!({ "why": "the process running the job ended" }),
                );
                held.value = Value::Object(record);
                held.revision
                    .send_modify(|revision| *revision = revision.wrapping_add(1));
                ended.push(held.value.clone());
            }
            drop(records);
            ended
        };
        if let Some(effects) = self.effects() {
            for record in &ended {
                effects.ended(record);
                if let Some(invocation) = invocation_of(record)
                    && !self.invocation_live(invocation)
                {
                    effects.release(invocation);
                }
            }
        }
        self.created();
    }

    /// How many jobs of `process` have not ended.
    #[must_use]
    pub fn live(&self, process: &ProcessKey) -> usize {
        self.records
            .lock_recover()
            .values()
            .filter(|held| held.process == *process && !ended_state(state_of(&held.value)))
            .count()
    }

    /// Whether `invocation` still runs a job that has not ended.
    #[must_use]
    pub fn invocation_live(&self, invocation: &str) -> bool {
        self.records.lock_recover().values().any(|held| {
            invocation_of(&held.value) == Some(invocation) && !ended_state(state_of(&held.value))
        })
    }

    /// Cancel every job `invocation` runs that has not ended, answering how many: what the
    /// daemon does when the call that started them is cancelled. Each ends as `cancelled`, its
    /// `done` handler running once, and the invocation answers cancelled.
    pub fn cancel_invocation(&self, invocation: &str) -> usize {
        let (ended, processes_running): (Vec<Value>, Vec<(ProcessKey, String)>) = {
            let mut records = self.records.lock_recover();
            let mut ended = Vec::new();
            let mut running = Vec::new();
            for held in records.values_mut() {
                if invocation_of(&held.value) != Some(invocation)
                    || ended_state(state_of(&held.value))
                {
                    continue;
                }
                let mut record = match held.value.clone() {
                    Value::Object(record) => record,
                    _ => Map::new(),
                };
                record.insert("state".to_owned(), Value::String("cancelled".to_owned()));
                record.insert(
                    "detail".to_owned(),
                    serde_json::json!({ "why": "the invocation that started the job was cancelled" }),
                );
                held.value = Value::Object(record);
                held.revision
                    .send_modify(|revision| *revision = revision.wrapping_add(1));
                if let Some(job) = held.value.get("id").and_then(Value::as_str) {
                    running.push((held.process.clone(), job.to_owned()));
                }
                ended.push(held.value.clone());
            }
            drop(records);
            (ended, running)
        };
        if let Some(processes) = self.processes.get().and_then(std::sync::Weak::upgrade) {
            for (process, job) in &processes_running {
                processes.cancel(process, job);
            }
        }
        if let Some(effects) = self.effects() {
            for record in &ended {
                effects.ended(record);
            }
        }
        if !ended.is_empty() {
            if let Some(effects) = self.effects() {
                effects.release(invocation);
            }
            self.created();
        }
        ended.len()
    }

    /// Whom a job started under `invocation` acts as ([`JobEffects::actor`]): nobody under none.
    /// A call on its way here is waited for a moment first ([`JobEffects::await_call`]): the
    /// process's action starts its job over its own link, which can carry the start here before
    /// the call the job is that person's press of.
    ///
    /// # Errors
    /// Why the job is refused.
    pub fn actor(&self, invocation: &str, workspace: &str, by: &str) -> Result<Value, String> {
        match self.effects() {
            Some(effects) if !invocation.is_empty() => {
                effects.await_call(invocation, CALL_ARRIVES_WITHIN);
                effects.actor(invocation, workspace, by)
            }
            _ => Ok(Value::Null),
        }
    }

    /// This device's running job at `path`, waited for: its line may reach the shell first.
    pub async fn running(&self, path: &str) -> Option<Value> {
        let (device, job) = tilo_actions::remote::parse_job_path(path)?;
        (device == self.device).then_some(())?;
        let mut moved = self.revision.subscribe();
        loop {
            if let Some(held) = self.records.lock_recover().get(&job) {
                return (!ended_state(state_of(&held.value))).then(|| held.value.clone());
            }
            moved.changed().await.ok()?;
        }
    }

    /// The app whose read rule decides who reads job `job`, and where: the app's record of the
    /// workspace it runs in. `None` when the device runs no such job.
    #[must_use]
    pub fn decided_by(&self, job: &str) -> Option<ResourceAddress> {
        let records = self.records.lock_recover();
        let record = &records.get(job)?.value;
        let workspace = record.get("workspace")?.as_str()?.to_owned();
        let app = record.get("app")?.as_str()?.to_owned();
        drop(records);
        Some(ResourceAddress {
            workspace,
            app,
            record: String::new(),
        })
    }

    /// The job `job` as it stands, for a reader the daemon has already decided may read it.
    #[must_use]
    pub fn copy(&self, job: &str) -> ResourceCopy {
        let records = self.records.lock_recover();
        match records.get(job) {
            Some(held) => ResourceCopy::reading(
                held.value.clone(),
                Some(revision_of(&held.revision).to_string()),
            ),
            None => ResourceCopy::Absent,
        }
    }

    /// A process handed this device job `job` of `app` in `workspace`, whose first record the
    /// device writes once it admitted it: until then, or until the guard is dropped, the job
    /// reads as still arriving to whoever may read that app there, and absent to anyone else.
    #[must_use]
    pub fn making(&self, job: &str, (workspace, app): (&str, &str)) -> Making<'_> {
        self.making.lock_recover().insert(
            job.to_owned(),
            ResourceAddress {
                workspace: workspace.to_owned(),
                app: app.to_owned(),
                record: String::new(),
            },
        );
        Making {
            jobs: self,
            job: job.to_owned(),
        }
    }

    /// How job `job` stands to `caller`. One the device holds none of, and one `caller` may not
    /// read, are absent alike: a job's id is a random name, so its absence tells nothing of
    /// anybody's work, and a view that follows a job this device lost when Tilo restarted reads
    /// that it is gone rather than being refused for as long as it asks. One being made reads as
    /// arriving to the readers it was handed for.
    fn seen_by(&self, caller: &Caller, job: &str) -> Seen {
        // Asked in this order: a job leaves `making` only once its record is in.
        let making = self.making.lock_recover().get(job).cloned();
        if let Some(address) = making {
            return if self.admits(caller, Some(address)) {
                Seen::Arriving
            } else {
                Seen::Absent
            };
        }
        if !self.records.lock_recover().contains_key(job) {
            return Seen::Absent;
        }
        if self.admits(caller, self.decided_by(job)) {
            Seen::Shown
        } else {
            Seen::Absent
        }
    }

    /// Whether `address` names one of this device's jobs.
    fn names(&self, address: &ResourceAddress) -> bool {
        address.app == DEVICE_JOBS && address.workspace == device_record_space(&self.device)
    }

    /// Whether `caller` may read the job whose app is `address`: the device itself, and any caller who may read the
    /// app the job runs in its workspace, decided as a read of that app's record is.
    fn admits(&self, caller: &Caller, address: Option<ResourceAddress>) -> bool {
        if caller.is_system() || caller.device_public_key() == Some(&self.device) {
            return true;
        }
        let Some(address) = address else {
            return false;
        };
        let Some(workspaces) = self.workspaces.get().and_then(std::sync::Weak::upgrade) else {
            return false;
        };
        // Decided now, never waited on: a decision still pending refuses.
        let reads = workspaces.copies().resource_reads();
        futures_util::FutureExt::now_or_never(reads.may_read(caller, &address))
            .is_some_and(|decided| decided.is_ok())
    }

    /// Note that the set of job ids moved, waking a reader that followed one not yet made.
    fn created(&self) {
        self.revision
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }
}

/// The revision a job stands at.
fn revision_of(revision: &tokio::sync::watch::Sender<u64>) -> u64 {
    *revision.borrow()
}

impl DeviceJobs {
    /// Job `address` as `caller` may read it now.
    fn read_job(
        &self,
        caller: &Caller,
        address: &ResourceAddress,
    ) -> Result<ResourceCopy, ActionCallError> {
        if !self.names(address) {
            return Err(unavailable());
        }
        match self.seen_by(caller, &address.record) {
            Seen::Shown => Ok(self.copy(&address.record)),
            Seen::Arriving => Err(unavailable()),
            Seen::Absent => Ok(ResourceCopy::Absent),
        }
    }

    /// Whether `caller` may read job `address` now.
    fn may_read_job(
        &self,
        caller: &Caller,
        address: &ResourceAddress,
    ) -> Result<(), ActionCallError> {
        if !self.names(address) {
            return Err(unavailable());
        }
        // Every reader may ask: what it may not read reads absent ([`Self::seen_by`]).
        let _ = caller;
        Ok(())
    }

    /// The jobs of `workspace` `caller` may read.
    fn list_jobs(
        &self,
        caller: &Caller,
        workspace: &str,
        app: &str,
    ) -> Result<Vec<tilo_actions::remote::ListedResource>, ActionCallError> {
        if app != DEVICE_JOBS || workspace != device_record_space(&self.device) {
            return Err(unavailable());
        }
        // The ids are taken before each is decided: deciding reads the job's record.
        let jobs: Vec<String> = {
            let records = self.records.lock_recover();
            records.keys().cloned().collect()
        };
        Ok(jobs
            .into_iter()
            .filter(|job| self.admits(caller, self.decided_by(job)))
            .map(|job| {
                tilo_actions::remote::ListedResource::document(ResourceAddress {
                    workspace: workspace.to_owned(),
                    app: DEVICE_JOBS.to_owned(),
                    record: job,
                })
            })
            .collect())
    }

    /// Wake `wake` once job `address` moves.
    fn watch_job(
        &self,
        caller: &Caller,
        address: &ResourceAddress,
        wake: &ResourceWake,
    ) -> Result<(), ActionCallError> {
        if !self.names(address) {
            return Err(unavailable());
        }
        // A job the caller reads absent wakes them as one not yet made does: on the next job made.
        let shown = self.seen_by(caller, &address.record) == Seen::Shown;
        let mut seen = {
            let records = self.records.lock_recover();
            records.get(&address.record).filter(|_| shown).map_or_else(
                || self.revision.subscribe(),
                |held| held.revision.subscribe(),
            )
        };
        let wake = wake.clone();
        tilo_rt::part().spawn(async move {
            if seen.changed().await.is_ok() {
                wake.wake();
            }
        });
        Ok(())
    }
}

impl ResourceReads for DeviceJobs {
    fn answer_read(
        self: std::sync::Arc<Self>,
        caller: &Caller,
        correlation: u64,
        read: tilo_actions::remote::ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer
    where
        Self: 'static,
    {
        Box::pin(tilo_action_calls::answer_read(
            self,
            caller.clone(),
            correlation,
            read,
        ))
    }

    fn read<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a ResourceAddress,
    ) -> ReadsAnswer<'a, ResourceCopy> {
        Box::pin(std::future::ready(self.read_job(caller, address)))
    }

    fn may_read<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a ResourceAddress,
    ) -> ReadsAnswer<'a, ()> {
        Box::pin(std::future::ready(self.may_read_job(caller, address)))
    }

    fn list<'a>(
        &'a self,
        caller: &'a Caller,
        workspace: &'a str,
        app: &'a str,
    ) -> ReadsAnswer<'a, Vec<tilo_actions::remote::ListedResource>> {
        Box::pin(std::future::ready(self.list_jobs(caller, workspace, app)))
    }

    fn watch<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a ResourceAddress,
        wake: &'a ResourceWake,
    ) -> ReadsAnswer<'a, ()> {
        Box::pin(std::future::ready(self.watch_job(caller, address, wake)))
    }
}

impl tilo_workspace_service::workspaces::DeviceJobReads for DeviceJobs {
    fn device(&self) -> [u8; 32] {
        self.device
    }

    fn decided_by(&self, job: &str) -> Option<ResourceAddress> {
        self.decided_by(job)
    }

    fn read(
        &self,
        caller: &Caller,
        address: &ResourceAddress,
    ) -> Result<ResourceCopy, ActionCallError> {
        self.read_job(caller, address)
    }

    fn may_read(&self, caller: &Caller, address: &ResourceAddress) -> Result<(), ActionCallError> {
        self.may_read_job(caller, address)
    }

    fn list(
        &self,
        caller: &Caller,
        workspace: &str,
        app: &str,
    ) -> Result<Vec<tilo_actions::remote::ListedResource>, ActionCallError> {
        self.list_jobs(caller, workspace, app)
    }

    fn watch(
        &self,
        caller: &Caller,
        address: &ResourceAddress,
        wake: &ResourceWake,
    ) -> Result<(), ActionCallError> {
        self.watch_job(caller, address, wake)
    }

    fn answer_read(
        self: Arc<Self>,
        caller: &Caller,
        correlation: u64,
        read: ResourceReadRequest,
    ) -> ReadingAnswer {
        Box::pin(tilo_action_calls::answer_read(
            self,
            caller.clone(),
            correlation,
            read,
        ))
    }
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
