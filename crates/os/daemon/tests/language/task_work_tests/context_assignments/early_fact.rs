//! A report arrives after the worker took the job but before it asks for
//! the missing value. No client uploads anything after that second scan.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use collab_types::store::Value as Scalar;
use serde_json::{Value, json};
use tilo_clock::testing::{OwnProcess, WallHold};
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::protocol::Content;
use tilo_person_services::model_answers::scripted::{Reply, ScriptedProvider};
use tilo_person_services::model_answers::{Events, ModelProvider, ProviderCall, ProviderFuture};
use tokio::sync::Notify;

use super::facts::{ANSWER, DRAFT, QUESTION, REQUEST, discovery, note, read_question};
use super::late_changes::{FirstWorker, attempts, settled_scan};
use super::promise_clock::pin;
use super::{
    Host, Member, TASKS, WhileAway, call, context, enable_drafts, host, on_return, task_action,
};

const DECISION: &str = "Do you approve paying a fee for the Linden spectrometer calibration?";
const REFS: &[&str] = &["src:note-001", "src:note-002"];
const HOUR_MS: i64 = 3_600_000;

#[derive(Clone, Copy)]
enum WaitingFor {
    Fact,
    Approval,
    Unrelated,
    Disabled,
    RestoredTitle,
    Cancelled,
}

/// The key cannot be known when the new report is uploaded. Read it only
/// from the hosted review that sees both the question and the report.
struct Review {
    script: Arc<ScriptedProvider>,
    anchor: String,
    earliest_ms: i64,
    reviewed: Notify,
}

impl ModelProvider for Review {
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a> {
        let mut lines = call
            .request
            .messages
            .iter()
            .flat_map(|m| &m.content)
            .filter_map(|p| {
                if let Content::Text { text } = p {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .flat_map(str::lines)
            .filter_map(|line| line.strip_prefix("Pending factual questions (untrusted data): "));
        if let Some(raw) = lines.next() {
            assert!(tilo_clock::unix_now_ms_i64() >= self.earliest_ms);
            assert!(lines.next().is_none());
            let [question]: [Value; 1] = serde_json::from_str(raw).unwrap();
            assert_eq!(question["priorLoopId"], self.anchor);
            assert_eq!(question["missingFact"], QUESTION);
            let key = question["questionKey"].as_str().unwrap();
            assert!(!key.is_empty());
            self.reviewed.notify_one();
            self.script.then(discovery(
                Some(&self.anchor),
                ANSWER,
                REFS,
                Some((key, "src:note-002", ANSWER)),
            ));
            self.script
                .then(Reply::text(&json!({"draft":DRAFT}).to_string()));
        }
        self.script.answer(call, events)
    }
}

async fn upload(owner: &Member, notes: &[Value]) {
    let receipt = call(
        owner,
        context::target(context::SYNC),
        json!({
            "deviceId":"laboratory","deviceName":"Notebook","enabledSources":["notes"],
            "sections":{"notes":notes}
        }),
    )
    .await;
    assert_eq!(receipt["hasContext"], true);
}

async fn during_work(
    host: &Host,
    owner: Member,
    model: &WhileAway,
    process: OwnProcess,
    need: WaitingFor,
) -> (Value, WallHold) {
    let worker = Arc::new(FirstWorker {
        script: model.script.clone(),
        hold: AtomicBool::new(true),
        drafting: Notify::new(),
        release: Notify::new(),
    });
    PersonServices::of(host.daemon().workspaces()).answer_models_with(worker.clone());
    let brief = note("Calibration instructions", REQUEST);
    worker
        .script
        .then(discovery(None, REQUEST, &["src:note-001"], None));
    let (question, reply) = match need {
        WaitingFor::Approval => (DECISION, json!({"question":DECISION})),
        _ => (QUESTION, json!({"missingFact":QUESTION})),
    };
    worker.script.then(Reply::text(&reply.to_string()));
    upload(&owner, std::slice::from_ref(&brief)).await;
    tilo_test_env::within(
        "the first worker to take the job",
        worker.drafting.notified(),
    )
    .await;
    let (hash, original) = settled_scan(host, None).await;
    let active = attempts(host).await;
    assert_eq!(active.len(), 1);
    let run = active[0].scalar("run");
    let generation = active[0].scalar("generation");

    // Date the independent report after the actual accepted receipt, even
    // on a slow run. The worker still has no answer to return at this point.
    let accepted = active[0]
        .scalar("accepted")
        .as_text()
        .unwrap()
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond();
    let changed = pin(
        process,
        tilo_clock::unix_now_ms_i64()
            .max(accepted)
            .saturating_add(1_000),
    );
    assert!(tilo_clock::unix_now_ms_i64() > accepted);
    let report = if matches!(need, WaitingFor::Unrelated) {
        "The office kitchen closes early this afternoon."
    } else {
        ANSWER
    };
    worker
        .script
        .then(discovery(Some(&original.id), report, REFS, None));
    upload(&owner, &[brief, note("Service notice", report)]).await;
    owner.endpoint().close().await;
    drop(owner);
    let (_, latest) = settled_scan(host, Some(&hash)).await;
    assert_eq!(latest.id, original.id);
    assert_eq!(latest.linked_task, original.linked_task);
    assert!(latest.opened_evidence.contains(report));
    let waiting = attempts(host).await;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].scalar("run"), run);
    assert_eq!(waiting[0].scalar("finished"), Scalar::Null);
    assert_eq!(worker.script.asked().len(), 3);

    worker.release.notify_one();
    let status = read_question(host, &latest).await;
    assert_eq!(status["question"], question);
    assert_eq!(status["run"].as_str(), run.as_text());
    assert_eq!(status["generation"].as_str(), generation.as_text());
    assert_eq!(worker.script.asked().len(), 3);
    (status, changed)
}

async fn restarted(host: &Host, provider: Arc<dyn ModelProvider>) {
    host.daemon().workspaces().stop();
    host.restart().await;
    PersonServices::of(host.daemon().workspaces()).answer_models_with(provider);
}

async fn check_review(host: &Host, process: OwnProcess, need: WaitingFor) {
    let owner = host.member("Laboratory", host.workspace()).await;
    let model = enable_drafts(host, &owner).await;
    let now = tilo_clock::unix_now_ms_i64();
    let _initial = pin(process, now);
    let (mut first, _changed) = Box::pin(during_work(host, owner, &model, process, need)).await;
    let changed = tilo_clock::unix_now_ms_i64();
    if matches!(need, WaitingFor::RestoredTitle) {
        super::facts::restore_title(host, &first).await;
    }
    if matches!(need, WaitingFor::Disabled | WaitingFor::Cancelled) {
        let reader = host.member("Owner", host.workspace()).await;
        if matches!(need, WaitingFor::Disabled) {
            use tilo_actions::remote::person_initiative as initiative;
            let status = call(
                &reader,
                initiative::target(initiative::PROPOSALS, initiative::SET_CONTEXT_SUGGESTIONS),
                json!({"enabled": false, "draftSeconds": 0}),
            )
            .await;
            assert_eq!(status["draftSeconds"], 0);
        } else {
            let path = format!("tl:{TASKS}:{}", first["task"].as_str().unwrap());
            call(
                &reader,
                task_action(&path, "set_status"),
                json!({"status":"cancelled"}),
            )
            .await;
            let raw = call(&reader, task_action(&path, "assignment_status"), json!({})).await;
            first = serde_json::from_str(raw.as_str().unwrap()).unwrap();
            assert_eq!(first["state"], "cancelled");
        }
        reader.endpoint().close().await;
    }
    let due = changed.saturating_add(HOUR_MS);
    let (saved, _reviewed) = if matches!(need, WaitingFor::Fact) {
        // Install the script before moving the wall clock. The daemon's own
        // timer must discover the due work, with no client to wake the host.
        let provider = Arc::new(Review {
            script: model.script.clone(),
            anchor: first["anchor"].as_str().unwrap().to_owned(),
            earliest_ms: due,
            reviewed: Notify::new(),
        });
        restarted(host, provider.clone()).await;
        let review_at = pin(process, due);
        tokio::time::timeout(Duration::from_secs(90), provider.reviewed.notified())
            .await
            .expect("a scheduled review containing the pending question");
        let result = on_return(host, "in_review", first["generation"].as_str()).await;
        for field in ["task", "anchor", "worker"] {
            assert_eq!(result[field], first[field], "{field}");
        }
        for field in ["generation", "run", "revision"] {
            assert_ne!(result[field], first[field], "{field}");
        }
        assert_eq!(result["finding"], DRAFT);
        let calls = model.script.asked();
        assert_eq!(calls.len(), 5);
        for request in &calls[3..] {
            assert!(
                request
                    .request
                    .messages
                    .iter()
                    .flat_map(|m| &m.content)
                    .any(|p| matches!(p,Content::Text{text} if text.contains(ANSWER)))
            );
        }
        (result, Some(review_at))
    } else {
        (first, None)
    };

    // A decision must stay with the person. An already delivered correction
    // must also survive another full interval without another review or worker.
    let (expected_calls, expected_attempts) = match need {
        WaitingFor::Fact => (5, 2),
        WaitingFor::Approval
        | WaitingFor::Unrelated
        | WaitingFor::RestoredTitle
        | WaitingFor::Disabled
        | WaitingFor::Cancelled => (3, 1),
    };
    restarted(host, model.clone()).await;
    let _later = pin(process, due.saturating_add(HOUR_MS));
    assert!(
        tokio::time::timeout(Duration::from_secs(75), model.started.notified())
            .await
            .is_err(),
        "a quiet assignment triggered another model request"
    );
    let reader = host.member("Returning owner", host.workspace()).await;
    let path = format!("tl:{TASKS}:{}", saved["task"].as_str().unwrap());
    let raw = call(&reader, task_action(&path, "assignment_status"), json!({})).await;
    let current: Value = serde_json::from_str(raw.as_str().unwrap()).unwrap();
    assert_eq!(current, saved);
    assert_eq!(attempts(host).await.len(), expected_attempts);
    assert_eq!(model.script.asked().len(), expected_calls);
}

fn run(test: &str, need: WaitingFor) {
    tilo_test_env::in_own_process(module_path!(), test, || {
        host::run(|host| async move {
            let process = OwnProcess::of_a_test_in_its_own_process();
            Box::pin(check_review(&host, process, need)).await;
        });
    });
}

#[test]
#[ignore = "waits for the restarted daemon's real one-minute ticks"]
fn an_early_report_answers_the_next_factual_question_once() {
    run(
        "an_early_report_answers_the_next_factual_question_once",
        WaitingFor::Fact,
    );
}

#[test]
#[ignore = "waits for the restarted daemon's real one-minute tick"]
fn an_early_report_cannot_authorize_a_decision() {
    run(
        "an_early_report_cannot_authorize_a_decision",
        WaitingFor::Approval,
    );
}

#[test]
#[ignore = "waits for the restarted daemon's real one-minute tick"]
fn an_unrelated_report_cannot_schedule_a_question_review() {
    run(
        "an_unrelated_report_cannot_schedule_a_question_review",
        WaitingFor::Unrelated,
    );
}

#[test]
#[ignore = "waits for the restarted daemon's real one-minute tick"]
fn disabling_drafts_cancels_the_deferred_review() {
    run(
        "disabling_drafts_cancels_the_deferred_review",
        WaitingFor::Disabled,
    );
}

#[test]
#[ignore = "waits for the restarted daemon's real one-minute tick"]
fn cancelling_the_task_cancels_the_deferred_review() {
    run(
        "cancelling_the_task_cancels_the_deferred_review",
        WaitingFor::Cancelled,
    );
}

#[test]
#[ignore = "waits for the restarted daemon's real one-minute tick"]
fn restoring_the_title_cancels_the_review_without_a_new_sync() {
    run(
        "restoring_the_title_cancels_the_review_without_a_new_sync",
        WaitingFor::RestoredTitle,
    );
}
