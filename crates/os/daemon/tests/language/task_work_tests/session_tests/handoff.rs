//! An assignment as it travels through Tasks' published actions and the host's agent
//! session. The synthetic source is deliberately unrelated to any one connected service.
mod refresh;
mod settlement;

use std::time::Duration;

use serde_json::json;
use tilo_actions::remote::Caller;
use tilo_app_host::agents::task_work::{TaskWork, made_by};
use tilo_app_host::agents::{Outcome, triggered};
use tilo_workspace_service::agent_shortcuts::{TASK, TASKS};

use super::Host;

impl Host {
    async fn generation(&self, id: &str) -> String {
        self.workspaces
            .store_held(&self.workspace, TASK, id)
            .await
            .unwrap()
            .scalar("assignment_generation")
            .as_text()
            .expect("the assignment has a stable generation")
            .to_owned()
    }

    pub(super) async fn worker(&self, id: &str, name: &str) -> TaskWork {
        TaskWork {
            task: self.task(id).await,
            workspace: self.workspace.clone(),
            service: self.service(&self.broker(&[])),
            caller: Caller::authenticated(self.root, [7; 32])
                .in_workspace(self.workspace.clone())
                .delegated_to(name),
        }
    }

    async fn hand_off(&self) -> String {
        let id = self.new_task("Check the conclusion", json!({})).await;
        self.act(
            &triggered::published(TASKS, &id),
            "hand_off",
            json!({
                "who": {"agent": {"id": "scout", "person": self.person}},
                "source": "record-17", "revision": "v8",
                "anchor": "section-3", "snapshot": "Three observations support the claim."
            }),
        )
        .await;
        id
    }

    async fn receipt(&self, run: &str) -> collab_types::store::Indexed {
        self.workspaces
            .store_found(
                &self.workspace,
                collab_types::store::Query::of("tl.so.tilo.tasks.Attempt", 32),
            )
            .await
            .unwrap()
            .into_iter()
            .map(|(_, held)| held)
            .find(|row| row.scalar("run").as_text() == Some(run))
            .expect("the worker's receipt is kept in the workspace")
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn independent_reviews_keep_their_input_and_author() {
    let host = Host::new().await;
    let first = host.hand_off().await;
    let review = host
        .act(
            &triggered::published(TASKS, &first),
            "request_review",
            json!({
                "who": {"agent": {"id": "critic", "person": host.person}},
                "question": "Challenge this conclusion"
            }),
        )
        .await;
    let second = made_by(review.value.as_ref().unwrap(), TASKS).unwrap();
    assert_ne!(first, second);
    let (one, two) = (host.generation(&first).await, host.generation(second).await);
    assert_ne!(one, two);
    let mut left = String::new();
    let mut right = String::new();
    let a = host.worker(&first, "scout").await;
    let b = host.worker(second, "critic").await;
    let (a, b) = tokio::join!(
        a.take(Some(&one), Some("first-run"), &mut left),
        b.take(Some(&two), Some("second-run"), &mut right),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert!(a.independent() && b.independent());
    for evidence in ["record-17", "v8", "section-3", "Three observations"] {
        assert!(left.contains(evidence), "{left}");
        assert!(right.contains(evidence), "{right}");
    }
    assert_eq!(
        host.receipt("first-run").await.scalar("finding").as_text(),
        None
    );
    let (a, b) = tokio::join!(
        a.finish(
            Outcome::Answered("Supported".into()),
            17,
            Duration::from_secs(2)
        ),
        b.finish(
            Outcome::Answered("Insufficient evidence".into()),
            9,
            Duration::from_secs(3)
        ),
    );
    assert!(matches!(a, Outcome::Answered(_)), "{a:?}");
    assert!(matches!(b, Outcome::Answered(_)), "{b:?}");
    for (run, worker, answer) in [
        ("first-run", "scout", "Supported"),
        ("second-run", "critic", "Insufficient evidence"),
    ] {
        let kept = host.receipt(run).await;
        assert_eq!(kept.scalar("finding").as_text(), Some(answer));
        assert!(kept.scalar("worker").as_text().unwrap().contains(worker));
    }
    let first_work = host.task(&first).await.work;
    let second_work = host.task(second).await.work;
    assert_eq!((first_work.spent_micros, second_work.spent_micros), (17, 9));
    assert!(first_work.folder.is_empty() && second_work.folder.is_empty());
    assert!(first_work.note.is_empty() && second_work.note.is_empty());
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicated_or_reassigned_work_cannot_settle_another_attempt() {
    let host = Host::new().await;
    let id = host.hand_off().await;
    let token = host.generation(&id).await;
    let mut request = String::new();
    assert!(
        host.worker(&id, "critic")
            .await
            .take(Some(&token), Some("wrong"), &mut request)
            .await
            .is_err()
    );
    assert!(request.is_empty());
    let assigned = host
        .worker(&id, "scout")
        .await
        .take(Some(&token), Some("run-1"), &mut request)
        .await
        .unwrap();
    assert!(
        host.worker(&id, "scout")
            .await
            .take(Some(&token), Some("run-1"), &mut request)
            .await
            .is_err()
    );
    assert_eq!(host.task(&id).await.work.sessions, 1);
    host.act(
        &triggered::published(TASKS, &id),
        "assign",
        json!({"who": {"agent": {"id": "critic", "person": host.person}}}),
    )
    .await;
    let new_token = host.generation(&id).await;
    assert_ne!(token, new_token);
    let next = host
        .worker(&id, "critic")
        .await
        .take(Some(&new_token), Some("run-2"), &mut request)
        .await
        .unwrap();
    let refused = assigned
        .finish(Outcome::Answered("stale".into()), 1, Duration::ZERO)
        .await;
    assert!(matches!(refused, Outcome::Failed(_)), "{refused:?}");
    let ended = next
        .finish(Outcome::Cancelled, 3, Duration::from_secs(1))
        .await;
    assert!(matches!(ended, Outcome::Cancelled), "{ended:?}");
    let stale = host.receipt("run-1").await;
    assert_eq!(stale.scalar("finding").as_text(), None);
    assert_eq!(stale.scalar("stopped").as_text(), Some("lost_worker"));
    assert_eq!(
        host.receipt("run-2").await.scalar("stopped").as_text(),
        Some("person")
    );
    assert_eq!(host.task(&id).await.work.spent_micros, 3);
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_submission_can_be_retried_but_not_retargeted() {
    let host = Host::new().await;
    let tasks = format!("tl:{TASKS}");
    let mut submission = json!({
        "submission":"a-fresh-intent",
        "source":"selection", "revision":"23", "anchor":"row-1", "snapshot":"Opening stock 8, sold 3.",
        "who":{"agent":{"id":"scout","person":host.person}}
    });
    let first = host
        .act(&tasks, "submit_assignment", submission.clone())
        .await;
    let id = made_by(first.value.as_ref().unwrap(), TASKS).unwrap();
    let generation = host.generation(id).await;
    let first_again = host
        .act(&tasks, "submit_assignment", submission.clone())
        .await;
    let replay = first_again.value.as_ref().unwrap();
    assert_eq!(replay["id"], id);
    assert_eq!(replay["app"], TASKS);
    assert!(
        made_by(replay, TASKS).is_none(),
        "a replay returns the task without making another"
    );
    assert_eq!(host.generation(id).await, generation);
    for (key, value) in [
        ("revision", json!("24")),
        ("independent", json!(false)),
        ("goal", json!("Change it")),
        ("who", json!({"agent":{"id":"critic","person":host.person}})),
        ("snapshot", json!("different selection")),
    ] {
        let mut changed = submission.clone();
        changed[key] = value;
        assert!(
            host.try_act(&tasks, "submit_assignment", changed)
                .await
                .is_err(),
            "{key}"
        );
    }
    submission["submission"] = json!("second-intent");
    let second = host.act(&tasks, "submit_assignment", submission).await;
    assert_ne!(made_by(second.value.as_ref().unwrap(), TASKS), Some(id));
    assert_eq!(
        host.workspaces
            .store_found(&host.workspace, collab_types::store::Query::of(TASK, 4))
            .await
            .unwrap()
            .len(),
        2
    );
    let mut request = String::new();
    let session = host
        .worker(id, "scout")
        .await
        .take(Some(&generation), Some("original"), &mut request)
        .await
        .unwrap();
    assert!(request.contains("Opening stock 8, sold 3.") && !request.contains("a-fresh-intent"));
    assert!(session.independent());
    assert!(matches!(
        session
            .finish(
                Outcome::Answered("Remaining: 5.".into()),
                2,
                Duration::from_millis(18)
            )
            .await,
        Outcome::Answered(_)
    ));
    let receipt = host.receipt("original").await;
    assert_eq!(
        receipt.scalar("spent_micros"),
        collab_types::store::Value::Int(2)
    );
    assert_eq!(
        receipt.scalar("worked_ms"),
        collab_types::store::Value::Int(18)
    );
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_human_stop_or_close_prevents_a_late_finding() {
    let host = Host::new().await;
    for (run, verb, arguments) in [
        (
            "stopped",
            "stop",
            json!({"why":"person","words":"Hold off"}),
        ),
        ("cancelled", "set_status", json!({"status":"cancelled"})),
    ] {
        let id = host.hand_off().await;
        let at = triggered::published(TASKS, &id);
        let generation = host.generation(&id).await;
        let session = host
            .worker(&id, "scout")
            .await
            .take(Some(&generation), Some(run), &mut String::new())
            .await
            .unwrap();
        host.act(&at, verb, arguments).await;
        assert!(host.try_act(&at, "session_began", json!({})).await.is_err());
        assert!(
            host.try_act(&at, "session_ended", json!({"spent_micros":-1}))
                .await
                .is_err()
        );
        let ended = session
            .finish(
                Outcome::Answered("Discard me".to_owned()),
                8,
                Duration::ZERO,
            )
            .await;
        assert!(matches!(ended, Outcome::Failed(_)), "{ended:?}");
        let receipt = host.receipt(run).await;
        assert_eq!(receipt.scalar("finding").as_text(), None);
        assert_eq!(receipt.scalar("stopped").as_text(), Some("person"));
    }
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_work_requires_a_named_recovery_and_keeps_the_budget_and_selection() {
    let host = Host::new().await;
    let id = host.new_task("Check the assumptions", json!({})).await;
    let at = triggered::published(TASKS, &id);
    host.act(&at, "set_budget", json!({"micros":120})).await;
    host.act(
        &at,
        "hand_off",
        json!({
            "who":{"agent":{"id":"scout","person":host.person}},
            "source":"example","revision":"3","snapshot":"The original version."
        }),
    )
    .await;
    let generation = host.generation(&id).await;
    let waiting = host.worker(&id, "scout").await;
    host.act(&at, "set_budget", json!({"micros":50})).await;
    let first = waiting
        .take(Some(&generation), Some("lost"), &mut String::new())
        .await
        .unwrap();
    assert_eq!(
        first.money_left(),
        Some(50),
        "the notification had the old budget"
    );
    let recover = json!({"generation":generation,"run":"lost","cause":"The device is gone"});
    let mut wrong = recover.clone();
    wrong["run"] = json!("unrelated");
    assert!(
        host.try_act(&at, "recover_assignment", wrong)
            .await
            .is_err()
    );
    host.act(&at, "recover_assignment", recover.clone()).await;
    assert!(
        host.try_act(&at, "recover_assignment", recover)
            .await
            .is_err()
    );
    let next = host.generation(&id).await;
    assert_ne!(next, generation);
    assert!(matches!(
        first
            .finish(Outcome::Answered("late".into()), 9, Duration::ZERO)
            .await,
        Outcome::Failed(_)
    ));
    let mut request = "old notes, never sent".to_owned();
    let replacement = host
        .worker(&id, "scout")
        .await
        .take(Some(&next), Some("retry"), &mut request)
        .await
        .unwrap();
    assert!(replacement.independent() && request.contains("The original version."));
    assert!(!request.contains("old notes"));
    assert_eq!(replacement.money_left(), Some(50));
    let result = replacement
        .finish(
            Outcome::Answered(String::new()),
            4,
            Duration::from_millis(3),
        )
        .await;
    assert!(matches!(result, Outcome::Failed(_)));
    assert_eq!(
        host.receipt("lost").await.scalar("stopped").as_text(),
        Some("lost_worker")
    );
    let retried = host.receipt("retry").await;
    assert_eq!(retried.scalar("finding").as_text(), None);
    assert_eq!(retried.scalar("stopped").as_text(), Some("failed"));
    assert!(host.task(&id).await.work.stopped);
    host.end().await;
}

impl Host {
    async fn assignment_status(&self, id: &str) -> serde_json::Value {
        let reply = self
            .act(
                &triggered::published(TASKS, id),
                "assignment_status",
                json!({}),
            )
            .await;
        serde_json::from_str(reply.value.as_ref().unwrap().as_str().unwrap()).unwrap()
    }
}

/// A client can close between submission and answer. A second client resolves
/// the decision by task, generation and run, even with two identical titles.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_resumes_only_the_specific_question_and_returns_the_pinned_result() {
    let host = Host::new().await;
    let left = host.hand_off().await;
    let right = host.hand_off().await;
    let offered = host.assignment_status(&left).await;
    assert_eq!(offered["state"], "offered");
    assert!(offered["finding"].is_null());
    for (id, run) in [(&left, "first-choice"), (&right, "second-choice")] {
        let generation = host.generation(id).await;
        let session = host
            .worker(id, "scout")
            .await
            .take(Some(&generation), Some(run), &mut String::new())
            .await
            .unwrap();
        assert_eq!(host.assignment_status(id).await["state"], "working");
        let ended = session
            .finish(
                Outcome::Answered("QUESTION\nWhich period should I use?".to_owned()),
                3,
                Duration::from_millis(45),
            )
            .await;
        assert!(
            matches!(&ended,Outcome::Answered(words) if words == "Which period should I use?"),
            "{ended:?}"
        );
        let state = host.assignment_status(id).await;
        assert_eq!(state["state"], "needs_answer");
        assert_eq!(state["run"], run);
        assert_eq!(state["question"], "Which period should I use?");
        assert!(state["finding"].is_null());
    }
    let at = triggered::published(TASKS, &left);
    let other = triggered::published(TASKS, &right);
    let answer = json!({"answer":"Use the last quarter","run":"first-choice","generation":offered["generation"]});
    assert!(
        host.try_act(&other, "answer_assignment", answer.clone())
            .await
            .is_err()
    );
    assert!(
        host.try_act(&at, "resume", json!({"cause":"unbound answer"}))
            .await
            .is_err()
    );
    host.act(&at, "answer_assignment", answer.clone()).await;
    assert!(
        host.try_act(&at, "answer_assignment", answer)
            .await
            .is_err()
    );
    assert_eq!(
        host.assignment_status(&right).await["state"],
        "needs_answer"
    );
    let next = host.generation(&left).await;
    assert_ne!(offered["generation"], next);
    let mut request = String::new();
    let session = host
        .worker(&left, "scout")
        .await
        .take(Some(&next), Some("decision"), &mut request)
        .await
        .unwrap();
    assert!(session.independent());
    for expected in [
        "Three observations",
        "Which period should I use?",
        "Use the last quarter",
    ] {
        assert!(request.contains(expected), "{request}");
    }
    assert!(matches!(
        session
            .finish(
                Outcome::Answered("Quarterly assessment".into()),
                2,
                Duration::from_millis(10)
            )
            .await,
        Outcome::Answered(_)
    ));
    let state = host.assignment_status(&left).await;
    assert_eq!(state["state"], "in_review");
    assert_eq!(state["source"], "record-17");
    assert_eq!(state["revision"], "v8");
    assert_eq!(state["anchor"], "section-3");
    assert_eq!(state["finding"], "Quarterly assessment");
    assert!(state["question"].is_null());
    assert_eq!(host.task(&left).await.work.spent_micros, 5);
    assert_eq!(host.task(&right).await.work.spent_micros, 3);
    let id = host.generation(&right).await;
    host.act(
        &other,
        "assign",
        json!({"who":{"agent":{"id":"critic","person":host.person}}}),
    )
    .await;
    assert!(
        host.try_act(
            &other,
            "answer_assignment",
            json!({"generation":id,"run":"second-choice","answer":"late"})
        )
        .await
        .is_err()
    );
    host.end().await;
}

/// A worker on the workspace can work with a note and files under normal
/// grants. Its reviewer only sees the selected version and their own brief.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn workspace_work_and_an_independent_second_opinion_use_different_scopes() {
    let host = Host::new().await;
    let first = host.new_task("Continue the work", json!({})).await;
    let at = triggered::published(TASKS, &first);
    host.act(
        &at,
        "hand_off",
        json!({"who":{"agent":{"id":"scout","person":host.person}},
        "source":"memo", "revision":"c", "snapshot":"A short excerpt.", "independent":false}),
    )
    .await;
    let generation = host.generation(&first).await;
    let mut request = String::new();
    let worker = host
        .worker(&first, "scout")
        .await
        .take(Some(&generation), Some("working"), &mut request)
        .await
        .unwrap();
    assert!(!worker.independent());
    assert!(request.contains("A short excerpt."));
    assert!(request.contains(&format!("`{TASKS}/{first}`")) && !request.contains(&at));
    let note = host.task(&first).await.work.note;
    let id = note.strip_prefix("tl:so.tilo.notes:").unwrap();
    assert!(request.contains(&format!("`so.tilo.notes/{id}`")) && !request.contains(&note));
    assert!(matches!(
        worker
            .finish(
                Outcome::Answered("Private working conclusion".into()),
                2,
                Duration::from_secs(1)
            )
            .await,
        Outcome::Answered(_)
    ));
    let reply = host.act(&at,"request_review",json!({
        "who":{"agent":{"id":"critic","person":host.person}},"question":"Check independently"
    })).await;
    let second = made_by(reply.value.as_ref().unwrap(), TASKS).unwrap();
    let token = host.generation(second).await;
    let reviewer = host
        .worker(second, "critic")
        .await
        .take(Some(&token), Some("reader"), &mut request)
        .await
        .unwrap();
    assert!(reviewer.independent());
    assert!(request.contains("A short excerpt.") && request.contains("Check independently"));
    assert!(
        !request.contains("so.tilo.notes")
            && !request.contains(id)
            && !request.contains(&first)
            && !request.contains("Private working conclusion")
    );
    assert!(matches!(
        reviewer
            .finish(
                Outcome::Answered("A second conclusion".into()),
                1,
                Duration::ZERO
            )
            .await,
        Outcome::Answered(_)
    ));
    host.end().await;
}

/// A late retry finds the same review by submission even after it moved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_offered_review_reserves_capacity_and_recent_results_are_references_only() {
    let host = Host::new().await;
    let id = host.hand_off().await;
    let parent = triggered::published(TASKS, &id);
    host.act(&parent, "set_pieces_at_once", json!({"pieces":1}))
        .await;
    let first = json!({"submission":"review-a", "who":{"agent":{"id":"critic","person":host.person}}, "question":"Review the evidence"});
    let second = json!({"submission":"review-b", "who":{"agent":{"id":"scout","person":host.person}}, "question":"Review the evidence"});
    let given = host.act(&parent, "request_review", first.clone()).await;
    let child = made_by(given.value.as_ref().unwrap(), TASKS).unwrap();
    assert!(
        host.try_act(&parent, "request_review", second.clone())
            .await
            .is_err(),
        "the outstanding assignment reserves the last slot before the worker starts"
    );
    let repeated = host.act(&parent, "request_review", first.clone()).await;
    assert_eq!(repeated.value.unwrap()["id"], child);
    let mut changed = first.clone();
    changed["question"] = json!("Unrelated question");
    assert!(
        host.try_act(&parent, "request_review", changed)
            .await
            .is_err()
    );
    let generation = host.generation(child).await;
    let taken = host
        .worker(child, "critic")
        .await
        .take(
            Some(&generation),
            Some("initial-review"),
            &mut String::new(),
        )
        .await
        .unwrap();
    assert!(matches!(
        taken
            .finish(
                Outcome::Answered("Private finding".into()),
                2,
                Duration::from_secs(1)
            )
            .await,
        Outcome::Answered(_)
    ));
    let tasks = format!("tl:{TASKS}");
    let recent = host
        .act(&tasks, "recent_assignments", json!({"results_only":true}))
        .await;
    let raw = recent.value.unwrap();
    let text = raw.as_str().unwrap();
    assert!(!text.contains("Private finding") && !text.contains("Three observations"));
    let rows: Vec<serde_json::Value> = serde_json::from_str(text).unwrap();
    let [only] = rows.as_slice() else {
        panic!("expected only the completed review: {rows:?}")
    };
    assert_eq!(only["task"], child);
    assert_eq!(only["review_of"], id);
    assert_eq!(only["revision"], "v8");
    let next = host.act(&parent, "request_review", second).await;
    assert_ne!(next.value.unwrap()["id"], child);
    let child_at = triggered::published(TASKS, child);
    host.act(&child_at, "outdent", json!({})).await;
    let repeated = host.act(&parent, "request_review", first).await;
    assert_eq!(repeated.value.unwrap()["id"], child);
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_a_reply_wait_after_the_worker_finished_offers_one_new_turn() {
    let host = Host::new().await;
    let id = host
        .new_task(
            "Schedule both readings",
            json!({"assignee":{"agent":{"id":"scout","person":host.person}}}),
        )
        .await;
    let at = triggered::published(TASKS, &id);
    let initial = host.generation(&id).await;
    let session = host
        .worker(&id, "scout")
        .await
        .take(Some(&initial), Some("first"), &mut String::new())
        .await
        .unwrap();
    host.act(&at, "wait", json!({"what":"approval","kind":"reply"}))
        .await;
    let outcome = session
        .finish(
            Outcome::Answered("Waiting for approval".into()),
            1,
            Duration::ZERO,
        )
        .await;
    assert!(matches!(outcome, Outcome::Answered(_)), "{outcome:?}");
    assert_ne!(
        host.receipt("first").await.scalar("finished"),
        collab_types::store::Value::Null
    );
    let task = || host.workspaces.store_held(&host.workspace, TASK, &id);
    let before = task().await.unwrap();
    assert_eq!(before.scalar("waiting_for").as_text(), Some("approval"));
    assert_eq!(host.generation(&id).await, initial);

    // Stop waiting sends the empty cause explicitly. No timer or automation ends this wait.
    host.act(&at, "resume", json!({"cause":""})).await;
    let after = task().await.unwrap();
    assert_eq!(after.scalar("waiting_for").as_text(), Some(""));
    assert_eq!(after.scalar("assignee"), before.scalar("assignee"));
    assert_eq!(
        after.scalar("resume_after_run"),
        collab_types::store::Value::Null
    );
    let next = host.generation(&id).await;
    assert_ne!(next, initial);
    assert!(
        host.try_act(&at, "resume", json!({"cause":""}))
            .await
            .is_err()
    );
    assert_eq!(host.generation(&id).await, next);
    host.end().await;
}

/// A new cause may be ready before the worker that created a wait has
/// reported its cost. It must see the remaining budget on the next run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_early_resume_waits_for_the_original_worker_to_settle() {
    let host = Host::new().await;
    let id = host
        .new_task(
            "Continue on reply",
            json!({"assignee":{"agent":{"id":"scout","person":host.person}}}),
        )
        .await;
    let task = triggered::published(TASKS, &id);
    host.act(&task, "set_budget", json!({"micros":25})).await;
    let generation = host.generation(&id).await;
    let first = host
        .worker(&id, "scout")
        .await
        .take(Some(&generation), Some("first-wait"), &mut String::new())
        .await
        .unwrap();
    host.act(&task, "wait", json!({"what":"permission"})).await;
    host.act(&task, "resume", json!({"cause":"the decision arrived"}))
        .await;
    assert_eq!(host.generation(&id).await, generation);
    assert!(matches!(
        first
            .finish(
                Outcome::Answered("I am waiting".into()),
                8,
                Duration::from_secs(1)
            )
            .await,
        Outcome::Answered(_)
    ));
    let next = host.generation(&id).await;
    assert_ne!(generation, next);
    assert_eq!(
        host.receipt("first-wait").await.scalar("finding").as_text(),
        None
    );
    let mut request = String::new();
    let second = host
        .worker(&id, "scout")
        .await
        .take(Some(&next), Some("continue"), &mut request)
        .await
        .unwrap();
    assert_eq!(second.money_left(), Some(17));
    assert!(request.contains("the decision arrived"), "{request}");
    assert!(matches!(
        second
            .finish(Outcome::Answered("Finished".into()), 2, Duration::ZERO)
            .await,
        Outcome::Answered(_)
    ));
    assert_eq!(host.task(&id).await.work.spent_micros, 10);
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_exhausted_limit_before_acceptance_leaves_a_recoverable_stop() {
    let host = Host::new().await;
    let id = host.hand_off().await;
    let at = triggered::published(TASKS, &id);
    let generation = host.generation(&id).await;
    host.act(&at, "set_budget", json!({"micros":0})).await;
    let refused = host
        .worker(&id, "scout")
        .await
        .take(Some(&generation), Some("too-late"), &mut String::new())
        .await;
    assert!(refused.is_err());
    let status = host.assignment_status(&id).await;
    assert_eq!(status["state"], "stopped");
    assert!(status["run"].is_null() && status["finding"].is_null());
    assert_eq!(host.task(&id).await.work.sessions, 0);
    host.act(&at, "set_budget", json!({"micros":100})).await;
    host.act(&at, "resume", json!({"cause":"allowed more time"}))
        .await;
    let next = host.generation(&id).await;
    assert_ne!(generation, next);
    let session = host
        .worker(&id, "scout")
        .await
        .take(Some(&next), Some("allowed"), &mut String::new())
        .await
        .unwrap();
    assert_eq!(session.money_left(), Some(100));
    assert!(matches!(
        session
            .finish(Outcome::Answered("Done".into()), 1, Duration::ZERO)
            .await,
        Outcome::Answered(_)
    ));
    host.end().await;
}
