use super::*;

pub(super) const FILE_ROLE: &str = "Loom Archivist";

fn plan_with_citations(script: &ScriptedProvider, empty_critique: bool) {
    outline(script);
    let mut plan = findings(COMPANY, true);
    plan["stakeholders"] = json!([
        {"name":"Jo","sourceRefs":["src:file-999"],"evidence":"Sample [src:file-001]",
            "provenance":"source-verified"},
        {"name":"Pip","roleOrOrg":"Printer","evidence":"See [src:file-001]","provenance":"inferred"}
    ]);
    script.then(Reply::text(&plan.to_string()).costing(1));
    let critique = if empty_critique {
        json!({})
    } else {
        plan["stakeholders"][1]["roleOrOrg"] = json!("Bookbinder");
        plan
    };
    script.then(Reply::text(&critique.to_string()).costing(1));
}

fn check_citations(rows: &Value, role: &str) {
    assert_eq!(rows[0]["name"], "Jo");
    assert_eq!(rows[0]["provenance"], "inferred", "{rows}");
    assert!(rows[0].get("sourceRefs").is_none_or(|r| r == &json!([])));
    assert_eq!(rows[1]["roleOrOrg"], role);
    assert_eq!(rows[1]["provenance"], "source-verified");
    assert_eq!(rows[1]["sourceRefs"], json!(["src:file-001"]));
}

fn ordinary_citations(empty_critique: bool) {
    host::run(move |host| async move {
        let (mac, owner, script) = setup(&host).await;
        plan_with_citations(&script, empty_critique);
        mac.ask(&host, &owner, context::SYNC, profile(true)).await;
        reviewed(&host, &mac, &owner).await;
        let calls = script.asked();
        assert_eq!(calls.len(), 7);
        let input = words(&calls[6].request, Role::User);
        let (_, stage) = input.split_once("=== STAGE 4 OUTPUT (AUDITED)").unwrap();
        let draft: Value = serde_json::from_str(stage.split_once('\n').unwrap().1).unwrap();
        check_citations(&draft["stakeholders"], "Printer");
        let reports = mac.ask(&host, &owner, context::OPEN_LOOPS, json!({})).await;
        let role = if empty_critique {
            "Printer"
        } else {
            "Bookbinder"
        };
        check_citations(&reports["executiveDossier"]["stakeholders"], role);
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        for (name, source) in [("Jo", "inferred:no-raw-source"), ("Pip", "src:file-001")] {
            let graph = signed(
                &host,
                &mac,
                &owner,
                knowledge::target(knowledge::GRAPH),
                json!({"entity":name,"hops":1}),
            )
            .await;
            assert_eq!(graph["center"]["sourceRef"], source, "{graph}");
        }
        assert_eq!(script.asked().len(), 7);
        close(owner).await;
    });
}

#[test]
fn an_empty_critique_cannot_reassign_a_rejected_plan_citation() {
    ordinary_citations(true);
}

#[test]
fn a_fresh_critique_checks_its_own_citations() {
    ordinary_citations(false);
}

#[test]
fn an_empty_critique_cannot_bypass_the_original_action_reference_check() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        outline(&script);
        let mut plan = findings(COMPANY, true);
        plan["callsToAction"] = json!([{"title":"Send the proofs","status":"open",
            "sourceRefs":["src:file-999"],"evidence":"Sample [src:file-001]"}]);
        script.then(Reply::text(&plan.to_string()).costing(1));
        script.then(Reply::text("{}").costing(1));
        mac.ask(&host, &owner, context::SYNC, profile(true)).await;
        failed_review(&host).await;
        assert!(facts(&owner).await.facts.is_empty());
        assert_eq!(script.asked().len(), 7);
        close(owner).await;
    });
}

#[test]
fn a_saved_review_cannot_fall_back_to_the_plan_on_an_empty_critique() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        limit(&host, &owner, 50_000_000).await;
        failed(&host, &mac, &owner, &script, vec![profile(true)]).await;
        let decision = approval(&offer(&host, &mac, &owner).await);
        plan_with_citations(&script, true);
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, decision.clone())
                .await,
            json!({"state":"consumed"})
        );
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, decision)
                .await["reason"],
            "alreadyAttempted"
        );
        assert!(facts(&owner).await.facts.is_empty());
        assert_eq!(script.asked().len(), 13);
        close(owner).await;
    });
}

pub(super) fn add_executive_rows(company: &mut Value, report: &mut Value) {
    let east = "[src:file-999, src:profile]";
    let west = "[src:profile, src:file-999]";
    let copied = "See [src:file-001]";
    report["stakeholders"] = json!([
        {"name":"Rowan Mill","roleOrOrg":FILE_ROLE,"sourceRefs":["src:file-001"]},
        {"name":"Pip Reed","roleOrOrg":"Colorist","evidence":copied},
    ]);
    for (group, side) in [(east, "East"), (west, "West")] {
        for (name, evidence) in [("Mica", ""), ("Opal", copied)] {
            report["stakeholders"].as_array_mut().unwrap().push(json!({
                "name":format!("{name} {side}"),"roleOrOrg":JOB,"sourceRefs":[group],
                "evidence":evidence
            }));
        }
    }
    report["ownershipDebate"] = json!([{
        "topic":"Exhibit","recommendedOwner":format!("Debate Lead {JOB}"),"sourceRefs":[east]
    }]);
    report["delegations"] = json!([{
        "deliverable":"Exhibit","owner":format!("Dispatch Lead {JOB}"),"sourceRefs":[west],"evidence":copied
    }]);
    let relation = |role: &str, group: &str| {
        json!({
            "subject":"Rowan Mill","subjectKind":"person","predicate":"role_is",
            "objectLiteral":format!("{role} {JOB}"),"sourceRefs":[group],"explanation":copied
        })
    };
    company["relations"] = json!([relation("Blueprint Lead", east)]);
    report["relations"]
        .as_array_mut()
        .unwrap()
        .push(relation("Dossier Lead", west));
}

pub(super) async fn stakeholders(host: &Host, mac: &Mac, owner: &Member) -> String {
    let graph = signed(
        host,
        mac,
        owner,
        knowledge::target(knowledge::GRAPH),
        json!({"entity":"Rowan Mill","hops":1}),
    )
    .await;
    let recall = signed(
        host, mac, owner, knowledge::target(knowledge::RECALL),
        json!({"query":"Mica East, Mica West, Opal East, Opal West, Rowan Mill","includeSuperseded":true,"maxBytes":32768}),
    ).await;
    format!("{graph}{}", recall["dossier"])
}

pub(super) fn independent_stakeholder(view: &Readback) {
    let report = &view.reports["executiveDossier"]["stakeholders"];
    for (index, role) in [(0, FILE_ROLE), (1, "Colorist")] {
        assert_eq!(report[index]["roleOrOrg"], role);
        assert_eq!(report[index]["sourceRefs"], json!(["src:file-001"]));
        assert_eq!(report[index]["provenance"], "source-verified");
        assert!(view.device.contains(role) && view.user.contains(role));
    }
    assert!(view.graph.contains(FILE_ROLE));
}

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
        reviewed(&host, &mac, &owner).await;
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
        reviewed(&host, &mac, &owner).await;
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
