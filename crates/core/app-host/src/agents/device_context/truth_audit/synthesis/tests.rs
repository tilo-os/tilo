//! Fabricated cross-language contract. The two consecutive master blocks in
//! `mixed-master.txt` are the output of the working Swift seed, typed JSON decoder,
//! `buildMasteredGraph` and `formatEntityMasterForLLM` on this same fixture.
use super::*;
use crate::agents::device_context::build_distill_input;
use serde_json::json;
use sha2::{Digest, Sha256};
use tilo_actions::remote::person_device_context::{
    AppUsageItem, AppsData, ContactItem, FileProjectItem, MessageThreadItem, NoteItem, ProfileData,
    SortedGoalSeedItem, SortedPersonItem, SortedProjectItem, SourceConflictRecord,
};

const EXCERPT: &str = "Eden Vale advises Larch Works on Indigo Press. Only reviewer. Review prints Dec 27. Ticket Router is automated.\nChoir with Eden Lake — Grüße!\nQuoted from Lin: I prefer early meetings.";

fn mixed() -> DeviceContextSections {
    DeviceContextSections {
        profile: Some(ProfileData {
            full_name: "Jo Wren".into(),
            job_title: "Designer".into(),
            emails: vec!["jo@larch.example".into()],
            organization: "Larch Works".into(),
            ..Default::default()
        }),
        notes: Some(vec![
            NoteItem {
                title: "Studio".into(),
                folder: "Notes".into(),
                modified_iso: "2026-12-22".into(),
                excerpt: EXCERPT.into(),
                ..Default::default()
            },
            NoteItem {
                title: "Calendar".into(),
                folder: "Notes".into(),
                modified_iso: "2026-12-23".into(),
                excerpt: "Indigo Press print review Dec 29.".into(),
                ..Default::default()
            },
        ]),
        files: Some(vec![FileProjectItem {
            name: "Paperwheel".into(),
            kind: "git-repo".into(),
            modified_iso: "2026-12-22".into(),
            readme_excerpt: "Printing tools".into(),
            ..Default::default()
        }]),
        ..Default::default()
    }
}

#[test]
fn swift_prompt_and_both_masters_match_and_precede_the_audited_sort() {
    // SHA-256 of Data(CompanyMapPrompts.tier1KnowledgeGraphSystemPrompt.utf8).
    assert_eq!(
        hex::encode(Sha256::digest(TIER1_KNOWLEDGE_GRAPH_SYSTEM_PROMPT)),
        "0e85f7e0b232f82fcfe3df2a62ac2816aa5038118277d7e430621b33e594cddd"
    );
    let sections = mixed();
    let base = build_distill_input("Fixture", &sections);
    assert!(base.contains(EXCERPT));
    let mut audit = DeterministicAudit::analyze(&sections);
    // Same typed conflict supplied to Swift's GraphSeedTruthInputs.
    audit.conflicts.push(SourceConflictRecord {
        topic: "Print review".into(),
        claim_a: "Dec 27".into(),
        claim_b: "Dec 29".into(),
        source_ref_a: "src:note-001".into(),
        source_ref_b: "src:note-002".into(),
        note: "Verify date.".into(),
        ..Default::default()
    });
    let mut sort = Stage2SortSummaryRecord {
        sorted_people: vec![SortedPersonItem {
            name: "Eden Vale".into(),
            source_refs: vec!["src:mail-998".into()],
            evidence: "Review [src:note-001]".into(),
            ..Default::default()
        }],
        sorted_projects: vec![SortedProjectItem {
            name: "Paperwheel".into(),
            source_refs: vec!["src:file-001".into()],
            ..Default::default()
        }],
        sorted_goals: vec![SortedGoalSeedItem {
            title: "Check timing".into(),
            source_refs: vec!["src:file-002".into()],
            ..Default::default()
        }],
        ..Default::default()
    };
    audit.audit_stage2_sort(&mut sort);
    let pass = ProfileGraph::new(&sections, &sort, &audit);
    let graph = pass.input(&base);
    let reply = serde_json::from_str(include_str!("mixed.json")).unwrap();
    let plan = pass.planning_input(&base, reply).unwrap();
    let blocks = |input: &str| {
        let (master, sorted) = input
            .strip_prefix(&base)
            .unwrap()
            .split_once("\n\n=== STAGE 2 OUTPUT: AUDITED SORTED & LABELED UNIVERSE")
            .unwrap();
        (master.to_owned(), sorted.to_owned())
    };
    let (baseline, sort_input) = blocks(&graph);
    let (master, sort_plan) = blocks(&plan);
    assert_eq!(baseline + &master, include_str!("mixed-master.txt"));
    assert_eq!(sort_input, sort_plan);
    assert!(!sort_plan.contains("src:mail-998") && !sort_plan.contains("src:file-002"));
    let sorted: serde_json::Value =
        serde_json::from_str(sort_plan.split_once('\n').unwrap().1).unwrap();
    assert_eq!(
        sorted["sortedPeople"][0]["sourceRefs"],
        json!(["src:note-001"])
    );
    assert_eq!(sorted["sortedProjects"][0]["provenance"], "source-verified");
    assert_eq!(sorted["sortedGoals"][0]["provenance"], "inferred");
}

#[test]
fn current_sources_only_no_first_name_join_no_principal_replacement() {
    let mut sections = mixed();
    sections.contacts = Some(
        ["Eden Vale", "Eden Lake"]
            .map(|name| ContactItem {
                name: name.into(),
                nickname: "Eden".into(),
                phones: vec!["+1 (555) 010-1234".into()],
                emails: vec![
                    format!("{}@names.example", name.replace(' ', ".")),
                    "shared@relay.example".into(),
                ],
                ..Default::default()
            })
            .to_vec(),
    );
    let audit = DeterministicAudit::analyze(&sections);
    let base = build_distill_input("Fixture", &sections);
    let sort = Stage2SortSummaryRecord::default();
    let pass = ProfileGraph::new(&sections, &sort, &audit);
    let graph = pass.input(&base);
    assert!(!graph.contains("shared@relay.example"));
    let reply=serde_json::from_value(json!({
        "people":[
            {"canonicalName":"Eden Vale","sourceRefs":["src:contact-001"]},
            {"canonicalName":"Eden Lake","emails":["unverified@elsewhere.example"],"sourceRefs":["src:note-001"]},
            {"canonicalName":"Self Appointed","tier":"principal","sourceRefs":["src:note-001"]},
            {"canonicalName":"Ghost Sender","sourceRefs":["src:mail-001"]},
            {"canonicalName":"Robot Sender","emails":["support@elsewhere.example"],"sourceRefs":["src:note-001"]}
        ],
        "relations":[
            {"subject":"Eden","predicate":"manages","object":"Paperwheel","objectKind":"project","sourceRefs":["src:note-001"]},
            {"subject":"Eden Vale","predicate":"contributes_to","object":"Paperwheel","objectKind":"project","sourceRefs":["src:file-001"]},
            {"subject":"Eden Lake","predicate":"runs","object":"Paperwheel","objectKind":"project","sourceRefs":["src:mail-001"]},
            {"subject":"Eden Vale","predicate":"reports_to","object":"Eden Lake","objectKind":"person","epistemic":"subtext","evidence":"[src:note-001]"}
        ],
        "tensions":[{"title":"Unsupported","sourceRefs":["src:mail-001"]}]
    })).unwrap();
    let plan = pass.planning_input(&base, reply).unwrap();
    let tail = plan.strip_prefix(&base).unwrap();
    for item in [
        "Self Appointed",
        "Ghost Sender",
        "Robot Sender",
        "shared@relay",
        "unverified@",
        "Unsupported",
        "`manages`",
        "`runs`",
    ] {
        assert!(!tail.contains(item), "{item}");
    }
    assert!(tail.contains("**Jo Wren** <jo@larch.example> (principal"));
    assert!(tail.contains("**Eden Vale** <eden.vale@names.example>"));
    assert!(tail.contains("**Eden Lake** <eden.lake@names.example>"));
    assert!(tail.contains("Eden Vale `contributes_to` Paperwheel [src:file-001]"));
    assert!(tail.contains("Eden Vale `reports_to` Eden Lake [src:note-001] (subtext)"));
}

#[test]
fn employment_and_tool_links_need_more_than_notes_or_app_activity() {
    let mut sections = mixed();
    sections.apps = Some(AppsData {
        apps: vec![AppUsageItem {
            name: "Paperwheel".into(),
            minutes_30d: 30,
            ..Default::default()
        }],
        ..Default::default()
    });
    sections.contacts = Some(vec![ContactItem {
        name: "Eden Lake".into(),
        organization: "Larch Works".into(),
        job_title: "Editor".into(),
        ..Default::default()
    }]);
    let audit = DeterministicAudit::analyze(&sections);
    let base = build_distill_input("Fixture", &sections);
    let sort = Stage2SortSummaryRecord::default();
    let pass = ProfileGraph::new(&sections, &sort, &audit);
    pass.input(&base);
    let reply = serde_json::from_value(json!({
        "people":[
            {"canonicalName":"Eden Vale","role":"Reviewer","sphere":"founder","organization":"Unconfirmed Studio","summary":"See also [src:profile]","sourceRefs":["src:note-001","src:mail-998"]},
            {"canonicalName":"Eden Lake","role":"Editor","organization":"Larch Works","sourceRefs":["src:apps","src:note-001","src:contact-001"]}
        ],
        "relations":[
            {"subject":"Eden Vale","predicate":"cofounder_of","object":"Larch Works","sourceRefs":["src:note-001"]},
            {"subject":"Eden Vale","predicate":"Investor At","object":"Larch Works","sourceRefs":["src:note-001"],"evidence":"Unrelated [src:contact-001]"},
            {"subject":"Eden Vale","predicate":"Works At","object":"Larch Works","sourceRefs":["src:apps","src:note-001","src:mail-998"]},
            {"subject":"Larch Works","subjectKind":"organization","predicate":"uses_tool","object":"Paperwheel","objectKind":"project","sourceRefs":["src:apps"]},
            {"subject":"Eden Vale","predicate":"uses_tool","object":"Paperwheel","objectKind":"project","sourceRefs":["src:note-001","src:file-001"]}
        ]
    })).unwrap();
    let plan = pass.planning_input(&base, reply).unwrap();
    let master = plan.strip_prefix(&base).unwrap();
    assert!(!master.contains("Unconfirmed Studio"));
    assert!(!master.contains("Eden Vale `works_at`"));
    assert!(!master.contains("`cofounder_of`") && !master.contains("`investor_at`"));
    let refs = audit.relation_refs(&["src:note-001".into()], "Unrelated [src:profile]");
    assert!(
        !tilo_person_services::person_knowledge::synthesis::supports_relation(
            "CoFounder-Of",
            &refs
        )
    );
    assert!(!master.contains("Larch Works `uses_tool`"));
    assert!(master.contains("Editor @ Larch Works"));
    assert!(master.contains("Eden Lake `works_at` Larch Works [src:contact-001,src:apps]"));
    assert!(master.contains("Eden Vale `uses_tool` Paperwheel [src:file-001,src:note-001]"));
}

#[test]
fn a_model_alias_cannot_absorb_a_later_canonical_person() {
    let sections = mixed();
    let audit = DeterministicAudit::analyze(&sections);
    let base = build_distill_input("Fixture", &sections);
    let sort = Stage2SortSummaryRecord::default();
    let pass = ProfileGraph::new(&sections, &sort, &audit);
    pass.input(&base);
    let reply = serde_json::from_value(json!({
        "people":[
            {"canonicalName":"Eden Vale","aliases":["Eden Lake"],"sourceRefs":["src:note-001"]},
            {"canonicalName":"Eden Lake","sourceRefs":["src:note-001"]}
        ],
        "relations":[
            {"subject":"Eden Lake","predicate":"reports_to","object":"Eden Vale","objectKind":"person","sourceRefs":["src:note-001"]}
        ]
    })).unwrap();
    let plan = pass.planning_input(&base, reply).unwrap();
    assert!(plan.contains("Eden Lake `reports_to` Eden Vale [src:note-001]"));
}

#[test]
fn conflicting_dates_survive_an_empty_model_graph_and_stale_or_untyped_replies_stop() {
    let mut sections = mixed();
    for (n, date) in sections
        .notes
        .iter_mut()
        .flatten()
        .zip(["2026-12-27", "2026-12-29"])
    {
        n.excerpt = format!("Board meeting {date}");
    }
    let audit = DeterministicAudit::analyze(&sections);
    let base = build_distill_input("Fixture", &sections);
    let sort = Stage2SortSummaryRecord::default();
    let pass = || {
        let g = ProfileGraph::new(&sections, &sort, &audit);
        let _ = g.input(&base);
        g
    };
    let empty = || serde_json::from_str(r#"{"people":[]}"#).unwrap();
    let plan = pass().planning_input(&base, empty()).unwrap();
    let block = plan.strip_prefix(&base).unwrap();
    assert!(block.contains("[Competing Claim] **Board Meeting date**"));
    assert!(block.contains("2026-12-27") && block.contains("2026-12-29"));
    assert!(block.contains("[src:note-001,src:note-002]"));
    assert_eq!(
        pass().planning_input("replacement", empty()),
        Err(AnalysisHold::Changed)
    );
    let wrong = serde_json::from_str(r#"{"facts":[]}"#).unwrap();
    assert_eq!(
        pass().planning_input(&base, wrong),
        Err(AnalysisHold::Incomplete)
    );
    assert!(serde_json::from_str::<Tier1GraphSynthesisOutput>(r#"{"people":"none"}"#).is_err());
}

#[test]
fn an_omitted_source_cannot_supply_a_baseline_identifier_or_a_planning_citation() {
    let sections = mixed();
    let audit = DeterministicAudit::analyze(&sections);
    let sort = Stage2SortSummaryRecord::default();
    let evidence = format!("[src:note-001] {EXCERPT}");
    let pass = ProfileGraph::new(&sections, &sort, &audit);
    let request = pass.input(&evidence);
    assert!(!request.contains("jo@larch.example"));
    let reply = serde_json::from_value(json!({
        "organizations":[{"canonicalName":"Ghost","sourceRefs":["src:profile"]}],
        "people":[{"canonicalName":"Jo Wren","sourceRefs":["src:note-001"]}],
        "tensions":[{"title":"Missing calendar","sourceRefs":["src:note-002"]}]
    }))
    .unwrap();
    let plan = pass.planning_input(&evidence, reply).unwrap();
    assert!(!plan.contains("Ghost") && !plan.contains("Missing calendar"));
    assert!(!plan.contains("jo@larch.example") && !plan.contains("(principal"));
    let pass = ProfileGraph::new(&sections, &sort, &audit);
    let _ = pass.input(&evidence);
    let reply=serde_json::from_value(json!({
        "tensions":[{"title":"Missing calendar","detail":"[src:note-002]","sourceRefs":["src:note-001"]}]
    })).unwrap();
    assert_eq!(
        pass.planning_input(&evidence, reply),
        Err(AnalysisHold::Incomplete)
    );
}

// The reference ran on 2026-12-25. This instant fixes the same civil day
// without reading the machine clock in the Rust projection.
const DEC_25: i64 = 1_798_200_000_000;
const DAY: i64 = 86_400_000;

fn signals() -> DeviceContextSections {
    DeviceContextSections {
        profile: Some(ProfileData {
            full_name: "Jo Wren".into(),
            ..Default::default()
        }),
        contacts: Some(vec![ContactItem {
            name: "Ari Bell".into(),
            birthday: "--01-02".into(),
            groups: vec!["Family".into()],
            ..Default::default()
        }]),
        messages: Some(vec![MessageThreadItem {
            contact_name: "Noel Ray".into(),
            service: "Messages".into(),
            message_count_30d: 17,
            last_message_iso: "2026-12-19T13:00:00Z".into(),
            recent_snippets: vec!["Me: Please check the ink.".into()],
            ..Default::default()
        }]),
        notes: Some(vec![NoteItem {
            title: "Studio".into(),
            folder: "Notes".into(),
            modified_iso: "2026-12-22T12:00:00Z".into(),
            excerpt: "Paperwheel depends on Ink calibration.".into(),
            ..Default::default()
        }]),
        ..Default::default()
    }
}

fn signals_master(sections: &DeviceContextSections, base: &str, now: i64, reply: &str) -> String {
    let audit = DeterministicAudit::analyze(sections);
    let sort = Stage2SortSummaryRecord {
        updated_at_ms: now,
        ..Default::default()
    };
    let pass = ProfileGraph::new(sections, &sort, &audit);
    let _ = pass.input(base);
    let plan = pass
        .planning_input(base, serde_json::from_str(reply).unwrap())
        .unwrap();
    plan.strip_prefix(base)
        .unwrap()
        .split_once("\n\n=== STAGE 2")
        .unwrap()
        .0
        .to_owned()
}

#[test]
fn swift_mentioned_concept_and_deterministic_alerts_match_on_scoped_inputs() {
    let sections = signals();
    let base = build_distill_input("Fixture", &sections);
    let reply = include_str!("signals.json");
    let master = signals_master(&sections, &base, DEC_25, reply);
    // Verbatim semantic relation and alert sections from the Swift builder.
    let golden = include_str!("signals-master.txt");
    assert!(master.ends_with(golden), "{master}");
    let notes = "[src:note-001] Paperwheel depends on Ink calibration.";
    let reduced = signals_master(&sections, notes, DEC_25, reply);
    assert!(reduced.contains("`depends_on` Ink calibration"));
    assert!(!reduced.contains("Waiting") && !reduced.contains("birthday"));
    for (days, waiting, birthday) in [
        (-23_i64, false, false),
        (-22, false, true),
        (-3, false, true),
        (-2, true, true),
        (8, true, true),
        (9, true, false),
        (39, true, false),
        (40, false, false),
    ] {
        let now = DEC_25.saturating_add(days.saturating_mul(DAY));
        let master = signals_master(&sections, &base, now, reply);
        assert_eq!(master.contains("Waiting "), waiting, "{days}");
        assert_eq!(master.contains("Upcoming birthday:"), birthday, "{days}");
    }
}

#[test]
fn an_uncited_or_clipped_name_and_model_only_dates_are_not_evidence() {
    let mut sections = signals();
    sections.notes.as_mut().unwrap().push(NoteItem {
        title: "Other document".into(),
        modified_iso: "2026-12-21T12:00:00Z".into(),
        excerpt: "Missing ingredient".into(),
        ..Default::default()
    });
    let base = build_distill_input("Fixture", &sections);
    let reply = include_str!("signals.json");
    let wrong = reply.replace("Ink calibration", "Missing ingredient");
    let master = signals_master(&sections, &base, DEC_25, &wrong);
    assert!(!master.contains("`depends_on`"));
    let clipped = "[src:note-001] Paperwheel depends on Ink";
    assert!(!signals_master(&sections, clipped, DEC_25, reply).contains("`depends_on`"));
    let unverified = r#"{"people":[{"canonicalName":"Noel Ray","birthday":"12-26","sourceRefs":["src:note-001"]}]}"#;
    let master = signals_master(&sections, &base, DEC_25, unverified);
    assert!(!master.contains("12-26") && !master.contains("Upcoming birthday"));
    let message = sections.messages.as_mut().unwrap().first_mut().unwrap();
    message.recent_snippets = vec!["Noel: Please check the ink.".into()];
    let inbound = build_distill_input("Fixture", &sections);
    assert!(!signals_master(&sections, &inbound, DEC_25, reply).contains("Waiting "));
}

#[test]
fn the_approved_projection_keeps_the_original_mixed_passage_before_graph_synthesis() {
    use crate::agents::device_context::{DistillOutput, evidence, sources};

    let observed = "2026-12-25T10:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond();
    let raw = mixed();
    let sections = evidence::approved(&raw, observed).unwrap();
    let base = build_distill_input("Fixture", &sections);
    assert!(!base.contains("jo@larch.example") && !base.contains("Printing tools"));
    let first = sources::passage(&sections, "src:note-001").unwrap();
    assert_eq!(first.at, "2026-12-22");
    assert_eq!(first.observed_ms, None);
    let audit = DeterministicAudit::analyze(&sections);
    let sort = Stage2SortSummaryRecord::default();
    let pass = ProfileGraph::new(&sections, &sort, &audit);
    let graph = pass.input(&base);
    let reply = serde_json::from_str(include_str!("mixed.json")).unwrap();
    let plan = pass.planning_input(&base, reply).unwrap();
    for input in [&graph, &plan] {
        assert!(input.contains(&format!("Studio (2026-12-22): {EXCERPT}")));
        assert!(input.contains("Calendar (2026-12-23): Indigo Press print review Dec 29."));
        assert!(!input.contains("2026-12-22T"));
    }
    assert!(plan.contains("Eden Vale `advises` Larch Works [src:note-001]"));
    let mut review: DistillOutput = serde_json::from_value(json!({"facts":[
        {"text":"I prefer early meetings.","source":"[src:note-001]"},
        {"text":"Quoted from Lin: I prefer early meetings.","source":"[src:note-001]"},
        {"text":"Indigo Press print review Dec 29.","source":"[src:note-002]"}
    ]}))
    .unwrap();
    assert_eq!(
        evidence::ground(&sections, &DistillOutput::default(), &mut review),
        Err(AnalysisHold::Incomplete)
    );
    assert!(review.facts.is_empty());
}

#[test]
fn profile_pressure_preserves_observations_and_the_entire_audited_master() {
    use crate::agents::device_context::{CompanyBlueprintRecord, DistillOutput};

    let sections = mixed();
    let mut audit = DeterministicAudit::analyze(&sections);
    audit.conflicts.push(SourceConflictRecord {
        topic: "Print review".into(),
        claim_a: "Dec 27".into(),
        claim_b: "Dec 29".into(),
        source_ref_a: "src:note-001".into(),
        source_ref_b: "src:note-002".into(),
        ..Default::default()
    });
    let base = format!(
        "{}\n=== STAGE 4 OUTPUT\n{{}}\nGrüße! [src:note-002]",
        build_distill_input("Fixture", &sections)
    );
    let goal = json!({"title":"Review prints", "sourceRefs":["src:note-001"],
        "evidence":EXCERPT.repeat(80), "provenance":"source-verified"});
    let mut sort = serde_json::from_value(json!({"sortedGoals":[goal]})).unwrap();
    audit.audit_stage2_sort(&mut sort);
    let pass = ProfileGraph::new(&sections, &sort, &audit);
    let graph = pass.input(&base);
    let reply = serde_json::from_str(include_str!("mixed.json")).unwrap();
    let mut company = pass.planning_input(&base, reply).unwrap();
    let limit = base.len() + 6_000;
    let master = company.split_once("=== STAGE 2").unwrap().0.to_owned();
    assert!(master.contains("Eden Vale `advises` Larch Works"));
    assert!(master.contains("[Hidden Risk] **Review window**"));
    assert!(master.contains("Dec 27 vs Dec 29"));
    for (stage, original) in [(4, graph), (5, company.clone())] {
        assert!(original.len() > limit);
        let body = original.fit(stage, limit).unwrap();
        assert!(body.len() <= limit && body.starts_with(&base));
        assert!(body.contains("Review prints") && body.contains("source-verified"));
        if stage == 5 {
            assert!(body.starts_with(&master));
        }
    }
    let mut diagram: CompanyBlueprintRecord =
        serde_json::from_value(json!({"companyGoals":[goal]})).unwrap();
    audit.audit_stage3_company(&mut diagram);
    company.append_company(&diagram);
    let plan = company.clone().fit(6, limit).unwrap();
    assert!(plan.starts_with(&master) && plan.contains("companyGoals"));
    let verified = "\nAdditional verification: Änderungen am 29.\n";
    company.verified(verified);
    let draft: DistillOutput = serde_json::from_value(json!({
        "lifeSummary":"Die Druckprüfung steht aus.",
        "sayVsDoAudit":"Preparation and delivery dates differ. ".repeat(1100),
        "facts":[{"text":"Review prints Dec 27.","source":"[src:note-001]"}],
        "sourceConflicts":audit.conflicts,
    }))
    .unwrap();
    company.append_ceo(&draft);
    let full = company.clone().fit(7, company.len()).unwrap();
    assert_eq!(full, &*company);
    let critique = company.clone().fit(7, limit).unwrap();
    assert!(critique.starts_with(&master) && critique.contains(verified));
    let tail = critique.rsplit_once("=== STAGE 4").unwrap().1;
    let reviewed: DistillOutput = serde_json::from_str(tail.split_once('\n').unwrap().1).unwrap();
    assert_eq!(reviewed.facts[0].text, draft.facts[0].text);
    assert_eq!(reviewed.facts[0].source, draft.facts[0].source);
    assert_eq!(reviewed.source_conflicts, draft.source_conflicts);
    assert_eq!(reviewed.life_summary, draft.life_summary);
    assert!(reviewed.say_vs_do_audit.is_empty());
    assert_eq!(
        company.fit(7, critique.len() - 1),
        Err(AnalysisHold::Incomplete)
    );
}
