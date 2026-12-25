//! Jobs whose work is the app's own action, run in batches in the background.
//!
//! `engine.start(step, done:, progress:)` with one of the app's actions where a device op would
//! stand starts a job the app does itself: the framework calls `step` again and again, each call
//! a batch of as many items as the action takes on, each handed the job as it stands
//! ([`crate::host_work::JobHandlers::step`]): the record every job is, with its `progress:`,
//! `done:` and cancel, run with or without a window of the app open.
//!
//! A batch answers the job's own detail as JSON: `done` and `total` how far the work has got,
//! `finished: true` that it is over, and everything else in the detail for `done:` to read.

use serde_json::{Map, Value as Json};

use crate::Runtime;
use crate::ids::Actor;
use crate::value::Value;

/// One job the app runs itself: what its next batch calls, who it runs as, and where it stands.
pub(crate) struct StepJob {
    /// The job's path, `devices/<device>/jobs/<job>`: what `engine.job` and `engine.cancel` name.
    pub path: String,
    /// The step action as the start wrote it (`{action, args}`, the job's place marked).
    pub step: Json,
    /// Who the batches run as: the invoker of the action that started the job.
    pub actor: Actor,
    /// The job's record as it stands, as every reader reads it.
    pub record: Json,
    /// A cancel asked of it that no batch has told yet.
    pub cancelled: bool,
}

fn count_of(record: &Json, field: &str) -> i64 {
    record
        .get("detail")
        .and_then(|detail| detail.get(field))
        .and_then(Json::as_i64)
        .unwrap_or(0)
}

impl Runtime {
    /// The job `path` of `app` began running the action `step` in batches as its invoker `actor`:
    /// its record first says `queued` at nothing of nothing, and every reader here reads it.
    pub(crate) fn begin_step_job(&self, app: &str, path: &str, op: &str, step: Json, actor: Actor) {
        let detail = serde_json::json!({ "done": 0, "total": 0 });
        let record = serde_json::json!({
            "id": path,
            "app": app,
            "op": op,
            "state": "queued",
            "detail": detail,
        });
        // Every batch tells this runtime's views directly, including the final one.
        self.core
            .jobs_followed
            .borrow_mut()
            .insert(path.to_owned(), crate::core::JobSource::Step);
        self.core.step_jobs.borrow_mut().push_back(StepJob {
            path: path.to_owned(),
            step,
            actor,
            record: record.clone(),
            cancelled: false,
        });
        self.tell_step_job(path, &record);
    }

    /// Whether a job of the app's own action waits for its next batch.
    #[must_use]
    pub fn step_jobs_waiting(&self) -> bool {
        !self.core.step_jobs.borrow().is_empty()
    }

    /// Run one batch of the job that waited longest, answering whether a job ran one. The batch
    /// runs on this thread, as the job's invoker, so what it writes lands before the next one.
    #[must_use]
    pub fn pump_step_job(&self) -> bool {
        let Some(mut job) = self.core.step_jobs.borrow_mut().pop_front() else {
            return false;
        };
        if job.cancelled {
            self.end_step_job(
                &job,
                "cancelled",
                &Json::String("someone stopped it".to_owned()),
            );
            return true;
        }
        let answered =
            crate::value::job_handler_call(&job.step, &crate::host_work::job_value(&job.record))
                .and_then(|call| {
                    match self.invoke_action(&job.actor, call) {
            Ok(crate::InvokeOutcome::Done(Value::Text(text))) => Ok(text),
            Ok(crate::InvokeOutcome::Done(other)) => Err(format!(
                "the app's step answered a {}, not the JSON that says how far its work got",
                other.kind_name()
            )),
            Ok(crate::InvokeOutcome::Waits { .. } | crate::InvokeOutcome::Asked(_)) => Err(
                "the app's step waits on a call, which one batch cannot: the action that starts \
                 the job asks the call, and the batch runs over what it answered"
                    .to_owned(),
            ),
            Ok(crate::InvokeOutcome::WaitsJob { .. }) => Err(
                "the app's step waits on a job, which one batch cannot: the step is the job's \
                 own work"
                    .to_owned(),
            ),
            Ok(crate::InvokeOutcome::Denied) => Err("the app's step was denied".to_owned()),
            Err(error) => Err(error.to_string()),
        }
                });
        let mut detail = match answered.and_then(|text| match serde_json::from_str::<Json>(&text) {
            Ok(Json::Object(detail)) => Ok(detail),
            _ => Err(format!(
                "the app's step answered `{text}`, which is no JSON object saying how far \
                     its work got"
            )),
        }) {
            Ok(detail) => detail,
            Err(why) => {
                self.end_step_job(&job, "failed", &Json::String(why));
                return true;
            }
        };
        // How far it has got never goes backwards: a batch that answers less than one before it
        // did leaves the count where people already saw it.
        let done = detail
            .get("done")
            .and_then(Json::as_i64)
            .unwrap_or_else(|| count_of(&job.record, "done"))
            .max(count_of(&job.record, "done"));
        let total = detail
            .get("total")
            .and_then(Json::as_i64)
            .unwrap_or_else(|| count_of(&job.record, "total"))
            .max(done);
        detail.insert("done".into(), Json::from(done));
        detail.insert("total".into(), Json::from(total));
        let finished = detail.get("finished") == Some(&Json::Bool(true));
        let detail = Json::Object(detail);
        if finished {
            self.end_step_job(&job, "done", &detail);
            return true;
        }
        job.record = standing(&job.record, "running", &detail);
        let (path, record) = (job.path.clone(), job.record.clone());
        self.tell_step_job(&path, &record);
        self.core.step_jobs.borrow_mut().push_back(job);
        true
    }

    /// Stop the job `path` of the app's own action after the batch it runs now: what
    /// `engine.cancel` asks. False when no such job runs.
    pub fn cancel_step_job(&self, path: &str) -> bool {
        let mut jobs = self.core.step_jobs.borrow_mut();
        let Some(job) = jobs.iter_mut().find(|job| job.path == path) else {
            return false;
        };
        job.cancelled = true;
        true
    }

    /// The job `job` ended at `state`, its detail `said`: the counts it had stay, and what ended
    /// it is said beside them.
    fn end_step_job(&self, job: &StepJob, state: &str, said: &Json) {
        let detail = match said {
            Json::Object(object) => Json::Object(object.clone()),
            other => {
                let mut detail = match job.record.get("detail") {
                    Some(Json::Object(detail)) => detail.clone(),
                    _ => Map::new(),
                };
                detail.insert("why".into(), other.clone());
                Json::Object(detail)
            }
        };
        let record = standing(&job.record, state, &detail);
        self.tell_step_job(&job.path, &record);
    }

    /// The job `path` moved: its record stands as `record` says here, for the views that read it,
    /// and for the device that keeps it.
    fn tell_step_job(&self, path: &str, record: &Json) {
        tilolang_engine::hear(path, record.clone());
        self.show_job(path, record);
        if let Some(host) = self.core.engine_work.borrow().as_ref() {
            host.moved(path, record);
        }
    }
}

fn standing(record: &Json, state: &str, detail: &Json) -> Json {
    let mut standing = match record {
        Json::Object(fields) => fields.clone(),
        _ => Map::new(),
    };
    standing.insert("state".into(), Json::String(state.to_owned()));
    standing.insert("detail".into(), detail.clone());
    Json::Object(standing)
}
