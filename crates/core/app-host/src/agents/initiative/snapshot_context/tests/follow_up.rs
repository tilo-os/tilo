//! Owner requests through the actual initiative provider, with a synthetic
//! document store. Inspect its subscriptions and invocations separately.
use tilo_actions::params::{ActionParam, ParamType};
use tilo_actions::remote::{CataloguePage, CatalogueQuery, CatalogueRow};
use tilo_actions::{ActionAddress, ActionContract, ActionKind};

use super::*;
use crate::agents::initiative::catalogue;

fn review(route: &Value, operation: &str, observations: &Value) -> InvokeRequest {
    let input = json!({"operation":operation,"observations":observations,"route":route});
    ask(
        pi::PROPOSALS,
        pi::SNAPSHOT_CONTEXT,
        json!({"lookup":input.to_string()}),
    )
}

fn recent_history(owner: &Caller, person: String) -> Arc<History> {
    let now = tilo_clock::unix_now_ms_i64();
    let mut calls = history_calls(person);
    calls[0].by.id = Some("different-person".into());
    calls[0].retries = calls[1].id.clone();
    calls[0].ended_ms = Some(now.saturating_sub(1));
    calls[1].ended_ms = Some(now.saturating_sub(10));
    calls[2].ended_ms = Some(now.saturating_sub(90_000_000));
    let archive = History::new(owner, calls);
    archive.task("root-tasks/current", "*", "todo");
    archive.task("root-tasks/private", "another", "todo");
    archive.task("root-tasks/archived", "*", "done");
    archive
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recent_work_requires_no_window_and_never_uses_another_actor_or_synced_material() {
    let dir = tempfile::tempdir().unwrap();
    let (host, workspace, person) = scout_on_a_device(dir.path()).await;
    let ws = host.workspaces();
    let owner = device_owner(ws, &workspace);
    let (model, _) = snapshot_model(ws, &workspace).await;
    let archive = recent_history(&owner, person);
    let broker = Arc::new(TestProvider::new());
    broker.reading(archive.clone());
    let _service = manual(ws, broker.clone());
    let provider = ws.providers().get(pi::PROVIDER).unwrap();
    let device = &*provider.answers;
    let route = &answer(
        device,
        &owner,
        ask(pi::PROPOSALS, pi::SNAPSHOT_OPTIONS, json!({})),
    )
    .await
    .unwrap()["route"];
    PersonServices::of(ws)
        .sync_device_context(
            (&ws.device_cert().user_public_key, Some(&workspace)),
            scanned(),
        )
        .await
        .unwrap();
    let result = answer(device, &owner, review(route, "recent", &json!([])))
        .await
        .unwrap();
    let items = &result["observations"];
    assert_eq!(items.as_array().unwrap().len(), 2);
    assert_eq!(items[0]["reference"], "tl:so.tilo.tasks:root-tasks/current");
    assert_eq!(
        items[1]["reference"],
        format!("{WORKSPACE_INVOCATIONS_PROVIDER}/retry")
    );
    assert!(!result.to_string().contains("excluded"));
    assert_eq!(
        answer(device, &owner, review(route, "verify", items))
            .await
            .unwrap()["state"],
        "current"
    );
    assert!(
        answer(device, &owner, review(route, "recent", items))
            .await
            .is_err()
    );
    assert!(
        answer(device, &owner, review(route, "watch", &json!([items[1]])))
            .await
            .is_err()
    );
    assert_eq!(
        answer(device, &owner, review(route, "assignment", items))
            .await
            .unwrap()["state"],
        "unavailable"
    );
    let mut fake = items[0].clone();
    fake["reference"] = json!("tl:so.tilo.tasks:root-tasks/private");
    assert_eq!(
        answer(device, &owner, review(route, "watch", &json!([fake])))
            .await
            .unwrap()["state"],
        "changed"
    );
    assert!(archive.watch.lock().unwrap().is_none());
    let watching = answer(device, &owner, review(route, "watch", &json!([items[0]])));
    let changed = async {
        archive.subscribed.notified().await;
        let (at, wake) = archive.watch.lock().unwrap().take().unwrap();
        assert_eq!(at.record, "root-tasks/current");
        archive.task(&at.record, "*", "done");
        wake.wake();
    };
    let (result, ()) = tilo_test_env::within("a watched assignment changes", async {
        tokio::join!(watching, changed)
    })
    .await;
    assert_eq!(result.unwrap(), json!({"state":"changed"}));
    archive.denied.store(true, Ordering::Release);
    assert_eq!(
        answer(device, &owner, review(route, "verify", items))
            .await
            .unwrap()["state"],
        "changed"
    );
    assert_eq!(
        answer(device, &owner, review(route, "recent", &json!([])))
            .await
            .unwrap()["observations"],
        json!([])
    );
    assert!(model.asked().is_empty() && broker.asked().is_empty());
    host.shutdown().await;
}

const APP: &str = "example.plotter";
const KIND: &str = "tl.example.plotter.Layout";
const ID: &str = "root-plates/p1";
const RECORD: &str = "tl:example.plotter:root-plates/p1";

fn offers(query: &CatalogueQuery, blocked: bool) -> CataloguePage {
    let mut desc = catalogue::snapshot_rows().next().unwrap().action.unwrap();
    desc.contract = ActionContract::default();
    let app = query.provider.as_deref().unwrap();
    assert_eq!(query.app_id.as_deref(), Some(app));
    let target = query.target.as_ref().unwrap();
    match app {
        APP => {
            assert_eq!(target, &ActionAddress::new(RECORD, "read"));
            desc.resource_kind = KIND.into();
            desc.resource_label = "Untitled".into();
            desc.contract.kind = ActionKind::Read;
            desc.contract
                .tags
                .push(tilo_actions::DOCUMENT_READ_TAG.to_owned());
        }
        TASKS => {
            assert_eq!(
                target,
                &ActionAddress::new(format!("tl:{TASKS}"), "submit_assignment")
            );
            desc.resource_kind = "tl.so.tilo.tasks.Tasks".into();
            desc.contract.kind = ActionKind::Undoable;
            desc.params = [
                "who",
                "source",
                "revision",
                "anchor",
                "snapshot",
                "goal",
                "submission",
                "independent",
                "seconds",
            ]
            .into_iter()
            .map(|name| ActionParam::required(name, ParamType::Text, name))
            .collect();
        }
        _ => panic!("a lookup cannot enumerate providers"),
    }
    if blocked {
        desc.contract.availability = tilo_actions::Availability::not_allowed(None);
    }
    desc.address.clone_from(target);
    CataloguePage::from_rows(
        "one".into(),
        vec![CatalogueRow::for_action(app, app, desc)],
        query,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unfamiliar_record_uses_only_the_named_read_and_rechecks_its_grants() {
    let dir = tempfile::tempdir().unwrap();
    let (host, workspace, person) = scout_on_a_device(dir.path()).await;
    let ws = host.workspaces();
    let owner = device_owner(ws, &workspace);
    let (model, _) = snapshot_model(ws, &workspace).await;
    let archive = History::new(&owner, vec![]);
    let put = |detail: &str| {
        archive
            .store
            .lock()
            .unwrap()
            .put(
                KIND,
                ID,
                Resource {
                    readers: "*".into(),
                    fields: [("data".into(), Cell::One(detail.into()))].into(),
                    ..Resource::default()
                },
                &Stamp {
                    verb: "rotate".into(),
                    invoker: person.clone(),
                    invocation: detail.into(),
                    at: "2026-03-15T11:00:00Z".into(),
                    ..Stamp::default()
                },
            )
            .unwrap();
    };
    put("hidden-content-1");
    let blocked = Arc::new(AtomicBool::new(false));
    let policy = blocked.clone();
    let broker = Arc::new(
        TestProvider::new()
            .with_catalogue(move |_, query| Ok(offers(&query, policy.load(Ordering::Acquire)))),
    );
    broker.reading(archive.clone());
    let _service = manual(ws, broker.clone());
    let provider = ws.providers().get(pi::PROVIDER).unwrap();
    let device = &*provider.answers;
    let route = &answer(
        device,
        &owner,
        ask(pi::PROPOSALS, pi::SNAPSHOT_OPTIONS, json!({})),
    )
    .await
    .unwrap()["route"];
    let shown = answer(device, &owner, search(route, RECORD)).await.unwrap();
    let items = &shown["observations"];
    assert_eq!(items[0]["reference"], RECORD);
    assert!(items[0]["text"].as_str().unwrap().contains("rotate"));
    assert!(!items.to_string().contains("hidden-content"));
    let offer = answer(device, &owner, review(route, "assignment", items))
        .await
        .unwrap();
    assert_eq!(offer["state"], "current");
    assert!(!offer["agent"].as_str().unwrap().is_empty());
    put("hidden-content-2");
    assert_eq!(
        answer(device, &owner, review(route, "assignment", items))
            .await
            .unwrap(),
        json!({"state":"changed"})
    );
    let new = answer(device, &owner, search(route, RECORD)).await.unwrap();
    assert_ne!(items[0]["id"], new["observations"][0]["id"]);
    blocked.store(true, Ordering::Release);
    assert_eq!(
        answer(device, &owner, review(route, "assignment", &json!([])))
            .await
            .unwrap()["state"],
        "unavailable"
    );
    assert_eq!(
        answer(
            device,
            &owner,
            review(route, "verify", &new["observations"])
        )
        .await
        .unwrap()["state"],
        "changed"
    );
    assert_eq!(
        answer(device, &owner, search(route, RECORD)).await.unwrap()["observations"],
        json!([])
    );
    assert!(model.asked().is_empty() && broker.asked().is_empty());
    host.shutdown().await;
}
