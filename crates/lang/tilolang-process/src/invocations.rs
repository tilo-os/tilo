//! The invocations of the system's dispatch an instance's views show, and the tilolang lines the
//! person runs from them.
//!
//! A view reads an invocation by its id (`invoked(id)`): an agent's turn a reply keeps, each step
//! it made, a question it waits on. Nothing of it is stored in the app's record: the instance
//! reads the invocation's record from the workspace's invocations (`tilo.invocations`) through
//! the record API, on its own connection, as the caller it runs for, and
//! reads it again while it runs or waits, so the view moves as the invocation does. What a
//! person does to one (stop it, run it again, answer what it asks) is an action on its record
//! (`host.cancel`, `host.retry`, `host.resolve`), sent through the dispatch like any call.
//!
//! A view reads an engine job by its path (`engine.job(path)`, `devices/<device>/jobs/<job>`) the
//! same way: its record is the device's, read through the record API as the caller the instance
//! runs for, held open until the job moves again, and read no more once it ended
//! ([`Invocations::follow_job`]). A job this process ran with no device to hand it to is read
//! where it runs.
//!
//! A line the person runs (`run_line(r, line)`) is their own step: the session's program host
//! runs it as them (`session:programs#run-line`), every call it makes is theirs, and what it
//! answers is shown where they ran it (`lines_run(r)`) while the window is open. What it changed
//! is in the records it changed, credited to them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use collaboration::{CollabEvent, CollabRequest};
use serde_json::{Value, json};
use tilo_action_services::workspace_invocations::{self, Invocation};
use tilo_actions::InvocationId;
use tilo_actions::remote::{
    ActionCallError, InvocationReceipt, InvokeArgument, InvokeRequest, ReceiptStatus,
    RemoteActionMessage, ResourceReadRequest,
};
use tilo_process_services::time::{Duration, Instant};
use tilolang_tilo::instance::Instance;
use tilolang_tilo::runtime::platform::call_place;
use tilolang_tilo::runtime::value::ResourceRef;
use tilolang_tilo::runtime::{Invoked, LineRun};

/// How often the record of an invocation that runs or waits is read again.
const READ_AGAIN: Duration = Duration::from_millis(1000);
/// How long a read may go unanswered before it is asked again.
const READ_LOST: Duration = Duration::from_secs(10);

/// What the instance knows of the invocations its views read, and of the lines the person ran.
pub struct Invocations {
    /// The workspace the instance's record is in: where the invocations are read, and what their
    /// records are addressed by.
    workspace: String,
    /// Each invocation a view read, by the id it read it by.
    followed: BTreeMap<String, Followed>,
    /// The lines in flight, by the invocation they went out as.
    asked: HashMap<InvocationId, Asked>,
    /// The reads in flight, by their correlation: the invocation a view reads that each asks for.
    reads: BTreeMap<u64, String>,
    /// The next correlation a read is asked under.
    next_correlation: u64,
    /// The lines the person ran, by the place they ran them from, oldest first.
    lines: BTreeMap<String, Vec<LineRun>>,
    /// Places whose lines moved since the views were told.
    lines_moved: BTreeSet<String>,
    /// What waits to be sent.
    queued: Vec<RemoteActionMessage>,
    /// Each engine job a view read, by its path.
    jobs: BTreeMap<String, FollowedJob>,
    /// The job reads in flight, by their correlation: the path of the job each asks for.
    job_reads: BTreeMap<u64, String>,
    link_ready: bool,
}

/// How long a read of a job that has not ended waits for its next move.
const JOB_WAIT: Duration = Duration::from_secs(10);

/// One engine job a view reads.
#[derive(Default)]
struct FollowedJob {
    /// Where its record is (`devices/<device>`, and its id there); `None` for a job this process
    /// runs with no device, read where it runs.
    address: Option<(String, String)>,
    /// Its record as last read, and the revision it was read at.
    record: Option<Value>,
    revision: Option<String>,
    /// When it was last asked for, and whether an answer is still awaited.
    asked_at: Option<Instant>,
    waiting: bool,
    /// The views were told what was read last.
    told: bool,
}

impl FollowedJob {
    /// Whether the job it reads has ended: it moves no more.
    fn ended(&self) -> bool {
        self.record
            .as_ref()
            .and_then(|record| record.get("state"))
            .and_then(Value::as_str)
            .is_some_and(|state| matches!(state, "done" | "failed" | "cancelled"))
    }
}

/// One invocation a view reads.
#[derive(Default)]
struct Followed {
    /// Its id on the dispatch, as the id the view read it by names it; `None` for one that names
    /// no invocation, which reads as nothing.
    id: Option<InvocationId>,
    /// Its record as last read; `None` until it is, and for one the workspace holds none of.
    read: Option<Invoked>,
    /// When it was last asked for, and whether an answer is still awaited.
    asked_at: Option<Instant>,
    waiting: bool,
    /// The views were told what was read last.
    told: bool,
    /// The log said its last read answered no record: said once until one does.
    unread_said: bool,
}

/// What a call in flight was for.
enum Asked {
    /// The line run from the place, the `at`th of its lines.
    Line { place: String, at: usize },
}

impl Invocations {
    /// The invocations an instance of `workspace` reads.
    #[must_use]
    pub fn new(workspace: &str) -> Self {
        Self {
            workspace: workspace.to_owned(),
            followed: BTreeMap::new(),
            asked: HashMap::new(),
            reads: BTreeMap::new(),
            next_correlation: 1,
            lines: BTreeMap::new(),
            lines_moved: BTreeSet::new(),
            queued: Vec::new(),
            jobs: BTreeMap::new(),
            job_reads: BTreeMap::new(),
            link_ready: false,
        }
    }

    /// A view reads the engine job `path`: its record is read from now on, as it moves, until it
    /// ends. Jobs with process-only details and jobs run without a device are followed where
    /// they run. Other jobs are read through the device's record API.
    pub fn follow_job(&mut self, path: &str) {
        if path.is_empty() {
            // A view that holds no job yet reads nothing.
            return;
        }
        let address = (crate::engines::recorded() && !crate::engines::local_details(path))
            .then(|| tilo_actions::remote::parse_job_path(path))
            .flatten()
            .map(|(device, id)| (tilo_actions::remote::device_record_space(&device), id));
        self.jobs
            .entry(path.to_owned())
            .or_insert_with(|| FollowedJob {
                address,
                ..FollowedJob::default()
            });
    }

    /// Ask for each job record that is due: one never read, and one that has not ended once its
    /// last read answered. A read of one that was read waits for its next move.
    fn follow_jobs(&mut self) {
        let now = tilo_process_services::time::now();
        let mut due = Vec::new();
        for (path, followed) in &mut self.jobs {
            let Some((space, id)) = followed.address.clone() else {
                // Read where it runs: told whenever it moved since.
                let record = tilolang_engine::job(path);
                if record != followed.record {
                    followed.record = record;
                    followed.told = false;
                }
                continue;
            };
            if followed.ended() {
                continue;
            }
            let lost = followed.asked_at.is_some_and(|at| {
                now.saturating_duration_since(at) >= JOB_WAIT.saturating_add(READ_LOST)
            });
            if followed.waiting && !lost {
                continue;
            }
            followed.asked_at = Some(now);
            followed.waiting = true;
            due.push((path.clone(), space, id, followed.revision.clone()));
        }
        for (path, workspace, record, after) in due {
            let correlation = self.next_correlation;
            self.next_correlation = self.next_correlation.saturating_add(1);
            self.job_reads.insert(correlation, path);
            let wait_ms = after
                .is_some()
                .then(|| u32::try_from(JOB_WAIT.as_millis()).unwrap_or(u32::MAX));
            self.queued.push(RemoteActionMessage::ResourceRead {
                correlation,
                on_behalf_of: None,
                read: ResourceReadRequest {
                    workspace,
                    app: tilo_actions::remote::DEVICE_JOBS.to_owned(),
                    record,
                    joined: false,
                    after,
                    wait_ms,
                    answer: tilo_actions::remote::ReadAnswer::Reading,
                },
            });
        }
    }

    /// Take the reading `result` of the job `correlation` asked for.
    fn read_job(&mut self, correlation: u64, result: Option<&String>) -> bool {
        let Some(path) = self.job_reads.remove(&correlation) else {
            return false;
        };
        let Some(followed) = self.jobs.get_mut(&path) else {
            return true;
        };
        followed.waiting = false;
        let Some(text) = result else {
            // A read the device refused says nothing of the job: it is read again.
            tracing::debug!(%path, "a job's record was not read");
            return true;
        };
        let readings = match serde_json::from_str::<Value>(text) {
            Ok(readings) => readings,
            Err(why) => {
                tracing::warn!(%path, %why, "a job's reading is not JSON: it is read again");
                return true;
            }
        };
        followed.revision = readings
            .get("revision")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let record = match readings.pointer("/records/0/value") {
            Some(record) => {
                crate::engines::read_record(&path, record);
                Some(record.clone())
            }
            // The device holds none of it: lost when Tilo restarted, unless this process is
            // still making it.
            None if readings.pointer("/records/0/absent") == Some(&Value::Bool(true)) => {
                crate::engines::held_none_of(&path)
            }
            None => None,
        };
        if record.is_some() && record != followed.record {
            followed.record = record;
            followed.told = false;
        }
        true
    }

    /// How long until a record that runs or waits is due to be read again: `None` when no view
    /// reads one.
    #[must_use]
    pub fn wakes_in(&self) -> Option<std::time::Duration> {
        let now = tilo_process_services::time::now();
        self.followed
            .values()
            .filter(|followed| followed.id.is_some())
            .filter(|followed| {
                followed
                    .read
                    .as_ref()
                    .is_none_or(|read| matches!(read.state.as_str(), "running" | "waiting"))
            })
            .filter_map(|followed| {
                let after = if followed.waiting {
                    READ_LOST
                } else {
                    READ_AGAIN
                };
                followed.asked_at?.checked_add(after)
            })
            .min()
            .map(|due| due.saturating_duration_since(now))
    }

    pub(crate) fn rejoined(&mut self) {
        for followed in self.followed.values_mut() {
            (followed.asked_at, followed.waiting) = (None, false);
        }
        for job in self.jobs.values_mut() {
            (job.asked_at, job.waiting) = (None, false);
        }
    }

    /// Run `line`, which the person typed in `target`, as their own step.
    pub fn run_line(&mut self, target: &ResourceRef, line: &str) {
        let place = call_place(target);
        let lines = self.lines.entry(place.clone()).or_default();
        let at = lines.len();
        lines.push(LineRun {
            line: line.to_owned(),
            running: true,
            said: String::new(),
            failed: false,
        });
        self.lines_moved.insert(place.clone());
        let request = request(
            tilo_action_services::session_actions::run_line_target(),
            &json!({ "line": line }),
        );
        self.asked
            .insert(request.invocation, Asked::Line { place, at });
        self.queued.push(RemoteActionMessage::Invoke(request));
    }

    /// Follow every invocation `instance`'s views read now, and ask for the records that are due:
    /// one never read, and one that runs or waits once [`READ_AGAIN`] passed.
    pub fn follow(&mut self, instance: &Instance, connection: &crate::connection::Connection) {
        let ready = connection.manager().state().is_ready();
        if ready && !self.link_ready {
            self.rejoined();
        }
        self.link_ready = ready;
        self.follow_jobs();
        for read in instance.invoked_read() {
            self.followed
                .entry(read.clone())
                .or_insert_with(|| Followed {
                    id: invocation_in(&read),
                    ..Followed::default()
                });
        }
        let now = tilo_process_services::time::now();
        let mut due = Vec::new();
        for (read, followed) in &mut self.followed {
            let Some(id) = followed.id else {
                continue;
            };
            let since = followed
                .asked_at
                .map(|at| now.saturating_duration_since(at));
            let settled = followed
                .read
                .as_ref()
                .is_some_and(|read| !matches!(read.state.as_str(), "running" | "waiting"));
            let ask = match since {
                None => true,
                Some(_) if settled => false,
                Some(since) if followed.waiting => since >= READ_LOST,
                Some(since) => since >= READ_AGAIN,
            };
            if ask {
                followed.asked_at = Some(now);
                followed.waiting = true;
                due.push((read.clone(), id));
            }
        }
        for (read, id) in due {
            let correlation = self.next_correlation;
            self.next_correlation = self.next_correlation.saturating_add(1);
            self.reads.insert(correlation, read);
            self.queued.push(RemoteActionMessage::ResourceRead {
                correlation,
                on_behalf_of: None,
                read: ResourceReadRequest {
                    workspace: self.workspace.clone(),
                    app: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
                    record: id.0.to_string(),
                    joined: false,
                    after: None,
                    wait_ms: None,
                    answer: tilo_actions::remote::ReadAnswer::Reading,
                },
            });
        }
    }

    /// Send what is queued with `send`. A request the connection does not take is asked again on
    /// a later frame: a read when it is due again, a line never (it says it did not run).
    pub fn say(&mut self, mut send: impl FnMut(CollabRequest) -> bool) {
        for message in std::mem::take(&mut self.queued) {
            let (invocation, correlation) = match &message {
                RemoteActionMessage::Invoke(request) => (Some(request.invocation), None),
                RemoteActionMessage::ResourceRead { correlation, .. } => (None, Some(*correlation)),
                _ => (None, None),
            };
            if send(CollabRequest::RemoteAction {
                message,
                press: None,
            }) {
                continue;
            }
            if let Some(invocation) = invocation {
                if let Some(Asked::Line { place, at }) = self.asked.remove(&invocation) {
                    self.said(&place, at, "The line could not be sent: try again.", true);
                }
            } else if let Some(correlation) = correlation {
                if let Some(read) = self.reads.remove(&correlation)
                    && let Some(followed) = self.followed.get_mut(&read)
                {
                    followed.waiting = false;
                }
                if let Some(path) = self.job_reads.remove(&correlation)
                    && let Some(followed) = self.jobs.get_mut(&path)
                {
                    followed.waiting = false;
                }
            }
        }
    }

    /// Take `event` when it answers one of this instance's reads or lines. Whether it did.
    pub fn take(&mut self, event: &CollabEvent) -> bool {
        let CollabEvent::RemoteAction { message } = event else {
            return false;
        };
        if let RemoteActionMessage::ResourceReading {
            correlation,
            result,
        } = message
        {
            // Only a reading this instance asked for: the window's other readers ask theirs on
            // the same connection, and a reading none of these names is theirs to take.
            if self.read_job(*correlation, result.as_ref().ok()) {
                return true;
            }
            if !self.reads.contains_key(correlation) {
                return false;
            }
            self.read(*correlation, result.as_ref());
            return true;
        }
        let receipt = match message {
            RemoteActionMessage::Receipt(receipt) => receipt.clone(),
            RemoteActionMessage::Update {
                invocation,
                state: Some(state),
                ..
            } => InvocationReceipt {
                invocation: *invocation,
                status: state.receipt().status,
            },
            _ => return false,
        };
        if !self.asked.contains_key(&receipt.invocation) {
            return false;
        }
        // Admitted and running: its answer comes when it ends.
        if matches!(receipt.status, ReceiptStatus::Accepted) {
            return true;
        }
        match self.asked.remove(&receipt.invocation) {
            Some(Asked::Line { place, at }) => {
                let (said, failed) = line_answer(&receipt);
                self.said(&place, at, &said, failed);
            }
            None => {}
        }
        true
    }

    /// Tell `instance`'s views what moved: each invocation read since, and each place's lines.
    pub fn show(&mut self, instance: &mut Instance) {
        if let Some(host) = instance.host() {
            for (path, followed) in &mut self.jobs {
                if followed.told {
                    continue;
                }
                if let Some(record) = &followed.record {
                    host.runtime().set_job(path, record);
                }
                followed.told = true;
            }
        }
        for (read, followed) in &mut self.followed {
            if followed.told {
                continue;
            }
            instance.set_invoked(read, followed.read.as_ref());
            followed.told = true;
        }
        for place in std::mem::take(&mut self.lines_moved) {
            if let Some(lines) = self.lines.get(&place) {
                instance.set_lines(&place, lines);
            }
        }
    }

    /// Take the reading `result` of the invocation views read as `correlation` asked for.
    fn read(&mut self, correlation: u64, result: Result<&String, &ActionCallError>) {
        let Some(read) = self.reads.remove(&correlation) else {
            return;
        };
        let Some(followed) = self.followed.get_mut(&read) else {
            return;
        };
        followed.waiting = false;
        // What a view shows of an agent's turn and its steps comes from this read alone: one
        // that is refused or reads nothing leaves the view without them, so it is said, once
        // until a read answers again. It is read again when it is due.
        let item = match reading(result) {
            Ok(item) => {
                followed.unread_said = false;
                item
            }
            Err(why) => {
                if !std::mem::replace(&mut followed.unread_said, true) {
                    tracing::warn!(%read, %why, "an invocation a window shows was not read");
                }
                return;
            }
        };
        let id = followed.id.map(|id| id.0.to_string()).unwrap_or_default();
        let now = invoked(&self.workspace, &id, &item);
        if followed.read.as_ref() != Some(&now) {
            followed.read = Some(now);
            followed.told = false;
        }
    }

    /// The `at`th line of `place` answered `said`.
    fn said(&mut self, place: &str, at: usize, said: &str, failed: bool) {
        if let Some(line) = self
            .lines
            .get_mut(place)
            .and_then(|lines| lines.get_mut(at))
        {
            line.running = false;
            said.clone_into(&mut line.said);
            line.failed = failed;
            self.lines_moved.insert(place.to_owned());
        }
    }
}

/// An invocation of `target` with `argument`, as the instance's own call.
fn request(target: tilo_actions::remote::RemoteActionTarget, argument: &Value) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target,
        argument: InvokeArgument::Json(argument.as_object().cloned().unwrap_or_default()),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// The invocation the text `read` names: its id, alone or as the last step of the address it
/// is kept at (`<workspace>/<id>`, `tilo.invocations:<id>`, `…#answer:<id>`).
fn invocation_in(read: &str) -> Option<InvocationId> {
    read.rsplit(['/', ':', '#'])
        .find_map(|part| match part.trim().parse::<InvocationId>() {
            Ok(id) => Some(id),
            Err(why) => {
                tracing::trace!(%why, part, "a word of a read names no invocation");
                None
            }
        })
}

/// The invocation a read's `result` answers, or why it answers none: refused, or no record.
fn reading(result: Result<&String, &ActionCallError>) -> Result<Invocation, String> {
    let text = result.map_err(|refused| format!("refused: {refused}"))?;
    let readings = serde_json::from_str::<Value>(text)
        .map_err(|why| format!("its reading is not JSON: {why}"))?;
    let value = readings
        .pointer("/records/0/value")
        .cloned()
        .ok_or_else(|| "it reads as no record".to_owned())?;
    serde_json::from_value::<Invocation>(value)
        .map_err(|why| format!("its reading is no invocation: {why}"))
}

/// `item`, the record of the invocation `id`, as a view reads it.
fn invoked(workspace: &str, id: &str, item: &Invocation) -> Invoked {
    let state = serde_json::to_value(item.status)
        .ok()
        .and_then(|status| status.as_str().map(str::to_owned))
        .unwrap_or_default();
    let duration_ms = item
        .ended_ms
        .map_or(0, |ended| ended.saturating_sub(item.started_ms).max(0));
    let input_tokens = item
        .spend
        .as_ref()
        .map(|s| i64::try_from(s.input_tokens).unwrap_or(i64::MAX))
        .or_else(|| {
            item.output
                .as_ref()
                .and_then(|o| o.get("input_tokens"))
                .and_then(Value::as_i64)
        })
        .unwrap_or(0);
    let output_tokens = item
        .spend
        .as_ref()
        .map(|s| i64::try_from(s.output_tokens).unwrap_or(i64::MAX))
        .or_else(|| {
            item.output
                .as_ref()
                .and_then(|o| o.get("output_tokens"))
                .and_then(Value::as_i64)
        })
        .unwrap_or(0);
    let tokens = item
        .output
        .as_ref()
        .and_then(|o| o.get("tokens"))
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)
        .unwrap_or_else(|| input_tokens.saturating_add(output_tokens));
    Invoked {
        workspace: workspace.to_owned(),
        id: id.to_owned(),
        state,
        action: item.action.clone().unwrap_or_default(),
        title: item.title.clone().unwrap_or_default(),
        summary: item.summary.clone().unwrap_or_default(),
        failure: item.failure.clone().unwrap_or_default(),
        // The invocations it made, its steps: its own calls of the same id are not steps of it.
        calls: item
            .calls
            .iter()
            .filter(|call| call.as_str() != id)
            .cloned()
            .collect(),
        provider: answered(item, "provider", |spend| spend.provider.as_deref()),
        model: answered(item, "model", |spend| spend.model.as_deref()),
        cost: cost_of(item),
        made: item.made.clone(),
        duration_ms,
        output: format_output(item.output.as_ref()),
        changes: item.changes,
        undone: item.undone,
        undoable: item.undoable,
        tokens,
        input_tokens,
        output_tokens,
        started_ms: item.started_ms,
    }
}

/// Compact readable text of an invocation's output value, bounded so a large payload never floods
/// the conversation view.
fn format_output(output: Option<&Value>) -> String {
    const MAX_OUTPUT_CHARS: usize = 1200;
    let Some(value) = output else {
        return String::new();
    };
    let text = match value {
        Value::Null => return String::new(),
        Value::String(s) => s.trim().to_owned(),
        Value::Object(map) => {
            // Skip pure turn-metadata objects (`provider`/`model`/`cost_usd`/`tokens`/`taken`/`summary`).
            let visible: serde_json::Map<String, Value> = map
                .iter()
                .filter(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "provider" | "model" | "cost_usd" | "tokens" | "taken" | "summary"
                    )
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if visible.is_empty() {
                return String::new();
            }
            serde_json::to_string_pretty(&Value::Object(visible)).unwrap_or_default()
        }
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= MAX_OUTPUT_CHARS {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// What answered the model calls of `item` under `key` (`provider`, `model`): what an agent's
/// turn answered with keeps them (`provider`, `model`), and a model call keeps its spend.
fn answered(
    item: &Invocation,
    key: &str,
    spent: impl Fn(&workspace_invocations::Spend) -> Option<&str>,
) -> String {
    item.output
        .as_ref()
        .and_then(|output| output.get(key))
        .and_then(Value::as_str)
        .or_else(|| item.spend.as_ref().and_then(spent))
        .unwrap_or_default()
        .to_owned()
}

/// What the model calls of `item` cost, in US dollars: a turn's whole cost as it answered it
/// (`cost_usd`), else the spend its one model call kept.
fn cost_of(item: &Invocation) -> f64 {
    #[allow(
        clippy::cast_precision_loss,
        reason = "a cost in dollars is shown, never counted again"
    )]
    let spent = || {
        item.spend
            .as_ref()
            .map(|spend| spend.cost_micros as f64 / 1_000_000.0)
    };
    item.output
        .as_ref()
        .and_then(|output| output.get("cost_usd"))
        .and_then(Value::as_f64)
        .or_else(spent)
        .unwrap_or_default()
}

/// What a line's run answered, in the person's words, and whether it failed.
fn line_answer(receipt: &InvocationReceipt) -> (String, bool) {
    match &receipt.status {
        ReceiptStatus::Completed { output } => {
            let value = output.value.clone().unwrap_or_default();
            let text = |key: &str| {
                value
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            };
            let said = Some(text("person_text"))
                .filter(|said| !said.is_empty())
                .unwrap_or_else(|| text("text"));
            let failed = value.get("failed").and_then(Value::as_bool) == Some(true);
            (said, failed)
        }
        ReceiptStatus::Failed { error } => (error.message.clone(), true),
        ReceiptStatus::Rejected { error } => (error.to_string(), true),
        ReceiptStatus::Cancelled { .. } => ("Stopped.".to_owned(), true),
        ReceiptStatus::Accepted => (String::new(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invocation_is_found_in_the_address_it_is_kept_at() {
        let id = InvocationId::new();
        let text = id.0.to_string();
        for kept in [
            text.clone(),
            format!("w1/{text}"),
            format!("tilo.invocations:{text}"),
            format!("agents.agent:a1#answer:{text}"),
        ] {
            assert_eq!(invocation_in(&kept), Some(id), "{kept}");
        }
        assert_eq!(invocation_in("not an invocation"), None);
        assert_eq!(invocation_in(""), None);
    }
    /// An agent's turn reads with the model that answered it and what it cost, as its answer
    /// keeps them; a model call alone, as its spend keeps them.
    #[test]
    fn a_turn_reads_with_the_model_that_answered_it() {
        let turn = Invocation {
            output: Some(json!({
                "taken": true, "provider": "Fake", "model": "fake-model", "cost_usd": 0.25,
            })),
            ..Invocation::default()
        };
        let read = invoked("w1", "t1", &turn);
        assert_eq!(
            (read.provider.as_str(), read.model.as_str()),
            ("Fake", "fake-model")
        );
        assert!((read.cost - 0.25).abs() < 1e-9, "{}", read.cost);
        let call = Invocation {
            spend: Some(workspace_invocations::Spend {
                provider: Some("Fake".to_owned()),
                model: Some("fake-model".to_owned()),
                cost_micros: 500_000,
                ..workspace_invocations::Spend::default()
            }),
            ..Invocation::default()
        };
        let read = invoked("w1", "c1", &call);
        assert_eq!(
            (read.provider.as_str(), read.model.as_str()),
            ("Fake", "fake-model")
        );
        assert!((read.cost - 0.5).abs() < 1e-9, "{}", read.cost);
    }

    /// A read that answers no invocation says why: refused, or no record.
    #[test]
    fn a_read_that_answers_no_invocation_says_why() {
        let refused = ActionCallError::NotPermitted;
        assert!(reading(Err(&refused)).unwrap_err().starts_with("refused"));
        let empty = json!({ "records": [] }).to_string();
        assert_eq!(reading(Ok(&empty)).unwrap_err(), "it reads as no record");
        let one = json!({ "records": [{ "value": { "action": "so.tilo.tasks#new_task" } }] });
        assert_eq!(
            reading(Ok(&one.to_string())).unwrap().action.as_deref(),
            Some("so.tilo.tasks#new_task")
        );
    }

    #[test]
    fn a_link_ready_again_asks_every_followed_read_at_once() {
        let mut reads = Invocations::new("workspace");
        let read = Followed {
            id: Some(InvocationId::new()),
            asked_at: Some(tilo_process_services::time::now()),
            waiting: true,
            ..Followed::default()
        };
        reads.followed.insert("x".to_owned(), read);
        assert!(reads.wakes_in().unwrap() > Duration::from_secs(1));
        reads.rejoined();
        assert!(reads.wakes_in().is_none(), "every read is due now");
    }
}
