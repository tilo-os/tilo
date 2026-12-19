//! The assistant revisits an observation through the same task, including
//! when a person has already corrected a draft or stopped the work.
mod facts;

use std::time::Duration;

use serde_json::{Value, json};
use tilo_actions::ActionInvoker;
use tilo_actions::remote::Caller;
use tilo_app_host::agents::task_work::made_by;
use tilo_app_host::agents::{Outcome, triggered};
use tilo_workspace_service::agent_shortcuts::TASKS;

use super::super::on_device;
use super::Host;

fn as_agent(host: &Host, name: &str, at: &str, verb: &str, args: Value) -> Result<Value, String> {
    let caller = Caller::authenticated(host.root, [7; 32])
        .in_workspace(host.workspace.clone())
        .delegated_to(name);
    tokio::task::block_in_place(|| {
        on_device(
            &host.device,
            &host.workspaces,
            &host.workspace,
            ActionInvoker::admitted(caller.acting()),
            at,
            verb,
            serde_json::from_value(args).unwrap(),
        )
    })
    .map(|reply| reply.value.unwrap_or_default())
}

// The Assistant sends Tasks a frozen JSON selection. Tasks returns that
// exact string to the worker and archives it with the original attempt.
fn snapshot(text: &str) -> String {
    let source = "src:note-001";
    json!({
        "subject":"Forecast", "evidence":text, "date":"", "next":"Check the forecast",
        "references":[source],
        "sources":[{"id":source, "at":"", "text":format!("Weather station — {text}")}],
    })
    .to_string()
}

fn submission(host: &Host, key: &str) -> Value {
    json!({
        "submission": key, "who": host.caller().acting().member_id().unwrap(),
        "source": "assistant.context", "anchor": "estimate", "revision": "r1",
        "snapshot": snapshot("Initial forecast"), "goal": "Check the forecast", "seconds": 45,
    })
}

fn submit(host: &Host, key: &str) -> String {
    let task = as_agent(
        host,
        "scout",
        &format!("tl:{TASKS}"),
        "submit_assignment",
        submission(host, key),
    )
    .unwrap();
    made_by(&task, TASKS).unwrap().to_owned()
}

fn revision() -> Value {
    json!({
        "anchor": "estimate", "previous_revision": "r1", "revision": "r2",
        "snapshot": snapshot("Revised forecast"), "goal": "Check the new forecast",
    })
}

fn refresh(host: &Host, at: &str) -> Value {
    as_agent(host, "scout", at, "refresh_assignment", revision()).unwrap()
}

fn resolution(key: &str, revision: &str) -> Value {
    json!({"submission":key,"anchor":"estimate","revision":revision})
}

fn retire(host: &Host, at: &str, key: &str, revision: &str) -> Value {
    as_agent(
        host,
        "scout",
        at,
        "retire_assignment",
        resolution(key, revision),
    )
    .unwrap()
}

async fn draft(host: &Host, id: &str, run: &str, finding: &str) -> String {
    answer(host, id, run, json!({"draft": finding})).await
}

async fn answer(host: &Host, id: &str, run: &str, reply: Value) -> String {
    let mut input = String::new();
    let generation = host.generation(id).await;
    let session = host
        .worker(id, "scout")
        .await
        .take(Some(&generation), Some(run), &mut input)
        .await
        .unwrap();
    assert!(session.independent());
    let outcome = session
        .finish(
            Outcome::Answered(reply.to_string()),
            3,
            Duration::from_secs(2),
        )
        .await;
    assert!(matches!(outcome, Outcome::Answered(_)), "{outcome:?}");
    input
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreadable_selection_stops_the_claim_without_a_finding() {
    let host = Host::new().await;
    let mut args = submission(&host, "unreadable");
    args["snapshot"] = json!("Initial forecast");
    let task = as_agent(
        &host,
        "scout",
        &format!("tl:{TASKS}"),
        "submit_assignment",
        args,
    )
    .unwrap();
    let id = made_by(&task, TASKS).unwrap();
    let generation = host.generation(id).await;
    let mut input = String::new();
    let result = host
        .worker(id, "scout")
        .await
        .take(Some(&generation), Some("unreadable"), &mut input)
        .await;
    assert!(
        matches!(result, Err(ref reason) if reason == "Tasks returned unreadable draft sources")
    );
    assert!(input.is_empty());
    let status = host.assignment_status(id).await;
    assert_eq!(status["state"], "stopped");
    assert!(status["finding"].is_null());
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revision_keeps_the_budget_and_archives_the_original_selection() {
    let host = Host::new().await;
    let id = submit(&host, "forecast");
    let at = triggered::published(TASKS, &id);
    assert_eq!(refresh(&host, &at), "busy");
    draft(&host, &id, "initial", "First draft").await;
    let prior = host.generation(&id).await;
    let before = host.task(&id).await.work;
    assert_eq!(before.budget_ms, Some(45_000));
    assert_eq!(refresh(&host, &at), "updated");
    let new = host.generation(&id).await;
    assert_ne!(new, prior);
    assert_eq!(host.task(&id).await.work, before);
    assert_eq!(host.assignment_status(&id).await["revision"], "r2");
    assert_eq!(refresh(&host, &at), "busy");
    assert_eq!(retire(&host, &at, "forecast", "r2"), "busy");
    let archived = host.receipt("initial").await;
    for (field, expected) in [
        ("archived_revision", "r1"),
        ("archived_snapshot", snapshot("Initial forecast").as_str()),
        ("archived_goal", "Check the forecast"),
    ] {
        assert_eq!(archived.scalar(field).as_text(), Some(expected), "{field}");
    }
    let retry = as_agent(
        &host,
        "scout",
        &format!("tl:{TASKS}"),
        "submit_assignment",
        submission(&host, "forecast"),
    )
    .unwrap();
    assert_eq!(retry["id"], id);
    assert!(made_by(&retry, TASKS).is_none());
    assert!(
        host.try_act(
            &at,
            "continue_assignment",
            json!({
                "generation": prior, "run": "initial", "instruction": "Stale instruction"
            })
        )
        .await
        .is_err()
    );
    assert_eq!(host.generation(&id).await, new);

    let input = draft(&host, &id, "revised", "Revised draft").await;
    for expected in ["Revised forecast", "Check the new forecast", "First draft"] {
        assert!(input.contains(expected), "{input}");
    }
    assert!(!input.contains("Initial forecast") && !input.contains("Stale instruction"));
    assert_eq!(
        host.receipt("initial").await.scalar("finding").as_text(),
        Some("First draft")
    );
    assert_eq!(refresh(&host, &at), "current");
    for (field, wrong) in [
        ("snapshot", snapshot("Different").as_str()),
        ("goal", "Replace it"),
        ("revision", "r3"),
    ] {
        let mut changed = revision();
        changed[field] = json!(wrong);
        assert!(
            as_agent(&host, "scout", &at, "refresh_assignment", changed).is_err(),
            "{field}"
        );
    }
    assert_eq!(host.generation(&id).await, new);
    assert_eq!(host.task(&id).await.work.spent_micros, 6);
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_follow_up_stays_theirs_even_after_the_worker_answers() {
    let host = Host::new().await;
    let id = submit(&host, "forecast");
    let at = triggered::published(TASKS, &id);
    draft(&host, &id, "initial", "First draft").await;
    let original = host.generation(&id).await;
    host.act(
        &at,
        "continue_assignment",
        json!({
            "generation": original, "run": "initial", "instruction": "Use whole units"
        }),
    )
    .await;
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(retire(&host, &at, "forecast", "r1"), "kept");
    let input = draft(&host, &id, "corrected", "Corrected draft").await;
    assert!(input.contains("First draft") && input.contains("Use whole units"));
    let before = host.assignment_status(&id).await;
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(retire(&host, &at, "forecast", "r1"), "kept");
    let review = host.act(&at, "request_review", json!({
        "who": {"agent": {"id":"critic", "person": host.person}}, "question": "Check this independently"
    })).await;
    let child = made_by(review.value.as_ref().unwrap(), TASKS).unwrap();
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(host.assignment_status(&id).await, before);
    assert_eq!(before["finding"], "Corrected draft");
    check_original_review(&host, child).await;
    host.end().await;
}

async fn check_original_review(host: &Host, child: &str) {
    let mut input = String::new();
    let token = host.generation(child).await;
    let reviewer = host
        .worker(child, "critic")
        .await
        .take(Some(&token), Some("review"), &mut input)
        .await
        .unwrap();
    assert!(input.contains("Initial forecast") && !input.contains("Revised forecast"));
    assert!(!input.contains("Corrected draft") && !input.contains("Use whole units"));
    assert!(
        as_agent(
            host,
            "critic",
            &triggered::published(TASKS, child),
            "refresh_assignment",
            revision()
        )
        .is_err()
    );
    let outcome = reviewer
        .finish(Outcome::Answered("Reviewed".into()), 1, Duration::ZERO)
        .await;
    assert!(matches!(outcome, Outcome::Answered(_)), "{outcome:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeated_changes_carry_only_the_latest_draft_without_inventing_instructions() {
    let host = Host::new().await;
    let id = submit(&host, "repeated");
    let at = triggered::published(TASKS, &id);
    draft(&host, &id, "one", "First draft").await;
    assert_eq!(refresh(&host, &at), "updated");
    let second = draft(&host, &id, "two", "Second draft").await;
    assert!(second.contains("First draft") && !second.contains("Latest instruction"));
    let mut third = revision();
    third["previous_revision"] = json!("r2");
    third["revision"] = json!("r3");
    third["snapshot"] = json!(snapshot("Final estimate"));
    assert_eq!(
        as_agent(&host, "scout", &at, "refresh_assignment", third).unwrap(),
        "updated"
    );
    let input = draft(&host, &id, "three", "Third draft").await;
    assert!(
        input.contains("Final estimate") && input.contains("Second draft"),
        "{input}"
    );
    assert!(!input.contains("First draft") && !input.contains("Latest instruction"));
    assert!(as_agent(&host, "scout", &at, "refresh_assignment", revision()).is_err());
    assert_eq!(host.assignment_status(&id).await["finding"], "Third draft");
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn busy_is_only_for_an_untouched_assignment_that_can_still_deliver() {
    let host = Host::new().await;
    let id = submit(&host, "running");
    let at = triggered::published(TASKS, &id);
    let generation = host.generation(&id).await;
    let running = host
        .worker(&id, "scout")
        .await
        .take(Some(&generation), Some("active"), &mut String::new())
        .await
        .unwrap();
    assert!(as_agent(&host, "critic", &at, "refresh_assignment", revision()).is_err());
    assert!(
        as_agent(
            &host,
            "scout",
            &at,
            "retire_assignment",
            resolution("running", "r2")
        )
        .is_err()
    );
    assert_eq!(refresh(&host, &at), "busy");
    assert_eq!(retire(&host, &at, "running", "r1"), "busy");
    host.act(
        &at,
        "stop",
        json!({"why":"person", "words":"Do not continue"}),
    )
    .await;
    let stopped = host.assignment_status(&id).await;
    assert_eq!(stopped["state"], "stopped");
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(retire(&host, &at, "running", "r1"), "kept");
    let late = running
        .finish(
            Outcome::Answered(json!({"draft":"Late result"}).to_string()),
            1,
            Duration::ZERO,
        )
        .await;
    assert!(matches!(late, Outcome::Failed(_)), "{late:?}");
    assert_eq!(host.assignment_status(&id).await, stopped);

    for (key, action, args) in [
        ("limit", "set_budget", json!({"millis":0})),
        ("hold", "wait", json!({"what":"A reply"})),
        ("renamed", "retitle", json!({"title":"A different goal"})),
    ] {
        let id = submit(&host, key);
        let at = triggered::published(TASKS, &id);
        host.act(&at, action, args).await;
        let before = host.assignment_status(&id).await;
        assert_eq!(refresh(&host, &at), "waiting", "{key}");
        assert_eq!(retire(&host, &at, key, "r1"), "kept", "{key}");
        assert_eq!(host.assignment_status(&id).await, before);
    }
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_observation_cannot_take_over_or_reopen_work() {
    let host = Host::new().await;
    let tasks = format!("tl:{TASKS}");
    let manual = host
        .act(&tasks, "submit_assignment", submission(&host, "manual"))
        .await;
    let manual = made_by(manual.value.as_ref().unwrap(), TASKS).unwrap();
    assert!(
        as_agent(
            &host,
            "scout",
            &triggered::published(TASKS, manual),
            "refresh_assignment",
            revision()
        )
        .is_err()
    );
    let id = submit(&host, "automatic");
    let at = triggered::published(TASKS, &id);
    draft(&host, &id, "check", "One draft").await;
    let token = host.generation(&id).await;
    assert!(
        host.try_act(&at, "refresh_assignment", revision())
            .await
            .is_err()
    );
    assert!(as_agent(&host, "critic", &at, "refresh_assignment", revision()).is_err());
    let mut changed = revision();
    changed["anchor"] = json!("another");
    assert!(as_agent(&host, "scout", &at, "refresh_assignment", changed).is_err());
    for limit in [json!({"micros":3}), json!({"millis":2_000})] {
        host.act(&at, "set_budget", limit).await;
        assert_eq!(refresh(&host, &at), "waiting");
    }
    host.act(&at, "set_budget", json!({"micros":30,"millis":45_000}))
        .await;
    host.act(&at, "retitle", json!({"title":"My revised goal"}))
        .await;
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(host.task(&id).await.title, "My revised goal");
    host.act(&at, "retitle", json!({"title":"Check the forecast"}))
        .await;
    host.act(&at, "stop", json!({"why":"person","words":"Leave it here"}))
        .await;
    assert_eq!(refresh(&host, &at), "waiting");
    host.act(&at, "set_status", json!({"status":"cancelled"}))
        .await;
    assert_eq!(refresh(&host, &at), "closed");
    assert_eq!(host.generation(&id).await, token);
    assert_eq!(host.assignment_status(&id).await["revision"], "r1");

    let id = submit(&host, "question");
    let at = triggered::published(TASKS, &id);
    let token = host.generation(&id).await;
    let session = host
        .worker(&id, "scout")
        .await
        .take(Some(&token), Some("ask"), &mut String::new())
        .await
        .unwrap();
    assert_eq!(refresh(&host, &at), "busy");
    assert_eq!(retire(&host, &at, "question", "r1"), "busy");
    let outcome = session
        .finish(
            Outcome::Answered(json!({"question":"Which period?"}).to_string()),
            1,
            Duration::ZERO,
        )
        .await;
    assert!(matches!(outcome, Outcome::Answered(_)), "{outcome:?}");
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(
        host.assignment_status(&id).await["question"],
        "Which period?"
    );
    host.act(
        &at,
        "answer_assignment",
        json!({
            "generation":token, "run":"ask", "answer":"Next week"
        }),
    )
    .await;
    let next = host.generation(&id).await;
    assert_ne!(next, token);
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(retire(&host, &at, "question", "r1"), "kept");
    let input = draft(&host, &id, "answered", "Next week's forecast").await;
    assert!(input.contains("Next week"));
    let answered = host.assignment_status(&id).await;
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(retire(&host, &at, "question", "r1"), "kept");
    assert_eq!(host.assignment_status(&id).await, answered);
    host.act(&at, "check", json!({"done":true})).await;
    assert_eq!(refresh(&host, &at), "closed");
    assert_eq!(host.generation(&id).await, next);
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn completion_retires_one_untouched_revision_and_keeps_the_receipts() {
    let host = Host::new().await;
    let id = submit(&host, "forecast");
    let at = triggered::published(TASKS, &id);
    assert_eq!(retire(&host, &at, "forecast", "r1"), "busy");
    draft(&host, &id, "one", "First draft").await;
    assert_eq!(refresh(&host, &at), "updated");
    draft(&host, &id, "two", "Updated draft").await;
    let before = host.assignment_status(&id).await;
    let another = submit(&host, "another");
    let right = resolution("forecast", "r2");
    assert!(
        host.try_act(&at, "retire_assignment", right.clone())
            .await
            .is_err()
    );
    assert!(as_agent(&host, "critic", &at, "retire_assignment", right.clone()).is_err());
    for (field, wrong) in [
        ("anchor", "other"),
        ("revision", "r1"),
        ("submission", "another"),
    ] {
        let mut changed = right.clone();
        changed[field] = json!(wrong);
        assert!(as_agent(&host, "scout", &at, "retire_assignment", changed).is_err());
    }
    assert_eq!(host.assignment_status(&id).await, before);
    assert_eq!(retire(&host, &at, "forecast", "r2"), "retired");
    assert_eq!(retire(&host, &at, "forecast", "r2"), "closed");
    let mut expected = before;
    expected["state"] = json!("cancelled");
    assert_eq!(host.assignment_status(&id).await, expected);
    assert_eq!(host.assignment_status(&another).await["state"], "offered");
    assert_eq!(
        host.receipt("one").await.scalar("finding").as_text(),
        Some("First draft")
    );
    assert_eq!(
        host.receipt("two").await.scalar("finding").as_text(),
        Some("Updated draft")
    );
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn completion_can_withdraw_an_unanswered_question_without_answering_or_waking_it() {
    let host = Host::new().await;
    let id = submit(&host, "question");
    let at = triggered::published(TASKS, &id);
    let generation = host.generation(&id).await;
    let session = host
        .worker(&id, "scout")
        .await
        .take(Some(&generation), Some("ask"), &mut String::new())
        .await
        .unwrap();
    assert_eq!(retire(&host, &at, "question", "r1"), "busy");
    let outcome = session
        .finish(
            Outcome::Answered(r#"{"question":"Which date?"}"#.into()),
            1,
            Duration::ZERO,
        )
        .await;
    assert!(matches!(outcome, Outcome::Answered(_)), "{outcome:?}");
    let mut status = host.assignment_status(&id).await;
    assert_eq!(status["state"], "needs_answer");
    assert_eq!(retire(&host, &at, "question", "r1"), "retired");
    status["state"] = json!("cancelled");
    status["question"] = Value::Null;
    assert_eq!(host.assignment_status(&id).await, status);
    let answer = json!({"generation":generation, "run":"ask", "answer":"Friday"});
    assert!(
        host.try_act(&at, "answer_assignment", answer)
            .await
            .is_err()
    );
    let receipt = host.receipt("ask").await;
    assert_eq!(receipt.scalar("question").as_text(), Some("Which date?"));
    assert!(receipt.scalar("answer").as_text().is_none());
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn completion_cannot_cancel_a_persons_work_even_if_they_put_the_title_back() {
    let host = Host::new().await;
    let manual = host
        .act(
            &format!("tl:{TASKS}"),
            "submit_assignment",
            submission(&host, "manual"),
        )
        .await;
    let manual = made_by(manual.value.as_ref().unwrap(), TASKS).unwrap();
    draft(&host, manual, "manual", "Requested by a person").await;
    assert!(
        as_agent(
            &host,
            "scout",
            &triggered::published(TASKS, manual),
            "retire_assignment",
            resolution("manual", "r1")
        )
        .is_err()
    );
    let id = submit(&host, "edited");
    let at = triggered::published(TASKS, &id);
    draft(&host, &id, "original", "Forecast").await;
    for title in ["My edits", "Check the forecast"] {
        host.act(&at, "retitle", json!({"title":title})).await;
        assert_eq!(refresh(&host, &at), "waiting");
        assert_eq!(retire(&host, &at, "edited", "r1"), "kept");
    }
    assert_eq!(host.assignment_status(&id).await["state"], "in_review");
    let id = submit(&host, "edited-through-scout");
    let at = triggered::published(TASKS, &id);
    draft(&host, &id, "scout-edit", "Forecast").await;
    for title in ["New title", "Check the forecast"] {
        as_agent(&host, "scout", &at, "retitle", json!({"title":title})).unwrap();
    }
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(retire(&host, &at, "edited-through-scout", "r1"), "kept");
    assert_eq!(host.assignment_status(&id).await["finding"], "Forecast");
    let id = submit(&host, "reviewed");
    let at = triggered::published(TASKS, &id);
    draft(&host, &id, "parent", "Forecast").await;
    let review = host.act(&at, "request_review", json!({
        "who": {"agent": {"id":"critic", "person": host.person}}, "question":"Check the forecast"
    })).await;
    let child = made_by(review.value.as_ref().unwrap(), TASKS).unwrap();
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(retire(&host, &at, "reviewed", "r1"), "kept");
    assert_eq!(host.assignment_status(child).await["state"], "offered");
    host.act(&triggered::published(TASKS, child), "outdent", json!({}))
        .await;
    assert_eq!(refresh(&host, &at), "waiting");
    assert_eq!(retire(&host, &at, "reviewed", "r1"), "kept");
    assert_eq!(host.assignment_status(child).await["state"], "offered");
    host.end().await;
}
