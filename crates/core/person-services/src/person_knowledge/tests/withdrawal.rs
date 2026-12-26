//! Ordinary, owner-initiated Mac scans. No recovery metadata or one-use review.
use super::*;
use tilo_actions::remote::person_device_context as context;

async fn context_action(
    host: &ServiceWorkspaceActions,
    wid: WorkspaceId,
    cert: &DeviceCert,
    who: &Caller,
    verb: &str,
    args: Value,
) -> Result<Value, ActionCallError> {
    let mut request = crate::fixtures::asking("", args);
    request.target = context::target(verb);
    let receipt = settled(host.device_page(wid, cert).invoke(who, request)).await?;
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("context {verb} did not complete");
    };
    Ok(output.value.unwrap())
}

pub(super) async fn owner_scan(
    services: &PersonServices,
    workspace: &str,
    cert: &DeviceCert,
    mut args: Value,
) -> Value {
    let owner = caller(cert).in_workspace(workspace);
    let invoke = async |verb: &str, body| {
        let mut request = crate::fixtures::asking("", body);
        request.target = context::target(verb);
        request.signed = Some(Box::new(
            tilo_server_protocol::invocation::sign_invocation_now(
                workspace,
                &request,
                cert,
                services.host_key(),
                tilo_clock::unix_now_ns(),
            )
            .unwrap(),
        ));
        services
            .device_context_invoke(
                Some(workspace.parse().unwrap()),
                &owner,
                crate::person_caller::CallerAuth::Device(Some(cert)),
                &request,
            )
            .await
            .unwrap()
    };
    let status = invoke(context::STATUS, json!({})).await;
    if let Some(revision) = status.get("scanRevision") {
        args["scanRevision"] = revision.clone();
    }
    invoke(context::SYNC, args).await
}

fn scan(device: &str, name: &str, excerpt: &str) -> Value {
    json!({
        "deviceId":device, "deviceName":"Studio", "platform":"macos",
        "enabledSources":["files"], "clearDisabled":true,
        "sections":{"files":[{
            "kind":"git-repo", "name":name, "readmeExcerpt":excerpt,
            "remoteUrl":"https://example.invalid/Spindle.git", "stack":["Larch"]
        }]}
    })
}

async fn start_review(
    services: &PersonServices,
    workspace: &str,
    cert: &DeviceCert,
    args: Value,
) -> crate::person_device_context::PendingDeviceDistillation {
    let host = crate::fixtures::host_dispatch(services);
    let wid = workspace.parse().unwrap();
    let owner = caller(cert).in_workspace(workspace);
    let person = &cert.user_public_key;
    let scope = Some(workspace);
    assert!(services.owns_private_workspace(person, workspace).await);
    let synced = owner_scan(services, workspace, cert, args).await;
    assert_eq!(synced["distillationPending"], true);
    context_action(&host, wid, cert, &owner, context::DISTILL, json!({}))
        .await
        .unwrap();
    let pending = services
        .person_pending_device_distillation(person, scope)
        .await
        .unwrap();
    let dispatch = pending.dispatch.as_ref().unwrap();
    assert!(dispatch.profile_review().is_some());
    let deadline = tilo_clock::now()
        .checked_add(tilo_test_env::hang_bound())
        .unwrap();
    assert!(dispatch.start(services, scope, deadline).await.unwrap());
    pending
}

// Use the worker's real dispatch and completion checks with a synthetic
// result. The public distill action only wakes the worker.
async fn review(
    services: &PersonServices,
    workspace: &str,
    cert: &DeviceCert,
    args: Value,
    summary: &str,
) -> crate::person_device_context::PendingDeviceDistillation {
    let pending = start_review(services, workspace, cert, args).await;
    let host = crate::fixtures::host_dispatch(services);
    let wid = workspace.parse().unwrap();
    let owner = caller(cert).in_workspace(workspace);
    let person = &cert.user_public_key;
    let dispatch = pending.dispatch.as_ref().unwrap();
    services
        .record_device_context_review(
            person,
            (&pending.device_id, &pending.record_hash),
            Some(dispatch),
            summary,
            0,
            tilo_clock::unix_now_ms_i64(),
        )
        .await
        .unwrap();
    let status = context_action(&host, wid, cert, &owner, context::STATUS, json!({}))
        .await
        .unwrap();
    assert!(status["lifeSummary"].as_str().unwrap().contains(summary));
    assert_eq!(status["distillationPending"], false);
    pending
}

#[tokio::test]
async fn ordinary_files_clear_retires_graph_and_private_recall_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let person = &cert.user_public_key;
    let server = test_host(dir.path(), &key, &cert).await;
    let services = PersonServices::of(server.workspaces());
    let (ws, wid, host) = hosted(&services).await;
    let owner = caller(&cert).in_workspace(&ws);
    let agent = caller(&cert)
        .in_workspace(&ws)
        .delegated_to("agent-1")
        .named("Assistant");
    let old = review(
        &services,
        &ws,
        &cert,
        scan("desk", "Bramble", "Indigo harness"),
        "Bramble review",
    )
    .await;
    let clear = json!({"deviceId":"desk","source":"files"});
    assert!(matches!(
        context_action(&host, wid, &cert, &agent, context::CLEAR, clear.clone()).await,
        Err(ActionCallError::UnknownAction)
    ));
    let observe = async |services: &PersonServices| {
        let host = crate::fixtures::host_dispatch(services);
        let read = |verb, args| invoke_as(&host, wid, &cert, &agent, verb, args);
        let graph = read(person_knowledge::GRAPH, json!({"entity":"Spindle"})).await;
        let recall: RecallResult = serde_json::from_value(
            read(
                person_knowledge::RECALL,
                json!({"query":"Bramble","includeSuperseded":true}),
            )
            .await
            .unwrap(),
        )
        .unwrap();
        let turn = services
            .recall_knowledge_for_turn(person, Some(&ws), "Bramble", 3072, 1)
            .await;
        let counts = read(person_knowledge::STATUS, json!({})).await.unwrap();
        (graph, recall, turn, counts)
    };
    let (graph, recall, turn, counts) = observe(&services).await;
    assert_eq!(graph.unwrap()["center"]["canonicalName"], "Bramble");
    assert!(recall.dossier.contains("Indigo harness"));
    assert!(turn.unwrap().contains("Indigo harness"));
    assert_eq!(counts["entitiesCount"], 2);
    assert_eq!(counts["activeClaimsCount"], 1);
    assert_eq!(counts["eventsCount"], 1);
    let search = async |host: &ServiceWorkspaceActions| {
        context_action(
            host,
            wid,
            &cert,
            &agent,
            context::SEARCH,
            json!({"query":"Bramble"}),
        )
        .await
        .unwrap()["totalMatches"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(search(&host).await, 1);
    let cleared = context_action(&host, wid, &cert, &owner, context::CLEAR, clear)
        .await
        .unwrap();
    assert_eq!(cleared["hasContext"], false);
    assert_eq!(cleared["lifeSummary"], "");
    assert_eq!(search(&host).await, 0);
    assert!(
        services
            .person_device_context_for_turn(person, Some(&ws))
            .is_none()
    );
    assert!(
        services
            .record_device_context_review(
                person,
                (&old.device_id, &old.record_hash),
                old.dispatch.as_ref(),
                "Late Bramble",
                0,
                tilo_clock::unix_now_ms_i64()
            )
            .await
            .is_err()
    );
    let warm = observe(&services).await;
    drop((host, services));
    server.shutdown().await;

    let server = test_host(dir.path(), &key, &cert).await;
    let services = PersonServices::of(server.workspaces());
    assert_eq!(search(&crate::fixtures::host_dispatch(&services)).await, 0);
    let cold = observe(&services).await;
    server.shutdown().await;
    for (graph, recall, turn, counts) in [warm, cold] {
        assert!(matches!(graph, Err(ActionCallError::Refused { .. })));
        assert!(
            recall.entities.is_empty() && recall.claims.is_empty() && recall.dossier.is_empty()
        );
        assert!(turn.is_none());
        assert_eq!(counts["entitiesCount"], 0);
        assert_eq!(counts["activeClaimsCount"], 0);
        assert_eq!(counts["eventsCount"], 0);
    }
}

#[tokio::test]
async fn a_second_ordinary_scan_reuses_a_file_reference_without_reviving_the_old_project() {
    use crate::person_learned;

    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let services = PersonServices::of(server.workspaces());
    let (ws, wid, host) = hosted(&services).await;
    let owner = caller(&cert).in_workspace(&ws);
    let agent = owner.clone().delegated_to("agent-1").named("Assistant");
    let fact = async |verb: &str, args| {
        let mut request = crate::fixtures::asking("", args);
        request.target = person_learned::target(verb);
        let receipt = settled(host.device_page(wid, &cert).invoke(&owner, request))
            .await
            .unwrap();
        let ReceiptStatus::Completed { output } = receipt.status else {
            panic!("learned action did not complete");
        };
        output.value.unwrap()
    };
    let kept = fact(
        person_learned::LEARN,
        json!({"text":"I collect atlases.","source":"My preferences"}),
    )
    .await;
    assert_eq!(kept["facts"][0]["text"], "I collect atlases.");
    let graph = async |name: &str| {
        invoke_as(
            &host,
            wid,
            &cert,
            &agent,
            person_knowledge::GRAPH,
            json!({"entity":name,"hops":2,"includeSuperseded":true}),
        )
        .await
    };
    let mut document = upsert_req(
        "Inventory",
        EntityKind::Document,
        KnowledgeSphere::General,
        &["Stockbook"],
    );
    document.source_ref = "doc:inventory".into();
    invoke_as(
        &host,
        wid,
        &cert,
        &owner,
        person_knowledge::UPSERT_ENTITY,
        serde_json::to_value(document).unwrap(),
    )
    .await
    .unwrap();
    let before = graph("Stockbook").await.unwrap();
    let mut first = scan("desk", "Bramble", "Indigo harness");
    first["sections"]["files"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "kind":"document","name":"Retired brief","readmeExcerpt":"Discuss Bramble"
        }));
    review(&services, &ws, &cert, first, "Bramble review").await;
    assert!(
        graph("Spindle")
            .await
            .unwrap()
            .to_string()
            .contains("Retired brief")
    );
    context_action(
        &host,
        wid,
        &cert,
        &owner,
        context::CLEAR,
        json!({"deviceId":"desk"}),
    )
    .await
    .unwrap();
    assert!(graph("Bramble").await.is_err());
    assert_eq!(graph("Stockbook").await.unwrap(), before);

    // Both imports use src:file-001 and the same remote alias. Only the
    // current snapshot can supply the canonical name and its neighbours.
    let mut next = scan("desk", "Foxglove", "Ochre journal");
    next["sections"]["files"][0]["stack"] = json!(["Boxwood"]);
    review(&services, &ws, &cert, next, "Foxglove review").await;
    let current = graph("Spindle").await.unwrap();
    assert_eq!(current["center"]["canonicalName"], "Foxglove");
    let turn = services
        .recall_knowledge_for_turn(&cert.user_public_key, Some(&ws), "Spindle", 3072, 1)
        .await
        .unwrap();
    for output in [current.to_string(), turn] {
        assert!(output.contains("Ochre journal") && output.contains("Boxwood"));
        for stale in ["Bramble", "Indigo harness", "Larch", "Retired brief"] {
            assert!(!output.contains(stale));
        }
    }
    assert!(graph("Bramble").await.is_err());
    assert_eq!(graph("Stockbook").await.unwrap(), before);
    assert_eq!(fact(person_learned::LIST, json!({})).await, kept);
    server.shutdown().await;
}

#[tokio::test]
async fn clearing_one_mac_keeps_a_later_reviewed_mac_in_its_own_graph() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let services = PersonServices::of(server.workspaces());
    let (ws, wid, host) = hosted(&services).await;
    let (other, _, _) = hosted(&services).await;
    let person = &cert.user_public_key;
    let owner = caller(&cert).in_workspace(&ws);
    review(
        &services,
        &ws,
        &cert,
        scan("desk", "Bramble", "Indigo harness"),
        "Bramble review",
    )
    .await;
    let mut later = scan("laptop", "Foxglove", "Ochre journal");
    later["sections"]["files"][0]["remoteUrl"] = json!("");
    review(&services, &ws, &cert, later, "Combined review").await;
    // Advancing the generation elsewhere must neither lose the laptop's
    // original workspace nor bind its files to the most recent uploader.
    review(
        &services,
        &other,
        &cert,
        json!({"deviceId":"studio","deviceName":"Studio","platform":"macos",
            "enabledSources":["profile"],"clearDisabled":true,
            "sections":{"profile":{"fullName":"Oriole Vale"}}}),
        "Studio review",
    )
    .await;
    let recall = async |workspace: &str, name: &str| {
        services
            .recall_knowledge_for_turn(person, Some(workspace), name, 3072, 1)
            .await
            .unwrap_or_default()
    };
    assert!(recall(&ws, "Foxglove").await.contains("Ochre journal"));
    let cleared = context_action(
        &host,
        wid,
        &cert,
        &owner,
        context::CLEAR,
        json!({"deviceId":"desk"}),
    )
    .await
    .unwrap();
    assert_eq!(cleared["lifeSummary"], "");
    assert!(cleared.get("retryId").is_none());
    let remaining = context_action(
        &host,
        wid,
        &cert,
        &owner,
        context::READ,
        json!({"section":"files"}),
    )
    .await
    .unwrap();
    assert_eq!(remaining["devices"], json!([]));
    assert!(
        services
            .person_pending_device_distillation(person, Some(&ws))
            .await
            .is_none()
    );
    assert!(recall(&ws, "Bramble").await.is_empty());
    assert!(recall(&other, "Foxglove").await.is_empty());
    assert!(recall(&other, "Oriole").await.contains("Oriole Vale"));
    let kept = recall(&ws, "Foxglove").await;
    assert!(
        kept.contains("Ochre journal") && kept.contains("Larch"),
        "{kept}"
    );
    assert!(!kept.contains("Bramble"));
    server.shutdown().await;
}

#[tokio::test]
async fn clearing_files_drops_a_file_alias_even_when_seeded_under_profile() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let services = PersonServices::of(server.workspaces());
    let (ws, wid, host) = hosted(&services).await;
    let owner = caller(&cert).in_workspace(&ws);
    let context = |verb, args| context_action(&host, wid, &cert, &owner, verb, args);
    let graph = |name: &str| {
        invoke_as(
            &host,
            wid,
            &cert,
            &owner,
            person_knowledge::GRAPH,
            json!({"entity":name}),
        )
    };

    // Both names map to the same entity within this single seed. The scan
    // has committed, but no worker has yet finished the mixed review.
    let mut mixed = scan("desk", "Bramble", "Indigo harness");
    mixed["enabledSources"] = json!(["files", "profile"]);
    mixed["sections"]["profile"] = json!({"fullName":"Spindle"});
    mixed["sections"]["files"][0]["stack"] = json!([]);
    context(context::SYNC, mixed).await.unwrap();
    let before = graph("Bramble").await.unwrap();
    assert_eq!(before["center"]["canonicalName"], "Spindle");
    assert_eq!(before["center"]["summary"], "Indigo harness");
    context(context::CLEAR, json!({"deviceId":"desk","source":"files"}))
        .await
        .unwrap();
    assert!(graph("Bramble").await.is_err());
    let remaining = graph("Spindle").await.unwrap();
    assert_eq!(remaining["center"]["canonicalName"], "Spindle");
    assert!(!remaining.to_string().contains("Indigo harness"));
    server.shutdown().await;
}

#[tokio::test]
async fn agent_summaries_need_current_observed_work_and_respect_an_owner_correction() {
    use crate::person_learned as learned;
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let person = &cert.user_public_key;
    let server = test_host(dir.path(), &key, &cert).await;
    let services = PersonServices::of(server.workspaces());
    let (ws, wid, host) = hosted(&services).await;
    let owner = caller(&cert).in_workspace(&ws);
    let agent = owner.clone().delegated_to("agent-1").named("Assistant");
    let profile = json!({"deviceId":"desk","deviceName":"Studio","platform":"macos",
        "enabledSources":["profile"],"clearDisabled":true,
        "sections":{"profile":{"fullName":"Clover Brindle","organization":"Foxglove Foundry",
            "jobTitle":"Cartographer"}}});
    let text = "You work at Foxglove Foundry as Cartographer.";
    let pending = start_review(&services, &ws, &cert, profile).await;
    let guard = services
        .device_distillation_write(person, &pending)
        .await
        .unwrap();
    assert!(
        services
            .profile_role_observation(&guard, "other", &pending, text)
            .is_none()
    );
    assert!(
        services
            .profile_role_observation(&guard, &ws, &pending, "You work at Clover.")
            .is_none()
    );
    let observation = services
        .profile_role_observation(&guard, &ws, &pending, text)
        .unwrap();
    assert_eq!(
        services
            .keep_observed_facts(person, &ws, "agent-1", &[observation])
            .unwrap(),
        1
    );
    drop(guard);
    let summary = format!("## Your work\n- {text} [src:profile]");
    services
        .record_device_context_review(
            person,
            (&pending.device_id, &pending.record_hash),
            pending.dispatch.as_ref(),
            &summary,
            1,
            tilo_clock::unix_now_ms_i64(),
        )
        .await
        .unwrap();
    let read = async |present: bool| {
        for (verb, args) in [
            (context::STATUS, json!({})),
            (context::READ, json!({"section":"summary"})),
        ] {
            let result = context_action(&host, wid, &cert, &agent, verb, args)
                .await
                .unwrap();
            assert!(result.to_string().contains("Studio"));
            for marker in ["Cartographer", "Foxglove Foundry"] {
                assert_eq!(
                    result.to_string().contains(marker),
                    present,
                    "{verb}: {result}"
                );
            }
        }
    };
    read(true).await;
    let fact = services
        .learned_about(&ws)
        .unwrap()
        .facts
        .iter()
        .next()
        .unwrap()
        .0
        .clone();
    let mut request =
        crate::fixtures::asking("", json!({"fact":fact.as_str(),"text":"I teach weaving."}));
    request.target = learned::target(learned::CORRECT);
    let receipt = settled(host.device_page(wid, &cert).invoke(&owner, request))
        .await
        .unwrap();
    assert!(matches!(receipt.status, ReceiptStatus::Completed { .. }));
    read(false).await;
    let raw = context_action(
        &host,
        wid,
        &cert,
        &owner,
        context::READ,
        json!({"section":"profile"}),
    )
    .await
    .unwrap();
    assert!(raw.to_string().contains("Cartographer"));
    server.shutdown().await;
}

#[tokio::test]
async fn an_unmarked_agent_fact_cannot_borrow_a_matching_device_or_erase_owner_records() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let person = &cert.user_public_key;
    let server = test_host(dir.path(), &key, &cert).await;
    let services = PersonServices::of(server.workspaces());
    let (ws, _, _) = hosted(&services).await;
    let text = "You work at Foxglove Foundry as Cartographer.";
    let id = services
        .keep_learned_fact(person, &ws, "agent-1", (text, "[src:profile]"))
        .unwrap();
    services
        .keep_learned_fact(person, &ws, "agent-1", ("You teach weaving.", "Handbook"))
        .unwrap();
    let pending = start_review(
        &services,
        &ws,
        &cert,
        json!({"deviceId":"desk","deviceName":"Studio",
        "enabledSources":["profile"],"clearDisabled":true,
        "sections":{"profile":{"fullName":"Clover Brindle","organization":"Foxglove Foundry",
            "jobTitle":"Cartographer"}}}),
    )
    .await;
    services
        .record_device_context_review(
            person,
            (&pending.device_id, &pending.record_hash),
            pending.dispatch.as_ref(),
            &format!("## Your work\n- {text} [src:profile]"),
            1,
            tilo_clock::unix_now_ms_i64(),
        )
        .await
        .unwrap();
    let kept = services.learned_about(&ws).unwrap();
    assert!(kept.facts.get(&id).is_none());
    assert!(
        kept.facts
            .iter()
            .any(|(_, f)| f.text == "You teach weaving.")
    );
    let (stored, _) = services.read_learned(&ws).unwrap().unwrap();
    assert_eq!(stored.facts.get(&id).unwrap().text, text);
    let graph = services
        .recall_knowledge_for_turn(person, Some(&ws), "Clover Brindle", 4096, 2)
        .await
        .unwrap();
    assert!(graph.contains("Clover Brindle"));
    assert!(!graph.contains("Cartographer") && !graph.contains("Foxglove Foundry"));
    assert!(
        !services
            .person_device_context_for_turn(person, Some(&ws))
            .unwrap_or_default()
            .0
            .contains(text)
    );
    server.shutdown().await;
}
