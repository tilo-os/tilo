use super::*;

pub(super) fn add_goals_and_members(company: &mut Value) {
    company["companyGoals"] =
        json!([{"title":"Calibrate Loom","humanOwner":INDEPENDENT,"sourceRefs":["src:file-001"]}]);
    for (title, refs) in [
        ("Ship Atlas", json!(["src:file-001", "src:profile"])),
        ("Update Atlas", json!(["src:profile", "src:file-001"])),
        ("Publish Atlas", json!(["[src:file-001]", "[src:profile]"])),
        ("Bind Atlas", json!(["[src:profile]", "[src:file-001]"])),
        ("Print Atlas", json!(["src:profile"])),
    ] {
        company["companyGoals"].as_array_mut().unwrap().push(json!({
            "title":title,"humanOwner":format!("{NAME}, {JOB}"),"sourceRefs":refs
        }));
        company["orgMembers"].as_array_mut().unwrap().push(json!({
            "name":format!("{title} Lead"), "role":JOB,"sourceRefs":refs
        }));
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
    let atlas = signed(
        host,
        mac,
        owner,
        knowledge::target(knowledge::RECALL),
        json!({"query":"Ship Atlas","includeSuperseded":true,"maxBytes":32768}),
    )
    .await;
    format!("{graph}{atlas}")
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
