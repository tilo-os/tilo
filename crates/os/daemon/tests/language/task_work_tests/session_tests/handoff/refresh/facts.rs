//! A later observation can supply a fact without speaking for a person.

use collab_types::store::Value as Scalar;
use serde_json::{Value, json};

use super::{
    Host, TASKS, answer, as_agent, draft, refresh, revision, snapshot, submission, submit,
    triggered,
};

const QUESTION: &str = "How many readings did the sensor record?";

fn ask(host: &Host, at: &str, generation: &str, run: &str, worked_ms: i64) {
    as_agent(
        host,
        "scout",
        at,
        "take_assignment",
        json!({"generation":generation,"run":run}),
    )
    .unwrap();
    assert_eq!(
        as_agent(
            host,
            "scout",
            at,
            "finish_assignment",
            json!({
                "generation":generation, "run":run, "finding":QUESTION,
                "clarification":true, "missing_fact":true,
                "spent_micros":17, "worked_ms":worked_ms,
            })
        )
        .unwrap(),
        "needs_answer"
    );
}

fn correction(generation: &str, run: &str) -> Value {
    let mut args = revision();
    args["question_generation"] = json!(generation);
    args["question_run"] = json!(run);
    args["snapshot"] = json!(snapshot("The sensor recorded eleven readings."));
    args
}

fn revise(host: &Host, at: &str, args: &Value) -> Value {
    as_agent(host, "scout", at, "refresh_assignment", args.clone()).unwrap()
}

fn claim(status: &Value) -> Value {
    json!({
        "anchor": status["anchor"], "revision": status["revision"],
        "generation": status["generation"], "run": status["run"],
    })
}

fn selection(host: &Host, at: &str, args: Value) -> Value {
    as_agent(host, "scout", at, "assignment_for_review", args).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_original_assistant_can_read_the_current_selection_for_review() {
    let host = Host::new().await;
    let id = submit(&host, "calibration");
    let at = triggered::published(TASKS, &id);
    let generation = host.generation(&id).await;
    ask(&host, &at, &generation, "samples", 200);
    let waiting = host.assignment_status(&id).await;
    let original = claim(&waiting);
    assert_eq!(
        selection(&host, &at, original.clone()),
        snapshot("Initial forecast")
    );
    for field in ["anchor", "revision", "generation", "run"] {
        for value in ["", "different"] {
            let mut wrong = original.clone();
            wrong[field] = json!(value);
            assert_eq!(selection(&host, &at, wrong), "", "{field} = {value:?}");
        }
    }
    let read = "assignment_for_review";
    assert_eq!(
        as_agent(&host, "critic", &at, read, original.clone()).unwrap(),
        ""
    );
    assert_eq!(
        host.act(&at, read, original.clone()).await.value,
        Some(json!(""))
    );
    assert_eq!(host.assignment_status(&id).await, waiting);

    let change = correction(&generation, "samples");
    assert_eq!(revise(&host, &at, &change), "updated");
    assert_eq!(selection(&host, &at, original.clone()), "");
    draft(&host, &id, "revised", "Use eleven readings").await;
    let revised = host.assignment_status(&id).await;
    assert_eq!(revised["state"], "in_review");
    assert_eq!(selection(&host, &at, original), "");
    assert_eq!(selection(&host, &at, claim(&revised)), change["snapshot"]);
    assert_eq!(host.assignment_status(&id).await, revised);
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_exact_factual_question_yields_once_and_keeps_its_original_receipt() {
    let host = Host::new().await;
    let id = submit(&host, "sensors");
    let at = triggered::published(TASKS, &id);
    let generation = host.generation(&id).await;
    ask(&host, &at, &generation, "readings", 380);
    let before = host.assignment_status(&id).await;
    assert_eq!(before["question"], QUESTION);
    let original = host.receipt("readings").await;
    assert_eq!(original.scalar("question").as_text(), Some(QUESTION));
    assert_eq!(original.scalar("archived_revision").as_text(), Some("r1"));
    assert_eq!(
        original.scalar("archived_goal").as_text(),
        Some("Check the forecast")
    );
    assert_eq!(
        original.scalar("archived_snapshot").as_text(),
        Some(snapshot("Initial forecast").as_str())
    );
    let change = correction(&generation, "readings");
    assert_eq!(refresh(&host, &at), "needs_fact");
    for (field, value) in [
        ("question_run", "wrong"),
        ("question_generation", "wrong"),
        ("question_generation", ""),
        ("question_run", ""),
        ("snapshot", snapshot("Initial forecast").as_str()),
    ] {
        let mut wrong = change.clone();
        wrong[field] = json!(value);
        assert_eq!(revise(&host, &at, &wrong), "waiting", "{field}");
    }
    assert!(as_agent(&host, "critic", &at, "refresh_assignment", change.clone()).is_err());
    assert!(
        host.try_act(&at, "refresh_assignment", change.clone())
            .await
            .is_err()
    );
    assert_eq!(host.assignment_status(&id).await, before);

    assert_eq!(revise(&host, &at, &change), "updated");
    let next = host.generation(&id).await;
    assert_ne!(generation, next);
    assert_eq!(revise(&host, &at, &change), "busy");
    let stale = json!({"generation":generation, "run":"readings", "answer":"Nine"});
    assert!(host.try_act(&at, "answer_assignment", stale).await.is_err());
    assert_eq!(host.generation(&id).await, next);
    let input = draft(&host, &id, "corrected", "Eleven readings").await;
    assert!(input.contains("The sensor recorded eleven readings."));
    assert!(!input.contains(QUESTION) && !input.contains("Nine"));
    let status = host.assignment_status(&id).await;
    assert_eq!(status["state"], "in_review");
    assert_eq!(status["finding"], "Eleven readings");
    assert_eq!(status["worked_ms"], 2380);
    assert_eq!(status["limit_ms"], 45_000);
    assert_eq!(host.task(&id).await.work.spent_micros, 20);
    assert_eq!(revise(&host, &at, &change), "current");
    let mut third = change.clone();
    third["previous_revision"] = json!("r2");
    third["revision"] = json!("r3");
    third["snapshot"] = json!(snapshot("A later report"));
    assert_eq!(revise(&host, &at, &third), "waiting");
    assert_eq!(host.assignment_status(&id).await, status);
    let saved = host.receipt("readings").await;
    assert_eq!(saved.scalar("question").as_text(), Some(QUESTION));
    assert_eq!(saved.scalar("answer"), Scalar::Null);
    assert_eq!(saved.scalar("answered_by"), Scalar::Null);
    assert_eq!(
        saved.scalar("archived_snapshot"),
        original.scalar("archived_snapshot")
    );
    let repeated = as_agent(
        &host,
        "scout",
        &format!("tl:{TASKS}"),
        "submit_assignment",
        submission(&host, "sensors"),
    )
    .unwrap();
    assert_eq!(repeated["id"], id);
    assert!(super::made_by(&repeated, TASKS).is_none());
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_refresh_reply_does_not_displace_the_next_question_or_a_persons_answer() {
    let host = Host::new().await;
    let id = submit(&host, "repeat");
    let at = triggered::published(TASKS, &id);
    let generation = host.generation(&id).await;
    ask(&host, &at, &generation, "initial", 50);
    let change = correction(&generation, "initial");
    assert_eq!(revise(&host, &at, &change), "updated");
    let current = host.generation(&id).await;
    ask(&host, &at, &current, "second", 30);
    let waiting = host.assignment_status(&id).await;
    assert_eq!(revise(&host, &at, &change), "current");
    let mut next = change;
    next["previous_revision"] = json!("r2");
    next["revision"] = json!("r3");
    next["snapshot"] = json!(snapshot("A different sensor report"));
    assert_eq!(revise(&host, &at, &next), "waiting");
    assert!(
        host.try_act(
            &at,
            "answer_assignment",
            json!({
                "generation":generation,"run":"initial","answer":"Ten"
            })
        )
        .await
        .is_err()
    );
    assert_eq!(host.assignment_status(&id).await, waiting);
    host.act(
        &at,
        "answer_assignment",
        json!({
            "generation":current,"run":"second","answer":"Twelve"
        }),
    )
    .await;
    next["question_generation"] = json!(current);
    next["question_run"] = json!("second");
    assert_eq!(revise(&host, &at, &next), "waiting");
    let input = draft(&host, &id, "answered", "Twelve readings").await;
    let answered = host.assignment_status(&id).await;
    assert_eq!(selection(&host, &at, claim(&answered)), "");
    assert!(input.contains("Twelve") && !input.contains("Ten"));
    assert_eq!(revise(&host, &at, &next), "waiting");
    assert_eq!(
        host.receipt("second").await.scalar("answer").as_text(),
        Some("Twelve")
    );
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_source_cannot_make_a_decision_or_override_edits_and_limits() {
    let host = Host::new().await;
    let id = submit(&host, "decision");
    let at = triggered::published(TASKS, &id);
    let generation = host.generation(&id).await;
    answer(
        &host,
        &id,
        "decision",
        json!({"question":"Do you approve the additional fee?"}),
    )
    .await;
    let waiting = host.assignment_status(&id).await;
    assert_eq!(waiting["state"], "needs_answer");
    assert_eq!(selection(&host, &at, claim(&waiting)), "");
    assert_eq!(
        host.receipt("decision").await.scalar("archived_revision"),
        Scalar::Null
    );
    assert_eq!(
        revise(&host, &at, &correction(&generation, "decision")),
        "waiting"
    );
    assert_eq!(host.assignment_status(&id).await, waiting);

    for (name, elapsed) in [("edited", 30), ("reviewed", 30), ("spent", 45_000)] {
        let id = submit(&host, name);
        let at = triggered::published(TASKS, &id);
        let generation = host.generation(&id).await;
        ask(&host, &at, &generation, name, elapsed);
        let before = host.assignment_status(&id).await;
        if name == "edited" {
            for title in ["My forecast", "Check the forecast"] {
                host.act(&at, "retitle", json!({"title":title})).await;
                assert_eq!(selection(&host, &at, claim(&before)), "", "{title}");
            }
        } else if name == "reviewed" {
            assert_eq!(
                selection(&host, &at, claim(&before)),
                snapshot("Initial forecast")
            );
            host.act(
                &at,
                "request_review",
                json!({
                    "who":{"agent":{"id":"critic","person":host.person}},
                    "question":"Check the original evidence independently"
                }),
            )
            .await;
        }
        assert_eq!(selection(&host, &at, claim(&before)), "", "{name}");
        assert_eq!(
            revise(&host, &at, &correction(&generation, name)),
            "waiting"
        );
        assert_eq!(host.assignment_status(&id).await, before);
    }
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn marking_a_missing_fact_requires_a_self_started_private_question() {
    let host = Host::new().await;
    let manual = host
        .act(
            &format!("tl:{TASKS}"),
            "submit_assignment",
            submission(&host, "manual"),
        )
        .await;
    let manual = super::made_by(manual.value.as_ref().unwrap(), TASKS).unwrap();
    for (id, clarification) in [
        (manual.to_owned(), true),
        (submit(&host, "ordinary"), false),
    ] {
        let at = triggered::published(TASKS, &id);
        let generation = host.generation(&id).await;
        let input = as_agent(
            &host,
            "scout",
            &at,
            "take_assignment",
            json!({"generation":generation,"run":id}),
        )
        .unwrap();
        let input: Value = serde_json::from_str(input.as_str().unwrap()).unwrap();
        assert_eq!(input["personal"], true);
        let working = host.assignment_status(&id).await;
        assert_eq!(selection(&host, &at, claim(&working)), "");
        let finish = json!({"generation":generation,"run":id,"finding":QUESTION,
            "clarification":clarification,"missing_fact":true});
        assert!(as_agent(&host, "scout", &at, "finish_assignment", finish).is_err());
        assert_eq!(host.assignment_status(&id).await["state"], "working");
        assert_eq!(
            host.receipt(&id).await.scalar("archived_revision"),
            Scalar::Null
        );
    }
    host.end().await;
}
