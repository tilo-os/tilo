//! The local owner chooses whether the background analyzer may file suggestions.
//! These run through the registered person's provider and the same signed
//! session the analyzer opens for the current assistant.

use std::sync::atomic::Ordering;

use tilo_actions::remote::{InvocationReceipt, Pending, pending, person_events};
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_service::workspaces::fixtures::TestHost;

use super::*;

struct Here {
    _scratch: tempfile::TempDir,
    host: TestHost,
    workspace: WorkspaceId,
    owner: Caller,
    assistant: Caller,
    run: crate::agents::TurnRun,
    broker: Arc<TestProvider>,
    working: Arc<AtomicBool>,
    service: Arc<Initiative>,
}

impl Here {
    async fn open() -> Self {
        Self::with_receipts(|_| Pending::ready(())).await
    }

    async fn with_receipts(
        release: impl Fn(&InvokeRequest) -> Pending<()> + Send + Sync + 'static,
    ) -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let (host, workspace, _) = device_turn_tests::scout_on_a_device(scratch.path()).await;
        let ws = host.workspaces();
        let workspace = WorkspaceId::parse(&workspace).unwrap();
        let root = ws.device_cert().user_public_key;
        let owner = device_owner(ws, &workspace.to_string());
        let working = Arc::new(AtomicBool::new(false));
        let held = Arc::clone(&working);
        let broker = Arc::new(TestProvider::new().answering(move |_, request| {
            let output = ActionOutput {
                value: match request.target.address.action.as_str() {
                    "new_task" => Some(json!({
                        "made":[{"address":format!("tl:so.tilo.tasks:{}", request.invocation)}]
                    })),
                    "refresh_assignment" | "retire_assignment" if held.load(Ordering::Relaxed) => {
                        Some(json!("busy"))
                    }
                    "refresh_assignment" => Some(json!("updated")),
                    "retire_assignment" => Some(json!("retired")),
                    "submit_assignment" => Some(json!({
                        "app":"so.tilo.tasks","kind":"tl.so.tilo.tasks.Task","id":"root-tasks/item"
                    })),
                    _ => None,
                },
                ..Default::default()
            };
            let receipt = InvocationReceipt {
                invocation: request.invocation,
                status: ReceiptStatus::Completed { output },
            };
            release(request).map(move |()| Ok(receipt))
        }));
        let engine = ServerAgents::on_device(ws.clone(), broker.clone(), Arc::new(FixedKeys));
        let agent = assistant::assistant_of(ws, &workspace.to_string(), &root)
            .await
            .unwrap()
            .unwrap();
        let (assistant, run) = engine
            .context_session(workspace, &agent, root)
            .await
            .unwrap();
        let service = manual(ws, broker.clone());
        Self {
            _scratch: scratch,
            host,
            workspace,
            owner,
            assistant,
            run,
            broker,
            working,
            service,
        }
    }

    fn restart_service(&mut self) {
        self.service = manual(self.host.workspaces(), self.broker.clone());
    }

    async fn owner_call(
        &self,
        action: &str,
        args: Value,
    ) -> Result<InvocationReceipt, ActionCallError> {
        let device = self
            .host
            .workspaces()
            .providers()
            .get(pi::PROVIDER)
            .unwrap();
        device
            .answers
            .invoke(&self.owner, ask(pi::PROPOSALS, action, args))
            .await
            .unwrap()
    }

    async fn configure(&self, enabled: bool) {
        let result = self
            .owner_call(pi::SET_CONTEXT_SUGGESTIONS, json!({"enabled":enabled}))
            .await;
        let status: pi::Proposals = completed(result.unwrap());
        assert_eq!(status.context_suggestions, enabled);
    }

    async fn listed(&self) -> pi::Proposals {
        completed(self.owner_call(pi::LIST, json!({})).await.unwrap())
    }

    async fn connected_note(
        &self,
        text: &str,
    ) -> tilo_person_services::person_device_context::PendingDeviceDistillation {
        let services = tilo_person_services::PersonServices::of(self.host.workspaces());
        let person = self.owner.user_public_key().unwrap();
        let workspace = self.workspace.to_string();
        services
            .sync_device_context(
                (person, Some(&workspace)),
                serde_json::from_value(json!({
                    "deviceId":"mac-test", "deviceName":"Mac", "enabledSources":["notes"],
                    "sections":{"notes":[{"title":"Estimate","folder":"Work",
                        "modifiedIso":"2026-09-01T12:00:00Z","excerpt":text}]}
                }))
                .unwrap(),
            )
            .await
            .unwrap();
        services
            .person_pending_device_distillation(person, Some(&workspace))
            .await
            .unwrap()
    }

    async fn manual(&self) -> pi::Proposal {
        completed(
            self.service
                .invoking(self.workspace, &self.assistant, proposal())
                .await
                .unwrap(),
        )
    }

    async fn suggest(&self, title: &str) -> Result<pi::Proposal, ActionCallError> {
        self.service
            .propose_from_context(self.workspace, &self.assistant, observation(title))
            .await
    }

    async fn withdraw(&self, ids: &[String]) -> usize {
        self.service
            .resolve_context_proposals(self.workspace, &self.assistant, ids)
            .await
    }
}

fn completed<T: serde::de::DeserializeOwned>(receipt: InvocationReceipt) -> T {
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("expected a completed action: {:?}", receipt.status)
    };
    serde_json::from_value(output.value.unwrap()).unwrap()
}

fn observation(title: &str) -> pi::Propose {
    pi::Propose {
        title: title.to_owned(),
        kind: "review".into(),
        why: "New evidence".into(),
        event: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observations_survive_restart_but_never_inherit_standing_consent() {
    let mut here = Here::open().await;
    assert!(!here.listed().await.context_suggestions);
    let manual = here.manual().await;
    let accepted: pi::Proposal = completed(
        here.owner_call(pi::ACCEPT, json!({"proposal":manual.id, "always":true}))
            .await
            .unwrap(),
    );
    assert_eq!(accepted.state, pi::State::Accepted);
    assert!(
        here.listed()
            .await
            .kinds
            .iter()
            .any(|k| k.kind == "review" && k.always)
    );
    assert!(here.suggest("New information").await.is_err());
    assert_eq!(here.broker.take_asked().len(), 2);

    here.configure(true).await;
    here.restart_service();
    assert!(here.listed().await.context_suggestions);
    let suggested = here.suggest("New information").await.unwrap();
    assert!(suggested.from_context && suggested.event.is_none());
    assert_eq!(suggested.state, pi::State::Proposed);
    assert!(suggested.task.is_some());
    here.restart_service();
    assert_eq!(here.suggest("New information").await.unwrap(), suggested);
    let calls = here.broker.take_asked();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target.address.action, "new_task");
    assert!(!calls[0].argument.object_or_empty().contains_key("assignee"));

    let mut schedule = observation("Do this daily");
    schedule.event = Some(person_events::SetUp::default());
    assert!(
        here.service
            .propose_from_context(here.workspace, &here.assistant, schedule)
            .await
            .is_err()
    );
    let denied = here
        .owner_call(pi::ACCEPT, json!({"proposal":suggested.id,"always":true}))
        .await;
    assert!(matches!(denied, Err(ActionCallError::Refused { .. })));
    assert!(here.broker.asked().is_empty());
    let accepted: pi::Proposal = completed(
        here.owner_call(pi::ACCEPT, json!({"proposal":suggested.id}))
            .await
            .unwrap(),
    );
    assert_eq!(accepted.state, pi::State::Accepted);
    let calls = here.broker.take_asked();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target.address.action, "decide_proposal");
    assert_eq!(calls[0].argument.object_or_empty()["accept"], true);
    here.host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_current_assistant_can_withdraw_its_own_observations_with_permission() {
    let mut here = Here::open().await;
    here.configure(true).await;
    let manual = here.manual().await;
    assert!(here.suggest(&manual.title).await.is_err());
    let suggestion = here.suggest("Another request").await.unwrap();
    assert_eq!(here.broker.take_asked().len(), 2);
    let ids = [manual.id.clone(), suggestion.id];
    let root = here.host.workspaces().device_cert().user_public_key;
    let other = Caller::authenticated(root, *here.assistant.device_public_key().unwrap())
        .delegated_to("another")
        .in_workspace(here.workspace.to_string());
    assert!(
        here.service
            .propose_from_context(here.workspace, &other, observation("Other"))
            .await
            .is_err()
    );
    assert_eq!(
        here.service
            .resolve_context_proposals(here.workspace, &other, &ids)
            .await,
        0
    );
    assert_eq!(here.withdraw(&ids).await, 1);
    assert_eq!(here.withdraw(&ids).await, 0);
    assert_eq!(here.listed().await.proposals, [manual]);
    let calls = here.broker.take_asked();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target.address.action, "decide_proposal");
    assert_eq!(calls[0].argument.object_or_empty()["accept"], false);

    let pending = here.suggest("Still waiting").await.unwrap();
    let ids = [pending.id];
    here.configure(false).await;
    here.restart_service();
    assert!(!here.listed().await.context_suggestions);
    assert_eq!(here.withdraw(&ids).await, 0);
    assert!(here.suggest("Disabled").await.is_err());
    assert_eq!(here.broker.take_asked().len(), 1);
    here.configure(true).await;
    let workspace = here.workspace.to_string();
    record_grants(
        here.host.workspaces(),
        &workspace,
        &[tilo_action_policy::agent_answers::stop_grant(
            &workspace,
            "scout",
            &hex::encode(root),
        )],
    )
    .await;
    assert!(
        here.service
            .draft_seconds(&workspace, &root)
            .await
            .is_none()
    );
    assert_eq!(here.withdraw(&ids).await, 0);
    assert!(here.suggest("After the stop").await.is_err());
    here.configure(false).await;
    assert!(here.broker.asked().is_empty());
    here.host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delegated_device_or_an_ended_session_cannot_publish() {
    let here = Here::open().await;
    here.configure(true).await;
    let cert = here.host.workspaces().device_cert();
    let delegated = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .in_workspace(here.workspace.to_string())
        .delegated_to("scout")
        .named("Scout");
    assert!(
        here.service
            .propose_from_context(here.workspace, &delegated, observation("From device"))
            .await
            .is_err()
    );
    drop(here.run);
    assert!(
        here.service
            .propose_from_context(here.workspace, &here.assistant, observation("After stop"))
            .await
            .is_err()
    );
    assert!(here.broker.asked().is_empty());
    here.host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_verified_request_can_start_a_limited_private_draft_without_a_proposal() {
    use tilo_actions::remote::person_device_context::{OpenLoopItem, OpenLoopState};
    let mut here = Here::open().await;
    let input = here.connected_note("4 guests, 30 minutes each.").await;
    let mut item = observed(&here, &input, "4 guests, 30 minutes each.")
        .await
        .newly_opened
        .remove(0);
    let prepare = async |site: &Here, candidate: &OpenLoopItem| {
        site.service
            .start_context_draft(
                site.workspace,
                &site.assistant,
                &input,
                candidate,
                "schedule",
                None,
            )
            .await
    };
    here.configure(true).await;
    assert!(!prepare(&here, &item).await.unwrap());
    let configured: pi::Proposals = completed(
        here.owner_call(
            pi::SET_CONTEXT_SUGGESTIONS,
            json!({"enabled":true, "draftSeconds":45}),
        )
        .await
        .unwrap(),
    );
    assert_eq!(configured.draft_seconds, 45);
    here.restart_service();
    assert_eq!(here.listed().await.draft_seconds, 45);
    item.state = OpenLoopState::WaitingOnOther;
    assert!(!prepare(&here, &item).await.unwrap());
    item.state = OpenLoopState::Open;
    item.provenance = "inferred".to_owned();
    assert!(!prepare(&here, &item).await.unwrap());
    item.provenance = "source-verified".to_owned();
    assert!(here.broker.asked().is_empty());
    assert!(prepare(&here, &item).await.unwrap());
    let calls = here.broker.take_asked();
    let [call] = calls.as_slice() else {
        panic!("one draft")
    };
    assert_eq!(call.target.address.action, "submit_assignment");
    let args = call.argument.object_or_empty();
    assert_eq!(args["who"], json!(here.assistant.acting().member_id()));
    assert_eq!(args["submission"], call.invocation.to_string());
    assert_eq!(args["anchor"], item.id);
    assert_eq!(
        args["revision"],
        tilo_person_services::person_device_context::open_loops::evidence_hash(&item)
    );
    assert_eq!(args["seconds"], 45);
    assert_eq!(args["independent"], true);
    assert!(
        args["snapshot"]
            .as_str()
            .unwrap()
            .contains(&item.opened_evidence)
    );
    assert!(here.listed().await.proposals.is_empty());
    here.restart_service();
    assert!(!prepare(&here, &item).await.unwrap());
    assert!(here.broker.asked().is_empty());
    let changed = observed(&here, &input, "6 guests, 30 minutes each.").await;
    assert!(changed.newly_opened.is_empty());
    assert!(prepare(&here, &changed.follow_up[0]).await.unwrap());
    let refreshed = here.broker.take_asked();
    assert_eq!(refreshed.len(), 1);
    let call = &refreshed[0];
    assert_eq!(call.target.address.action, "refresh_assignment");
    assert!(call.target.address.resource.ends_with("root-tasks/item"));
    let update = call.argument.object_or_empty();
    assert_eq!(update["previous_revision"], args["revision"]);
    assert_ne!(update["revision"], args["revision"]);
    assert!(!update.contains_key("seconds"));
    assert!(!prepare(&here, &changed.follow_up[0]).await.unwrap());
    assert!(
        observed(&here, &input, "6 guests, 30 minutes each.")
            .await
            .follow_up
            .is_empty()
    );
    let _newer = here.connected_note("The meeting was cancelled.").await;
    assert!(prepare(&here, &item).await.is_err());
    assert!(here.broker.asked().is_empty());
    here.configure(false).await;
    assert_eq!(here.listed().await.draft_seconds, 0);
    here.host.shutdown().await;
}

async fn check_revised_task(
    here: &mut Here,
    corrected: &tilo_person_services::person_device_context::PendingDeviceDistillation,
    item_id: &str,
    previous_revision: &Value,
) {
    here.restart_service();
    let update = observed(here, corrected, "Six guests.").await;
    assert!(update.newly_opened.is_empty());
    assert_eq!(update.follow_up.len(), 1);
    let next = &update.follow_up[0];
    assert_eq!(next.id, item_id);
    let refresh = async || {
        here.service
            .start_context_draft(
                here.workspace,
                &here.assistant,
                corrected,
                next,
                "schedule",
                None,
            )
            .await
            .unwrap()
    };
    assert!(refresh().await);
    assert!(!refresh().await);
    let calls = here.broker.take_asked();
    assert_eq!(calls.len(), 1);
    let update = &calls[0];
    assert_eq!(update.target.address.action, "refresh_assignment");
    assert_eq!(
        update.target.address.resource,
        "tl:so.tilo.tasks:root-tasks/item"
    );
    let changed = update.argument.object_or_empty();
    assert_eq!(&changed["previous_revision"], previous_revision);
    assert_ne!(&changed["revision"], previous_revision);
    assert!(
        changed["snapshot"]
            .as_str()
            .unwrap()
            .contains("Six guests.")
    );
}

/// Tasks has accepted the work. A sync can still finish while the receipt
/// travels back to the analyzer. A person can also dismiss the commitment.
async fn sync_before_receipt(dismiss: bool) {
    use tilo_actions::remote::person_device_context::{OpenLoopState, ResolveLoopRequest};

    let (accepted, mut receipts) = tokio::sync::mpsc::unbounded_channel();
    let mut here = Here::with_receipts(move |request| {
        if request.target.address.action != "submit_assignment" {
            return Pending::ready(());
        }
        let (release, held) = pending();
        accepted.send(release).unwrap();
        held
    })
    .await;
    here.owner_call(
        pi::SET_CONTEXT_SUGGESTIONS,
        json!({"enabled":true, "draftSeconds":45}),
    )
    .await
    .unwrap();
    let services = tilo_person_services::PersonServices::of(here.host.workspaces());
    let person = *here.owner.user_public_key().unwrap();
    let first = here.connected_note("Four guests.").await;
    let item = observed(&here, &first, "Four guests.")
        .await
        .newly_opened
        .remove(0);
    let submit = here.service.start_context_draft(
        here.workspace,
        &here.assistant,
        &first,
        &item,
        "schedule",
        None,
    );
    let change = async {
        let receipt = receipts.recv().await.unwrap();
        let corrected = here.connected_note("Six guests.").await;
        assert!(!services.is_current_device_distillation(&person, &first));
        if dismiss {
            services
                .resolve_device_open_loop(
                    &person,
                    &ResolveLoopRequest {
                        loop_ref: item.id.clone(),
                        status: Some("dismissed".into()),
                        ..Default::default()
                    },
                    "person",
                )
                .await
                .unwrap();
        }
        receipt.complete(());
        corrected
    };
    let (result, corrected) = tilo_test_env::within("the sync and the Tasks receipt", async {
        tokio::join!(submit, change)
    })
    .await;
    drop(receipts);
    let calls = here.broker.take_asked();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target.address.action, "submit_assignment");
    let args = calls[0].argument.object_or_empty();
    let book = services.read_device_open_loops(&person);
    assert_eq!(book.items.len(), 1);
    assert_eq!(book.items[0].id, item.id);
    if dismiss {
        assert!(result.is_err());
        assert_eq!(book.items[0].state, OpenLoopState::Dismissed);
        assert!(book.items[0].linked_task.is_none());
    } else {
        assert!(result.unwrap());
        let link = book.items[0].linked_task.as_ref().unwrap();
        assert_eq!(link.task_id, "root-tasks/item");
        assert_eq!(link.evidence_hash, args["revision"]);
        check_revised_task(&mut here, &corrected, &item.id, &args["revision"]).await;
    }
    assert!(
        here.service
            .start_context_draft(
                here.workspace,
                &here.assistant,
                &first,
                &item,
                "schedule",
                None
            )
            .await
            .is_err()
    );
    assert!(here.broker.asked().is_empty());
    here.host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_during_submission_routes_the_correction_to_the_accepted_task() {
    Box::pin(sync_before_receipt(false)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_during_submission_cannot_override_a_dismissal() {
    Box::pin(sync_before_receipt(true)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_latest_correction_survives_restart_and_revocation_discards_it() {
    let mut here = Here::open().await;
    let workspace = here.workspace.to_string();
    let person = *here.owner.user_public_key().unwrap();
    let task = "root-tasks/item";
    let configure = async |h: &Here| {
        h.owner_call(
            pi::SET_CONTEXT_SUGGESTIONS,
            json!({"enabled":true, "draftSeconds":45}),
        )
        .await
        .unwrap();
    };
    configure(&here).await;
    let receive = async |h: &Here, note: &str| {
        let input = h.connected_note(note).await;
        let item = observed(h, &input, note).await.active.remove(0);
        assert!(
            h.service
                .start_context_draft(h.workspace, &h.assistant, &input, &item, "schedule", None)
                .await
                .unwrap()
        );
        let calls = h.broker.take_asked();
        assert_eq!(calls.len(), 1);
        calls[0].argument.object_or_empty()["revision"].clone()
    };
    let original = receive(&here, "Four guests.").await;
    here.working.store(true, Ordering::Relaxed);
    receive(&here, "Six guests.").await;
    let revised = receive(&here, "Eight guests.").await;
    here.restart_service();
    assert_eq!(here.service.deferred_tasks(&workspace, &person), [task]);
    here.working.store(false, Ordering::Relaxed);
    let resume = async |h: &Here| {
        h.service
            .resume_after_work(h.workspace, &h.assistant, task)
            .await
            .unwrap()
    };
    assert!(resume(&here).await);
    assert!(!resume(&here).await);
    let calls = here.broker.take_asked();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target.address.action, "refresh_assignment");
    let args = calls[0].argument.object_or_empty();
    assert_eq!(args["previous_revision"], original);
    assert_eq!(args["revision"], revised);
    assert!(args["snapshot"].as_str().unwrap().contains("Eight guests."));

    here.working.store(true, Ordering::Relaxed);
    receive(&here, "Ten guests.").await;
    assert_eq!(here.service.deferred_tasks(&workspace, &person), [task]);
    here.configure(false).await;
    configure(&here).await;
    here.restart_service();
    here.working.store(false, Ordering::Relaxed);
    assert!(!resume(&here).await);
    assert!(here.service.deferred_tasks(&workspace, &person).is_empty());
    assert!(here.broker.asked().is_empty());
    here.host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clearing_a_source_invalidates_a_completion_still_waiting_for_the_worker() {
    use tilo_actions::remote::person_device_context::{ClearDeviceContext, ContextSource};
    use tilo_person_services::person_device_context::DistilledResolution;

    let mut here = Here::open().await;
    let person = *here.owner.user_public_key().unwrap();
    let workspace = here.workspace.to_string();
    let services = tilo_person_services::PersonServices::of(here.host.workspaces());
    here.owner_call(
        pi::SET_CONTEXT_SUGGESTIONS,
        json!({"enabled":true,"draftSeconds":45}),
    )
    .await
    .unwrap();
    let input = here.connected_note("Book the room.").await;
    let item = observed(&here, &input, "Book the room.")
        .await
        .newly_opened
        .remove(0);
    assert!(
        here.service
            .start_context_draft(
                here.workspace,
                &here.assistant,
                &input,
                &item,
                "schedule",
                None
            )
            .await
            .unwrap()
    );
    here.working.store(true, Ordering::Relaxed);
    let done = here.connected_note("Room booked.").await;
    let resolved = services
        .reconcile_device_open_loops(
            &person,
            &done,
            Some(&workspace),
            &[],
            &[DistilledResolution {
                loop_id: item.id,
                evidence: "Room booked. [src:note-001]".into(),
            }],
        )
        .await
        .unwrap();
    assert_eq!(
        here.service
            .resolve_context_drafts(
                here.workspace,
                &here.assistant,
                &done,
                &resolved.newly_resolved
            )
            .await,
        0
    );
    assert_eq!(here.broker.take_asked().len(), 2);
    let task = "root-tasks/item";
    assert_eq!(here.service.deferred_tasks(&workspace, &person), [task]);
    services
        .clear_device_context(
            (&person, Some(&workspace)),
            ClearDeviceContext {
                device_id: None,
                source: Some(ContextSource::Notes),
            },
        )
        .await
        .unwrap();
    here.restart_service();
    here.working.store(false, Ordering::Relaxed);
    assert!(
        !here
            .service
            .resume_after_work(here.workspace, &here.assistant, task)
            .await
            .unwrap()
    );
    assert!(here.service.deferred_tasks(&workspace, &person).is_empty());
    assert!(here.broker.asked().is_empty());
    here.host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn verified_completion_withdraws_only_the_linked_revision_under_current_consent() {
    use tilo_person_services::person_device_context::DistilledResolution;

    let mut here = Here::open().await;
    let start = here.connected_note("Prepare the schedule.").await;
    let services = tilo_person_services::PersonServices::of(here.host.workspaces());
    let person = *here.owner.user_public_key().unwrap();
    let workspace = here.workspace.to_string();
    here.owner_call(
        pi::SET_CONTEXT_SUGGESTIONS,
        json!({"enabled":true, "draftSeconds":45}),
    )
    .await
    .unwrap();
    let mut submission = Value::Null;
    let mut revision = Value::Null;
    let mut id = String::new();
    for evidence in ["Four guests.", "Six guests."] {
        let seen = observed(&here, &start, evidence).await;
        let item = &seen.active[0];
        assert!(
            here.service
                .start_context_draft(
                    here.workspace,
                    &here.assistant,
                    &start,
                    item,
                    "schedule",
                    None
                )
                .await
                .unwrap()
        );
        let calls = here.broker.take_asked();
        assert_eq!(calls.len(), 1);
        let args = calls[0].argument.object_or_empty();
        if let Some(key) = args.get("submission") {
            submission = key.clone();
            id = item.id.clone();
        }
        revision = args["revision"].clone();
    }
    // A later observation has not reached Tasks yet. Only the last confirmed
    // revision and original submission key can identify the draft to withdraw.
    let pending = observed(&here, &start, "Eight guests.").await;
    assert_eq!(pending.follow_up.len(), 1);
    let finished = here.connected_note("I sent the schedule.").await;
    let resolution = [DistilledResolution {
        loop_id: id.clone(),
        evidence: "I sent the schedule. [src:note-001]".into(),
    }];
    let completed = services
        .reconcile_device_open_loops(&person, &finished, Some(&workspace), &[], &resolution)
        .await
        .unwrap();
    assert_eq!(completed.newly_resolved.len(), 1);
    here.restart_service();
    let withdraw =
        async |input: &tilo_person_services::person_device_context::PendingDeviceDistillation,
               items: &[tilo_actions::remote::person_device_context::OpenLoopItem]| {
            here.service
                .resolve_context_drafts(here.workspace, &here.assistant, input, items)
                .await
        };
    let mut stale = completed.newly_resolved.clone();
    stale[0].linked_task.as_mut().unwrap().task_id = "root-tasks/someone-else".into();
    assert_eq!(withdraw(&finished, &stale).await, 0);
    assert_eq!(withdraw(&start, &completed.newly_resolved).await, 0);
    assert_eq!(withdraw(&finished, &pending.follow_up).await, 0);
    assert!(here.broker.asked().is_empty());
    assert_eq!(withdraw(&finished, &completed.newly_resolved).await, 1);
    let calls = here.broker.take_asked();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target.address.action, "retire_assignment");
    assert_eq!(
        calls[0].target.address.resource,
        "tl:so.tilo.tasks:root-tasks/item"
    );
    let args = calls[0].argument.object_or_empty();
    assert_eq!(args.len(), 3);
    assert_eq!(args["submission"], submission);
    assert_eq!(args["anchor"], id);
    assert_eq!(args["revision"], revision);
    let replay = services
        .reconcile_device_open_loops(&person, &finished, Some(&workspace), &[], &resolution)
        .await
        .unwrap();
    assert_eq!(withdraw(&finished, &replay.newly_resolved).await, 0);
    here.configure(false).await;
    assert_eq!(withdraw(&finished, &completed.newly_resolved).await, 0);
    assert!(here.broker.asked().is_empty());
    here.host.shutdown().await;
}

async fn observed(
    here: &Here,
    input: &tilo_person_services::person_device_context::PendingDeviceDistillation,
    evidence: &str,
) -> tilo_person_services::person_device_context::ReconciledOpenLoops {
    use tilo_person_services::person_device_context::DistilledOpenLoop;
    let services = tilo_person_services::PersonServices::of(here.host.workspaces());
    let observation = DistilledOpenLoop {
        area: "Meetings".to_owned(),
        source: "Notes".to_owned(),
        title: "Meeting schedule".to_owned(),
        opened_evidence: evidence.to_owned(),
        suggested_action: "Prepare a schedule".to_owned(),
        source_refs: vec!["src:notes:1".to_owned()],
        provenance: "source-verified".to_owned(),
        ..DistilledOpenLoop::default()
    };
    services
        .reconcile_device_open_loops(
            here.owner.user_public_key().unwrap(),
            input,
            Some(&here.workspace.to_string()),
            &[observation],
            &[],
        )
        .await
        .unwrap()
}
