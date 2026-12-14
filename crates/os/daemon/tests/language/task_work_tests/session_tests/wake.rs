//! Task assignments and resumptions as the device's real package writes them. The harness
//! transfers whole documents, so it hands the trigger runner the notice for each transfer.
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tilo_actions::remote::{ActionCallError, Caller};
use tilo_app_host::agents::{Outcome, triggered};
use tilo_app_host::test_support::Started;
use tilo_app_host::triggers::{Runner, StartRun, store_events};
use tilo_automation::dispatch::DocumentEvent;
use tilo_workspace_service::agent_shortcuts::{self, TASK, TASKS};
use tilo_workspace_service::work::{NotTaken, Order, Where, keep_done, takes_turn};
use tilo_workspace_service::workspaces::ResourceWrite;
use tilo_workspace_service::workspaces::fixtures::ActsAs;

use super::Host;

struct Reader;

impl triggered::MayRead for Reader {
    fn may_read_resource(
        &self,
        _: &Caller,
        _: &str,
        _: (&str, &str, &str),
    ) -> Result<(), ActionCallError> {
        Ok(())
    }
}

/// Read the one firing triggered by this write, including when the notice arrives twice.
async fn offered(
    runner: &mut Runner,
    started: &Started,
    written: &ResourceWrite,
) -> (Where, DocumentEvent) {
    runner.pass(vec![written.clone()]).await;
    runner.pass(vec![written.clone()]).await;
    let mut calls = started.0.lock().unwrap();
    assert_eq!(calls.len(), 1, "{calls:?}");
    let event =
        serde_json::from_value(calls.remove(0).inputs[tilo_automation::EVENT_INPUT].clone())
            .expect("a task assignment");
    (Where::of(&event).expect("where work was requested"), event)
}

async fn armed_host() -> Host {
    let host = Host::new().await;
    let ws = &host.workspaces;
    let project = &host.workspace;
    ws.run_agents(Arc::new(ActsAs::Only(&["scout"])));
    let shortcut = agent_shortcuts::triggers("scout", &host.person, "Scout");
    ws.change_own_shortcuts(
        project,
        tilo_automation::ShortcutChange::Save(Box::new(shortcut)),
    )
    .await
    .unwrap();
    host
}

/// A background analysis has no chat message or human press. Its agent writes
/// the task itself, and the owner's saved shortcut must still wake that agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cold_runner_wakes_the_assistant_once_for_its_own_submission() {
    use tilo_actions::ActionAddress;
    use tilo_actions::remote::{ActionProvider, InvokeRequest, ReceiptStatus, RemoteActionTarget};
    use tilo_app_host::services::AGENT_SESSION_PREFIX;

    let host = armed_host().await;
    let ws = &host.workspaces;
    let assistant = Caller::handed_agent("scout", host.root, [7; 32], host.root)
        .in_workspace(&host.workspace)
        .on_roster(1, host.root)
        .in_engine_turn_here()
        .in_agent_session(format!("{AGENT_SESSION_PREFIX}context-draft"))
        .in_new_execution();
    let draft = "The revised estimate is 73 units.";
    let request = InvokeRequest::plain(
        RemoteActionTarget {
            provider: TASKS.to_owned(),
            address: ActionAddress::new(format!("tl:{TASKS}"), "submit_assignment"),
        },
        serde_json::from_value(json!({
            "submission": "review-draft-r4",
            "who": assistant.acting().member_id().unwrap(),
            "goal": "Check the estimate",
            "source": "draft",
            "revision": "r4",
            "snapshot": draft,
            "independent": true
        }))
        .unwrap(),
    );
    let service = host.service(&host.broker(&[]));
    let receipt = tokio::task::block_in_place(|| service.invoke(&assistant, request))
        .await
        .unwrap()
        .unwrap();
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("self-assignment failed: {:?}", receipt.status)
    };
    let id = super::made_by(output.value.as_ref().unwrap(), TASKS).unwrap();
    let task = ws.store_held(&host.workspace, TASK, id).await.unwrap();
    let token = task.scalar(agent_shortcuts::ASSIGNMENT);
    let generation = token.as_text().filter(|s| !s.is_empty()).unwrap();

    let started = Arc::new(Started::default());
    let runner = || {
        Runner::new(
            ws.clone(),
            Arc::clone(&started) as Arc<dyn StartRun>,
            Order::WORKSPACE,
        )
    };
    let mut cold = runner();
    cold.arm().await;
    cold.pass(Vec::new()).await;
    let calls = std::mem::take(&mut *started.0.lock().unwrap());
    let [wake] = calls.as_slice() else {
        panic!("expected exactly one task wake, got {}", calls.len())
    };
    assert_eq!(wake.shortcut, agent_shortcuts::shortcut_id("scout"));
    assert_eq!(wake.saver, host.person);
    let payload = &wake.inputs[tilo_automation::EVENT_INPUT];
    assert!(!payload.to_string().contains(draft));
    let event: DocumentEvent = serde_json::from_value(payload.clone()).unwrap();
    assert_eq!(event.actor.member_id(), assistant.acting().member_id());
    let place = Where::of(&event).unwrap();
    assert_eq!(place.item, id);
    assert_eq!(place.assignment_generation.as_deref(), Some(generation));
    drop(cold);

    let mut restarted = runner();
    restarted.arm().await;
    restarted.pass(Vec::new()).await;
    let notice = ResourceWrite {
        workspace: host.workspace.clone(),
        app: TASKS.to_owned(),
        record: task.doc,
        together: Arc::default(),
    };
    restarted.pass(vec![notice.clone()]).await;
    assert!(started.0.lock().unwrap().is_empty());
    let mut input = String::new();
    let session = host
        .worker(id, "scout")
        .await
        .take(
            place.assignment_generation.as_deref(),
            Some("review-r4"),
            &mut input,
        )
        .await
        .unwrap();
    assert!(session.independent());
    assert!(input.contains(draft) && input.contains("r4"));
    let outcome = session
        .finish(Outcome::Answered("Checked".into()), 1, Duration::ZERO)
        .await;
    assert!(matches!(outcome, Outcome::Answered(_)), "{outcome:?}");
    restarted.pass(vec![notice]).await;
    assert!(started.0.lock().unwrap().is_empty());
    host.end().await;
}

/// The person can hand off a task, close their computer and leave a later budget
/// adjustment in the same sync. No write notice survives a restart on the host.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cold_runner_recovers_the_original_assignment_after_later_edits() {
    let host = armed_host().await;
    let (ws, project) = (&host.workspaces, &host.workspace);
    let id = host.new_task("Check the estimate", json!({})).await;
    let fresh = ws.store_held(project, TASK, &id).await.unwrap();
    let initial = ws
        .resource_document(project, TASKS, &fresh.doc)
        .await
        .unwrap()
        .unwrap();
    let before_assignment = automerge::AutoCommit::load(&initial)
        .unwrap()
        .committed_heads();
    let at = triggered::published(TASKS, &id);
    host.act(
        &at,
        "hand_off",
        json!({
            "who": {"agent": {"id": "scout", "person": host.person}},
            "source": "example", "revision": "r4", "snapshot": "The sum is 73."
        }),
    )
    .await;
    let assigned = ws.store_held(project, TASK, &id).await.unwrap();
    let generation = assigned.scalar(agent_shortcuts::ASSIGNMENT);
    let before = ws
        .resource_document(project, TASKS, &assigned.doc)
        .await
        .unwrap()
        .unwrap();
    let original = store_events(
        (project, TASKS, &assigned.doc),
        &automerge::AutoCommit::load(&before).unwrap(),
        Some(&before_assignment),
    )
    .into_iter()
    .find(|entry| entry.event.record == id && entry.fields.contains(agent_shortcuts::ASSIGNMENT))
    .expect("the handoff action committed an assignment");
    let written = ws
        .store_wrote(project, &assigned.doc, original.change)
        .await;
    assert!(written.iter().any(|item| {
        item.id == id
            && item
                .holds
                .get(agent_shortcuts::ASSIGNMENT)
                .and_then(serde_json::Value::as_str)
                == generation.as_text()
    }));
    host.act(&at, "set_budget", json!({"micros": 101})).await;
    host.act(&at, "set_priority_high", json!({})).await;
    let after = ws
        .resource_document(project, TASKS, &assigned.doc)
        .await
        .unwrap()
        .unwrap();
    assert!(
        !automerge::AutoCommit::load(&after)
            .unwrap()
            .committed_heads()
            .contains(&original.change)
    );

    let started = Arc::new(Started::default());
    let runner = || {
        Runner::new(
            ws.clone(),
            Arc::clone(&started) as Arc<dyn StartRun>,
            Order::WORKSPACE,
        )
    };
    let mut cold = runner();
    cold.arm().await;
    cold.pass(Vec::new()).await;
    let calls = std::mem::take(&mut *started.0.lock().unwrap());
    assert_eq!(calls.len(), 1, "the assignment was made before startup");
    let event: DocumentEvent =
        serde_json::from_value(calls[0].inputs[tilo_automation::EVENT_INPUT].clone()).unwrap();
    let place = Where::of(&event).unwrap();
    assert_eq!(place.item, id);
    assert_eq!(place.assignment_generation.as_deref(), generation.as_text());
    assert_eq!(place.change, original.change.to_string());
    assert_eq!(event.actor.person_id(), Some(host.person.as_str()));
    assert_eq!(event.actor, original.event.actor);
    assert_eq!(event.did, original.event.did);
    assert!(
        !serde_json::to_string(&event)
            .unwrap()
            .contains("The sum is 73.")
    );
    assert!(event.after.as_ref().unwrap().get("handoff").is_none());
    assert_eq!(
        triggered::unreadable(ws, Some(&Reader), "scout", &host.person, &event, &place).await,
        None
    );
    let work = tilo_app_host::agents::task_work::Work::where_kept(
        ws,
        project,
        event.after.as_ref().and_then(|fields| fields.get("work")),
    )
    .await;
    assert_eq!(work.money_left(), Some(101));

    let written = ResourceWrite {
        workspace: project.clone(),
        app: TASKS.to_owned(),
        record: assigned.doc,
        together: Arc::default(),
    };
    cold.pass(vec![written.clone()]).await;
    drop(cold);
    let mut again = runner();
    again.arm().await;
    again.pass(Vec::new()).await;
    again.pass(vec![written]).await;
    assert!(
        started.0.lock().unwrap().is_empty(),
        "recovery must reuse the original invocation"
    );
    let work = host.worker(&id, "scout").await;
    let mut request = String::new();
    let taken = work
        .take(
            place.assignment_generation.as_deref(),
            Some("take-after-restart"),
            &mut request,
        )
        .await
        .unwrap();
    assert!(taken.independent());
    assert_eq!(taken.money_left(), Some(101));
    assert!(request.contains("The sum is 73."));
    assert!(matches!(
        taken
            .finish(Outcome::Answered("Correct".into()), 5, Duration::ZERO)
            .await,
        Outcome::Answered(_)
    ));
    assert_eq!(host.task(&id).await.work.money_left(), Some(96));
    host.end().await;
}

/// A scan cannot turn a stale assignment into a new one. In particular an accepted
/// attempt remains authoritative even when this server has never seen its firing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recovery_leaves_cancelled_waiting_stopped_and_receipted_work_alone() {
    let host = armed_host().await;
    for (verb, args) in [
        ("set_status", json!({"status": "cancelled"})),
        ("wait", json!({"what": "a decision"})),
        ("stop", json!({"why": "person", "words": "Leave it here"})),
        ("assign", json!({})),
        (
            "assign",
            json!({"who":{"agent":{"id":"critic","person":host.person}}}),
        ),
    ] {
        let id = host
            .new_task(
                "Do not run",
                json!({
                    "assignee": {"agent": {"id": "scout", "person": host.person}}
                }),
            )
            .await;
        host.act(&triggered::published(TASKS, &id), verb, args)
            .await;
    }
    let id = host
        .new_task(
            "Already handled",
            json!({
                "assignee": {"agent": {"id": "scout", "person": host.person}}
            }),
        )
        .await;
    let work = host.worker(&id, "scout").await;
    let token = host
        .workspaces
        .store_held(&host.workspace, TASK, &id)
        .await
        .unwrap()
        .scalar(agent_shortcuts::ASSIGNMENT);
    let mut request = String::new();
    let accepted = work
        .take(
            token.as_text(),
            Some("handled-on-another-device"),
            &mut request,
        )
        .await
        .unwrap();
    let ended = accepted
        .finish(Outcome::Answered("Finished".to_owned()), 1, Duration::ZERO)
        .await;
    assert!(matches!(ended, Outcome::Answered(_)), "{ended:?}");
    let started = Arc::new(Started::default());
    let mut runner = Runner::new(
        host.workspaces.clone(),
        Arc::clone(&started) as Arc<dyn StartRun>,
        Order::WORKSPACE,
    );
    runner.arm().await;
    runner.pass(Vec::new()).await;
    let calls = started.0.lock().unwrap().clone();
    assert!(calls.is_empty(), "{calls:?}");
    assert!(runner.waiting().is_empty());
    host.end().await;
}

/// Recovery uses the same grant and pause checks even if the person changes
/// their decision after the offer but before any device may start it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recovered_assignment_waits_for_both_device_and_shortcut_consent() {
    use tilo_workspace_service::workspaces::fixtures::setting_work;

    let host = armed_host().await;
    let (ws, project) = (&host.workspaces, &host.workspace);
    host.new_task(
        "Work only when allowed",
        json!({
            "assignee": {"agent": {"id": "scout", "person": host.person}}
        }),
    )
    .await;
    setting_work(ws, project, ws.device_cert(), false).await;
    let started = Arc::new(Started::default());
    let mut runner = Runner::new(
        ws.clone(),
        Arc::clone(&started) as Arc<dyn StartRun>,
        Order::WORKSPACE,
    );
    runner.arm().await;
    runner.pass(Vec::new()).await;
    assert!(started.0.lock().unwrap().is_empty());
    let wait = runner.waiting();
    assert_eq!(wait.len(), 1, "the device is excluded");
    let invocation = wait[0].invocation;
    let set_pause = |paused| {
        let mut shortcut = agent_shortcuts::triggers("scout", &host.person, "Scout");
        shortcut.paused = paused;
        ws.change_own_shortcuts(
            project,
            tilo_automation::ShortcutChange::Save(Box::new(shortcut)),
        )
    };
    set_pause(true).await.unwrap();
    setting_work(ws, project, ws.device_cert(), true).await;
    runner.arm().await;
    runner.pass(Vec::new()).await;
    assert!(
        started.0.lock().unwrap().is_empty(),
        "the shortcut is paused"
    );
    assert!(runner.waiting().is_empty());

    set_pause(false).await.unwrap();
    runner.arm().await;
    runner.pass(Vec::new()).await;
    runner.pass(Vec::new()).await;
    let calls = started.0.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].invocation, invocation,
        "the original assignment is still outstanding"
    );
    host.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_resumes_after_its_first_answer_and_a_restarted_runner() {
    let host = armed_host().await;
    let ws = &host.workspaces;
    let project = &host.workspace;
    let started = Arc::new(Started::default());
    let runner = || {
        Runner::new(
            ws.clone(),
            Arc::clone(&started) as Arc<dyn StartRun>,
            Order::WORKSPACE,
        )
    };
    let mut first = runner();
    first.arm().await;
    let id = host
        .new_task(
            "Check the new evidence",
            json!({"assignee": {"agent": {"id": "scout", "person": host.person}}}),
        )
        .await;
    let written = ResourceWrite {
        workspace: project.clone(),
        app: TASKS.to_owned(),
        record: ws.store_held(project, TASK, &id).await.unwrap().doc,
        together: Arc::default(),
    };
    let (assigned, event) = offered(&mut first, &started, &written).await;
    assert_eq!(assigned.item, id);
    assert!(assigned.assignment_generation.is_some());
    assert_eq!(
        triggered::unreadable(ws, Some(&Reader), "scout", &host.person, &event, &assigned).await,
        None
    );
    let turn = triggered::started_here(ws, "scout", &assigned);
    let claim = takes_turn(ws, project, &turn).await.expect("first session");
    let at = triggered::published(TASKS, &id);
    for (action, args) in [
        ("session_began", json!({})),
        ("wait", json!({"what": "the missing evidence"})),
        ("session_ended", json!({"spent_micros": 23})),
        ("set_budget", json!({"micros": 100})),
    ] {
        host.act(&at, action, args).await;
        first.pass(vec![written.clone()]).await;
        assert!(
            started.0.lock().unwrap().is_empty(),
            "{action} started work"
        );
    }
    keep_done(ws, project, &turn, json!({"answered":true}))
        .await
        .unwrap();
    drop(claim);
    drop(first);
    let mut again = runner();
    again.arm().await;
    host.act(&at, "resume", json!({"cause":"the evidence arrived"}))
        .await;
    let (resumed, wake) = offered(&mut again, &started, &written).await;
    assert_eq!(assigned.item, resumed.item);
    assert_ne!(
        assigned.assignment_generation,
        resumed.assignment_generation
    );
    assert!(
        triggered::unreadable(ws, Some(&Reader), "scout", &host.person, &event, &assigned)
            .await
            .is_some()
    );
    assert_eq!(
        triggered::unreadable(ws, Some(&Reader), "scout", &host.person, &wake, &resumed).await,
        None
    );
    let next = triggered::started_here(ws, "scout", &resumed);
    let claim = takes_turn(ws, project, &next)
        .await
        .expect("a fresh session");
    keep_done(ws, project, &next, json!({"answered":true}))
        .await
        .unwrap();
    drop(claim);
    for closed in [&turn, &next] {
        assert!(matches!(
            takes_turn(ws, project, closed).await,
            Err(NotTaken::Done(_))
        ));
    }
    host.act(&at, "assign", json!({})).await;
    assert!(
        triggered::unreadable(ws, Some(&Reader), "scout", &host.person, &wake, &resumed)
            .await
            .is_some()
    );
    host.end().await;
}

/// A single action can assign two tasks in the same record. The trigger must preserve
/// both assignments even when they have identical titles and arrive in one notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn assigning_two_tasks_together_offers_both_once() {
    let host = armed_host().await;
    let started = Arc::new(Started::default());
    let mut runner = Runner::new(
        host.workspaces.clone(),
        Arc::clone(&started) as Arc<dyn StartRun>,
        Order::WORKSPACE,
    );
    runner.arm().await;
    let a = host.new_task("Review", json!({})).await;
    let b = host.new_task("Review", json!({})).await;
    let id = |task: &str| json!({"app": TASKS, "kind": TASK, "id": task, "label": "Review"});
    let held = host
        .workspaces
        .store_held(&host.workspace, TASK, &a)
        .await
        .unwrap();
    let written = ResourceWrite {
        workspace: host.workspace.clone(),
        app: TASKS.to_owned(),
        record: held.doc,
        together: Arc::default(),
    };
    runner.pass(vec![written.clone()]).await;
    assert!(started.0.lock().unwrap().is_empty());
    host.act(
        &format!("tl:{TASKS}"),
        "assign_many",
        json!({
            "chosen":[id(&a),id(&b)],
            "who":{"agent":{"id":"scout","person":host.person}},
        }),
    )
    .await;
    runner.pass(vec![written.clone()]).await;
    let doc = host
        .workspaces
        .resource_document(&host.workspace, TASKS, &written.record)
        .await
        .unwrap()
        .unwrap();
    let changes = store_events(
        (&host.workspace, TASKS, &written.record),
        &automerge::AutoCommit::load(&doc).unwrap(),
        Some(&[]),
    );
    runner.pass(vec![written]).await;
    let fired = started.0.lock().unwrap().clone();
    assert_eq!(fired.len(), 2, "{fired:?}");
    assert_ne!(fired[0].invocation, fired[1].invocation);
    let places: Vec<Where> = fired
        .into_iter()
        .map(|firing| {
            let event = serde_json::from_value(firing.inputs[tilo_automation::EVENT_INPUT].clone())
                .unwrap();
            Where::of(&event).unwrap()
        })
        .collect();
    for place in &places {
        assert!(
            changes.iter().any(|entry| {
                entry.event.record == place.item
                    && entry.fields.contains(agent_shortcuts::ASSIGNMENT)
                    && entry.change.to_string() == place.change
            }),
            "the firing keeps the hash of its own assignment: {place:?}"
        );
    }
    assert_ne!(
        places[0].assignment_generation,
        places[1].assignment_generation
    );
    assert!(places.iter().any(|place| place.item == a));
    assert!(places.iter().any(|place| place.item == b));
    host.end().await;
}
