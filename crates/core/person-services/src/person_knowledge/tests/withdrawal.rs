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

// Use the worker's real dispatch and completion checks with a synthetic
// result. The public distill action only wakes the worker.
async fn review(
    services: &PersonServices,
    workspace: &str,
    cert: &DeviceCert,
    args: Value,
    summary: &str,
) -> crate::person_device_context::PendingDeviceDistillation {
    let host = crate::fixtures::host_dispatch(services);
    let wid = workspace.parse().unwrap();
    let owner = caller(cert).in_workspace(workspace);
    let person = &cert.user_public_key;
    let scope = Some(workspace);
    assert!(services.owns_private_workspace(person, workspace).await);
    let synced = context_action(&host, wid, cert, &owner, context::SYNC, args)
        .await
        .unwrap();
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
