use super::*;

pub(super) fn add_goals_and_members(company: &mut Value) {
    company["companyGoals"] =
        json!([{"title":"Calibrate Loom","humanOwner":INDEPENDENT,"sourceRefs":["src:file-001"]}]);
    for (title, refs) in [
        ("Ship Atlas", json!(["src:file-001", "src:profile"])),
        ("Update Atlas", json!(["src:profile", "src:file-001"])),
        ("Publish Atlas", json!(["[src:file-001]", "[src:profile]"])),
        ("Bind Atlas", json!(["[src:profile]", "[src:file-001]"])),
        ("Index Atlas", json!(["[src:file-001, src:profile]"])),
        ("Map Atlas", json!(["[src:profile, src:file-001]"])),
        ("Print Atlas", json!(["src:profile"])),
    ] {
        company["companyGoals"].as_array_mut().unwrap().push(json!({
            "title":title,"humanOwner":format!("{NAME}, {JOB}"),"sourceRefs":refs
        }));
        company["orgMembers"].as_array_mut().unwrap().push(json!({
            "name":format!("{title} Lead"), "role":JOB,"sourceRefs":refs
        }));
    }
    // A second, independently cited owner of the very same goal remains.
    company["companyGoals"].as_array_mut().unwrap().push(json!({
        "title":"Ship Atlas","humanOwner":INDEPENDENT,"sourceRefs":["src:file-001"]
    }));
    // Both orders cite the Profile. A copied file citation in the
    // explanation cannot independently support either ownership edge.
    for (group, side) in [
        ("[src:file-999, src:profile]", "East"),
        ("[src:profile, src:file-999]", "West"),
    ] {
        for (area, evidence) in [("Harbor", ""), ("Ridge", "See [src:file-001]")] {
            company["companyGoals"].as_array_mut().unwrap().push(json!({
                "title":"Ship Atlas","humanOwner":format!("{side} {area} {JOB}"),
                "sourceRefs":[group],"evidence":evidence
            }));
        }
    }
}

pub(super) async fn goals(host: &Host, mac: &Mac, owner: &Member) -> String {
    let graph = signed(
        host,
        mac,
        owner,
        knowledge::target(knowledge::GRAPH),
        json!({"entity":"Calibrate Loom","hops":1}),
    )
    .await;
    assert!(graph.to_string().contains(INDEPENDENT), "{graph}");
    let owner_edges = signed(
        host,
        mac,
        owner,
        knowledge::target(knowledge::GRAPH),
        json!({"entity":"Ship Atlas","hops":1}),
    )
    .await;
    assert!(
        owner_edges.to_string().contains(INDEPENDENT),
        "{owner_edges}"
    );
    let atlas = signed(
        host,
        mac,
        owner,
        knowledge::target(knowledge::RECALL),
        json!({"query":"Ship Atlas","includeSuperseded":true,"maxBytes":32768}),
    )
    .await;
    format!("{graph}{owner_edges}{atlas}")
}

#[test]
fn independent_edges_on_the_profile_person_survive_reseeding() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        manual_project(&host, &mac, &owner).await;
        review(&script);
        mac.ask(&host, &owner, context::SYNC, profile(true)).await;
        reviewed(&host).await;
        for (name, source) in [("Stencilkit", "doc:handbook"), ("Elm", "src:file-001")] {
            let claim = json!({"subject":NAME,"predicate":"uses_tool","objectEntity":name,"sourceRef":source});
            signed(
                &host,
                &mac,
                &owner,
                knowledge::target(knowledge::ASSERT_CLAIM),
                claim,
            )
            .await;
        }
        let work = facts(&owner)
            .await
            .facts
            .into_iter()
            .find(|f| f.text.contains(COMPANY))
            .unwrap();
        signed(
            &host,
            &mac,
            &owner,
            learned::target(learned::FORGET),
            json!({"fact":work.id}),
        )
        .await;
        let graph = || json!({"entity":NAME,"hops":1});
        let warm = signed(
            &host,
            &mac,
            &owner,
            knowledge::target(knowledge::GRAPH),
            graph(),
        )
        .await;
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        let cold = signed(
            &host,
            &mac,
            &owner,
            knowledge::target(knowledge::GRAPH),
            graph(),
        )
        .await;
        close(owner).await;
        for view in [warm, cold] {
            let text = view.to_string();
            let graph: knowledge::GraphResult = serde_json::from_value(view).unwrap();
            for name in ["Stencilkit", "Elm"] {
                let tool = graph
                    .nodes
                    .iter()
                    .find(|n| n.entity.canonical_name == name)
                    .unwrap_or_else(|| panic!("missing {name}: {text}"));
                assert!(
                    graph
                        .edges
                        .iter()
                        .any(|e| e.claim.predicate == knowledge::Predicate::UsesTool
                            && e.claim.subject_id == graph.center.id
                            && e.claim.object_entity_id.as_ref() == Some(&tool.entity.id))
                );
            }
            assert!(!text.contains(JOB) && !text.contains(COMPANY));
        }
    });
}

#[test]
fn older_flattened_graph_is_checked_against_the_sealed_typed_report() {
    use tilo_person_services::person_knowledge::DistillationProjection;

    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        with_reports(&script, false);
        mac.ask(&host, &owner, context::SYNC, profile(true)).await;
        reviewed(&host).await;
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        // Recreate just the old graph writer's input. The sealed report
        // and its attribution come from the real seven-call review above.
        let mut report = json!({"updatedAtMs":1,"orgMembers":[]});
        add_goals_and_members(&mut report);
        // The audit normalized bracketed references before ingestion.
        // Use the two canonical mixed rows with opposite first citations.
        report["companyGoals"].as_array_mut().unwrap().truncate(3);
        report["orgMembers"].as_array_mut().unwrap().truncate(2);
        let company = serde_json::from_value(report).unwrap();
        let services = PersonServices::of(host.daemon().workspaces());
        services
            .project_distillation_into_knowledge(
                &services.device_person(),
                Some(host.workspace()),
                &DistillationProjection {
                    company_blueprint: Some(&company),
                    ..Default::default()
                },
            )
            .unwrap();
        drop(services);
        let views = Box::pin(both(&host, &mac, owner, &script)).await;
        absent(&views, &[COMPANY, JOB]);
        for view in views {
            assert!(view.graph.contains("Calibrate Loom") && view.graph.contains(INDEPENDENT));
        }
    });
}
