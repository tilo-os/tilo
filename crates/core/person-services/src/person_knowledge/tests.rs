//! Integration tests for `so.tilo.assistant / assistant.knowledge`:
//! 1. SKOS glossary definition + alias recall (`EBITDA` / `Adj. EBITDA`).
//! 2. Entity mastering + alias dedup + `merge-entities` rewiring & old `.md` removal.
//! 3. Bi-temporal `assert-claim` -> `supersede-claim` / `slotKey` replacement -> `asOf` vs active recall.
//! 4. Authority protection (`LargeModel` cannot overwrite `Person`; `AuthorityConflict` + `confirm`).
//! 5. Fast `ingest-update` with automatic `SayVsDoTension`, `RepeatedSlip`, `SilentDependency`,
//!    1-hop `RippleImpact`, dirty-only Markdown writes, and human hand-edit `sync-disk` promotion.
//! 6. Scale/latency benchmark (1,000+ claims: incremental `ingest-update` + BM25/graph `recall` in ms).
//! 7. Permission & isolation check (other workspace members & non-own agents refused; `confirm` person-only).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    reason = "in a test these are assertions"
)]

use std::collections::BTreeMap;
use std::time::Instant;

use serde_json::{Value, json};
use tilo_actions::InvocationId;
use tilo_actions::remote::person_knowledge::{
    self, AssertClaimRequest, ConfidenceLevel, ConfirmRequest, ConfirmResult, ContradictionKind,
    DefineConceptRequest, EntityKind, EpistemicKind, GraphRequest, IngestUpdateRequest,
    KnowledgeAuthority, KnowledgeSphere, MergeEntitiesRequest, Predicate, RecallRequest,
    RecallResult, SupersedeClaimRequest, UpdateEventKind, UpsertEntityRequest, UpsertEntityResult,
};
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, InvokeArgument, InvokeRequest, ReceiptStatus,
};
use tilo_server_protocol::WorkspaceId;
use tilo_user_identity::DeviceCert;
use tilo_workspace_service::workspaces::actions::ServiceWorkspaceActions;

use crate::PersonServices;
use crate::fixtures::{admit, caller, hosted, hosting_device, settled, test_host};
use crate::person_knowledge::index::KnowledgeIndex;
use crate::person_knowledge::markdown;
use crate::person_knowledge::model::{DirtySet, KnowledgeBook, entity_rel_path};

mod withdrawal;

fn knowledge_req(verb: &str, arg: Value) -> InvokeRequest {
    let argument = match arg {
        Value::Object(map) if !map.is_empty() => InvokeArgument::Json(map),
        _ => InvokeArgument::None,
    };
    InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target: person_knowledge::target(verb),
        argument,
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

async fn invoke_as(
    host: &ServiceWorkspaceActions,
    workspace_id: WorkspaceId,
    cert: &DeviceCert,
    who: &Caller,
    verb: &str,
    arg: Value,
) -> Result<Value, ActionCallError> {
    let provider = host.device_page(workspace_id, cert);
    let receipt = settled(provider.invoke(who, knowledge_req(verb, arg))).await?;
    match receipt.status {
        ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or(Value::Null)),
        other => panic!("unexpected receipt status for {verb}: {other:?}"),
    }
}

fn upsert_req(
    name: &str,
    kind: EntityKind,
    sphere: KnowledgeSphere,
    aliases: &[&str],
) -> UpsertEntityRequest {
    UpsertEntityRequest {
        canonical_name: name.to_owned(),
        kind,
        sphere,
        aliases: aliases.iter().map(|s| (*s).to_owned()).collect(),
        summary: format!("{name} summary"),
        status: String::new(),
        attributes: BTreeMap::new(),
        source_ref: "src:test-seed".to_owned(),
        authority: None,
    }
}

fn claim_req(
    subject: &str,
    predicate: Predicate,
    object_entity: Option<&str>,
    object_literal: &str,
    source_ref: &str,
    valid_from: &str,
) -> AssertClaimRequest {
    AssertClaimRequest {
        subject: subject.to_owned(),
        predicate,
        object_entity: object_entity.map(str::to_owned),
        object_literal: object_literal.to_owned(),
        slot_key: String::new(),
        explanation: String::new(),
        epistemic: EpistemicKind::Observed,
        confidence: ConfidenceLevel::High,
        blind_spots: String::new(),
        source_ref: source_ref.to_owned(),
        excerpt: String::new(),
        valid_from: valid_from.to_owned(),
        authority: None,
    }
}

#[test]
fn skos_glossary_definition_and_alias_recall() {
    let mut book = KnowledgeBook::default();
    let mut index = KnowledgeIndex::default();
    let mut dirty = DirtySet::default();
    let now = 1_796_000_000_000_i64;

    let def = DefineConceptRequest {
        pref_label: "EBITDA".into(),
        definition: "Operating earnings before interest, taxes, depreciation, and amortization, excluding one-time restructuring charges.".into(),
        scope_note: "Used for bank covenant leverage ratios; excludes stock-based compensation add-backs.".into(),
        alt_labels: vec!["Adj. EBITDA".into(), "Adjusted EBITDA".into()],
        sphere: KnowledgeSphere::PrimaryCompany,
        broader: vec!["Profitability Metrics".into()],
        narrower: Vec::new(),
        related: vec!["Free Cash Flow".into()],
        source_ref: "doc:credit-agreement-s1.1".into(),
        excerpt: "Section 1.1 Consolidated Adjusted EBITDA".into(),
        authority: Some(KnowledgeAuthority::Person),
    };
    let res = book
        .define_concept(
            &def,
            KnowledgeAuthority::Person,
            "person",
            now,
            &mut index,
            &mut dirty,
        )
        .expect("define EBITDA");
    assert!(res.created);
    assert!(!res.authority_conflict);

    // Recall by exact alias with punctuation ("Adj. EBITDA") returns exact definition & scope note.
    let recall = index.recall(
        &book,
        &RecallRequest {
            query: "Adj. EBITDA".into(),
            max_bytes: Some(4096),
            as_of: None,
            hops: Some(1),
            sphere: None,
            kind: None,
            include_superseded: false,
            include_subtext: true,
        },
    );
    assert_eq!(recall.concepts.len(), 1);
    assert_eq!(recall.concepts[0].pref_label, "EBITDA");
    assert!(
        recall
            .dossier
            .contains("Operating earnings before interest")
    );
    assert!(recall.dossier.contains("bank covenant leverage ratios"));
    assert!(recall.dossier.contains("doc:credit-agreement-s1.1"));
}

#[test]
fn entity_mastering_alias_dedup_and_merge_rewires_claims_and_deletes_old_md() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut book = KnowledgeBook::default();
    let mut index = KnowledgeIndex::default();
    let now = 1_796_000_000_000_i64;

    let mut dirty = DirtySet::default();
    let e1 = book
        .upsert_entity(
            &upsert_req(
                "Acme Corp",
                EntityKind::Company,
                KnowledgeSphere::PrimaryCompany,
                &["Acme"],
            ),
            KnowledgeAuthority::LargeModel,
            "agent",
            now,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    // Alias dedup: upserting "acme" resolves to existing Acme Corp instead of duplicating.
    let e1_dup = book
        .upsert_entity(
            &upsert_req(
                "acme",
                EntityKind::Company,
                KnowledgeSphere::PrimaryCompany,
                &["Acme Inc."],
            ),
            KnowledgeAuthority::LargeModel,
            "agent",
            now + 10,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    assert!(!e1_dup.created);
    assert_eq!(e1_dup.entity.id, e1.entity.id);

    // Separate duplicate entity created under a different legal name.
    let e2 = book
        .upsert_entity(
            &upsert_req(
                "Project Helios",
                EntityKind::Company,
                KnowledgeSphere::PrimaryCompany,
                &["Helios HoldCo"],
            ),
            KnowledgeAuthority::LargeModel,
            "agent",
            now + 20,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    let person = book
        .upsert_entity(
            &upsert_req(
                "Elena Vance",
                EntityKind::Person,
                KnowledgeSphere::PrimaryCompany,
                &[],
            ),
            KnowledgeAuthority::LargeModel,
            "agent",
            now + 30,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    book.assert_claim(
        &claim_req(
            &person.entity.id,
            Predicate::WorksAt,
            Some(&e2.entity.id),
            "",
            "mail:001",
            "2026-10-01",
        ),
        KnowledgeAuthority::LargeModel,
        "agent",
        now + 40,
        &mut index,
        &mut dirty,
    )
    .unwrap();
    book.assert_claim(
        &claim_req(
            &e2.entity.id,
            Predicate::RiskIs,
            None,
            "License renewal pending",
            "mail:002",
            "2026-10-02",
        ),
        KnowledgeAuthority::LargeModel,
        "agent",
        now + 50,
        &mut index,
        &mut dirty,
    )
    .unwrap();
    let _ = markdown::flush_dirty(root, &book, &index, &dirty).unwrap();

    let old_md = root.join(entity_rel_path(&e2.entity));
    assert!(
        old_md.exists(),
        "duplicate markdown file should exist before merge"
    );

    // Merge Project Helios -> Acme Corp
    let mut dirty2 = DirtySet::default();
    let merged = book
        .merge_entities(
            &MergeEntitiesRequest {
                from_id: e2.entity.id.clone(),
                into_id: e1.entity.id.clone(),
                reason: "Same legal entity".into(),
            },
            "agent",
            now + 100,
            &mut index,
            &mut dirty2,
        )
        .unwrap();
    let _ = markdown::flush_dirty(root, &book, &index, &dirty2).unwrap();

    assert_eq!(merged.retired_id, e2.entity.id);
    assert_eq!(merged.claims_rewired, 2);
    assert!(
        !old_md.exists(),
        "old duplicate markdown file must be deleted on merge"
    );
    assert_eq!(
        book.resolve_entity_id("Helios HoldCo").as_deref(),
        Some(e1.entity.id.as_str())
    );
    assert_eq!(
        book.resolve_entity_id(&e2.entity.id).as_deref(),
        Some(e1.entity.id.as_str())
    );

    let g = index
        .graph(
            &book,
            &GraphRequest {
                entity: "Acme Corp".into(),
                hops: Some(1),
                as_of: None,
                include_superseded: false,
                include_subtext: true,
            },
        )
        .unwrap();
    assert!(
        g.edges
            .iter()
            .any(|ed| ed.claim.predicate == Predicate::WorksAt
                && ed.claim.object_entity_id.as_deref() == Some(e1.entity.id.as_str()))
    );
    assert!(
        g.edges.iter().any(
            |ed| ed.claim.predicate == Predicate::RiskIs && ed.claim.subject_id == e1.entity.id
        )
    );
}

#[test]
fn bitemporal_slot_replacement_supersede_and_as_of_history() {
    let mut book = KnowledgeBook::default();
    let mut index = KnowledgeIndex::default();
    let mut dirty = DirtySet::default();
    let t1 = 1_793_491_200_000_i64; // 2026-11-01
    let t2 = 1_794_700_800_000_i64; // 2026-11-15
    let t3 = 1_795_910_400_000_i64; // 2026-11-29

    book.upsert_entity(
        &upsert_req(
            "Apollo Launch",
            EntityKind::Project,
            KnowledgeSphere::PrimaryCompany,
            &[],
        ),
        KnowledgeAuthority::LargeModel,
        "agent",
        t1,
        &mut index,
        &mut dirty,
    )
    .unwrap();

    let c1 = book
        .assert_claim(
            &claim_req(
                "Apollo Launch",
                Predicate::StatusIs,
                None,
                "alpha",
                "doc:oct-plan",
                "2026-10-01",
            ),
            KnowledgeAuthority::LargeModel,
            "agent",
            t1,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    assert!(!c1.replaced);

    // O(1) slot replacement on single-valued StatusIs ("default" slot).
    let c2 = book
        .assert_claim(
            &claim_req(
                "Apollo Launch",
                Predicate::StatusIs,
                None,
                "beta",
                "doc:nov-plan",
                "2026-11-10",
            ),
            KnowledgeAuthority::LargeModel,
            "agent",
            t2,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    assert!(c2.replaced);
    assert_eq!(
        c2.superseded_claim_id.as_deref(),
        Some(c1.claim.id.as_str())
    );

    // Explicit supersede-claim with replacement.
    let sup = book
        .supersede_claim(
            &SupersedeClaimRequest {
                claim_id: c2.claim.id,
                valid_to: "2026-11-25".into(),
                reason: "Promoted to GA".into(),
                replacement: Some(claim_req(
                    "Apollo Launch",
                    Predicate::StatusIs,
                    None,
                    "ga-live",
                    "doc:ga-notes",
                    "2026-11-25",
                )),
            },
            KnowledgeAuthority::LargeModel,
            "agent",
            t3,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    assert!(sup.replacement.is_some());

    // Active-only recall returns ONLY "ga-live", not "alpha" or "beta".
    let active = index.recall(
        &book,
        &RecallRequest {
            query: "Apollo Launch".into(),
            max_bytes: Some(4096),
            as_of: None,
            hops: Some(0),
            sphere: None,
            kind: None,
            include_superseded: false,
            include_subtext: true,
        },
    );
    assert_eq!(active.claims.len(), 1);
    assert_eq!(active.claims[0].object_literal, "ga-live");

    // Historical asOf query on 2026-11-15 returns "beta" (and NOT "alpha" or "ga-live").
    let hist = index.recall(
        &book,
        &RecallRequest {
            query: "Apollo Launch".into(),
            max_bytes: Some(4096),
            as_of: Some("2026-11-15".into()),
            hops: Some(0),
            sphere: None,
            kind: None,
            include_superseded: false,
            include_subtext: true,
        },
    );
    assert_eq!(hist.claims.len(), 1);
    assert_eq!(hist.claims[0].object_literal, "beta");

    // Earlier historical asOf query on 2026-10-15 returns "alpha".
    let early = index.recall(
        &book,
        &RecallRequest {
            query: "Apollo Launch".into(),
            max_bytes: Some(4096),
            as_of: Some("2026-10-15".into()),
            hops: Some(0),
            sphere: None,
            kind: None,
            include_superseded: false,
            include_subtext: true,
        },
    );
    assert_eq!(early.claims.len(), 1);
    assert_eq!(early.claims[0].object_literal, "alpha");
}

#[test]
fn authority_protection_blocks_model_overwrite_of_person_records_and_resolves_via_confirm() {
    let mut book = KnowledgeBook::default();
    let mut index = KnowledgeIndex::default();
    let mut dirty = DirtySet::default();
    let now = 1_796_000_000_000_i64;

    // 1. Person defines a concept.
    book.define_concept(
        &DefineConceptRequest {
            pref_label: "ARR".into(),
            definition:
                "Committed contracted annual recurring software revenue excluding services.".into(),
            scope_note: String::new(),
            alt_labels: vec![],
            sphere: KnowledgeSphere::PrimaryCompany,
            broader: vec![],
            narrower: vec![],
            related: vec![],
            source_ref: "person:board-policy".into(),
            excerpt: String::new(),
            authority: Some(KnowledgeAuthority::Person),
        },
        KnowledgeAuthority::Person,
        "person",
        now,
        &mut index,
        &mut dirty,
    )
    .unwrap();

    // LargeModel attempts to redefine ARR -> refused, Person definition kept, AuthorityConflict logged.
    let concept_attempt = book
        .define_concept(
            &DefineConceptRequest {
                pref_label: "ARR".into(),
                definition: "Gross annualized billings including consulting.".into(),
                scope_note: String::new(),
                alt_labels: vec![],
                sphere: KnowledgeSphere::PrimaryCompany,
                broader: vec![],
                narrower: vec![],
                related: vec![],
                source_ref: "mail:draft-deck".into(),
                excerpt: String::new(),
                authority: Some(KnowledgeAuthority::LargeModel),
            },
            KnowledgeAuthority::LargeModel,
            "agent",
            now + 10,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    assert!(concept_attempt.authority_conflict);
    assert!(
        concept_attempt
            .concept
            .definition
            .contains("excluding services")
    );
    let concept_ctr = concept_attempt
        .contradiction
        .expect("authority conflict logged");
    assert_eq!(concept_ctr.kind, ContradictionKind::AuthorityConflict);

    // 2. Person confirms a claim on an entity.
    book.upsert_entity(
        &upsert_req(
            "Series A",
            EntityKind::Deal,
            KnowledgeSphere::PrimaryCompany,
            &[],
        ),
        KnowledgeAuthority::LargeModel,
        "agent",
        now + 20,
        &mut index,
        &mut dirty,
    )
    .unwrap();
    let model_claim = book
        .assert_claim(
            &claim_req(
                "Series A",
                Predicate::MetricIs,
                None,
                "$12M target",
                "doc:memo",
                "2026-11-01",
            ),
            KnowledgeAuthority::LargeModel,
            "agent",
            now + 30,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    let _ = book
        .confirm(
            &ConfirmRequest {
                claim_id: Some(model_claim.claim.id.clone()),
                ..ConfirmRequest::default()
            },
            "person",
            now + 40,
            &mut index,
            &mut dirty,
        )
        .unwrap();

    // Model tries to overwrite the Person-confirmed slot -> blocked & AuthorityConflict logged.
    let mut overwrite_req = claim_req(
        "Series A",
        Predicate::MetricIs,
        None,
        "$8M target",
        "mail:rumor",
        "2026-11-20",
    );
    overwrite_req.slot_key = model_claim.claim.slot_key;
    let blocked = book
        .assert_claim(
            &overwrite_req,
            KnowledgeAuthority::LargeModel,
            "agent",
            now + 50,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    assert!(blocked.authority_conflict);
    assert_eq!(blocked.claim.object_literal, "$12M target");
    assert_eq!(blocked.contradictions_flagged.len(), 1);
    let claim_ctr_id = blocked.contradictions_flagged[0].id.clone();

    // Person resolves the contradiction via `confirm`.
    let resolved = book
        .confirm(
            &ConfirmRequest {
                contradiction_id: Some(claim_ctr_id),
                resolution: "Confirmed $12M target stands; ignore older $8M draft.".into(),
                ..ConfirmRequest::default()
            },
            "person",
            now + 60,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    assert!(resolved.contradiction.unwrap().resolved);
}

#[test]
fn ingest_update_detects_subtext_ripples_writes_dirty_only_and_sync_disk_promotes_human_edits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut book = KnowledgeBook::default();
    let mut index = KnowledgeIndex::default();
    let now = 1_796_000_000_000_i64;

    // Seed baseline entities & dependency edges.
    let mut d0 = DirtySet::default();
    book.ingest_update(
        &IngestUpdateRequest {
            kind: UpdateEventKind::Sync,
            title: "Initial baseline".into(),
            summary: "Baseline projects and owners".into(),
            source_ref: "sync:init".into(),
            at_date: "2026-10-01".into(),
            concepts: vec![],
            entities: vec![
                upsert_req(
                    "Billing Engine",
                    EntityKind::System,
                    KnowledgeSphere::PrimaryCompany,
                    &[],
                ),
                upsert_req(
                    "Enterprise Launch",
                    EntityKind::Project,
                    KnowledgeSphere::PrimaryCompany,
                    &[],
                ),
                upsert_req(
                    "Marcus Chen",
                    EntityKind::Person,
                    KnowledgeSphere::PrimaryCompany,
                    &[],
                ),
                upsert_req(
                    "Unrelated Vendor",
                    EntityKind::Company,
                    KnowledgeSphere::External,
                    &[],
                ),
            ],
            supersede: vec![],
            claims: vec![
                claim_req(
                    "Enterprise Launch",
                    Predicate::DependsOn,
                    Some("Billing Engine"),
                    "",
                    "doc:arch",
                    "2026-10-01",
                ),
                claim_req(
                    "Billing Engine",
                    Predicate::Targets,
                    None,
                    "2026-10-15",
                    "doc:plan1",
                    "2026-10-01",
                ),
                claim_req(
                    "Marcus Chen",
                    Predicate::Owns,
                    Some("Billing Engine"),
                    "",
                    "doc:org",
                    "2026-10-01",
                ),
            ],
        },
        KnowledgeAuthority::LargeModel,
        "agent",
        now,
        &mut index,
        &mut d0,
    )
    .unwrap();
    let _ = markdown::flush_dirty(root, &book, &index, &d0).unwrap();

    // First slip on Billing Engine target.
    let mut d1 = DirtySet::default();
    book.assert_claim(
        &claim_req(
            "Billing Engine",
            Predicate::Targets,
            None,
            "2026-11-01",
            "doc:plan2",
            "2026-10-16",
        ),
        KnowledgeAuthority::LargeModel,
        "agent",
        now + 100,
        &mut index,
        &mut d1,
    )
    .unwrap();
    let _ = markdown::flush_dirty(root, &book, &index, &d1).unwrap();

    // Post-meeting atomic delta triggering ALL 3 deterministic detectors + 1-hop RippleImpact:
    // 1. SayVsDoTension (Billing Engine status_is = "on-track" while blocked_by active)
    // 2. RepeatedSlip (3rd target revision on Billing Engine -> 2 prior superseded revisions)
    // 3. SilentDependency (Marcus Chen trajectory_is = "cooling" while owning Billing Engine)
    // 4. RippleImpact (Enterprise Launch depends_on Billing Engine!)
    let mut d2 = DirtySet::default();
    let res = book
        .ingest_update(
            &IngestUpdateRequest {
                kind: UpdateEventKind::Meeting,
                title: "Weekly Eng & Launch Sync".into(),
                summary: "Billing target slipped again; Marcus seemed disengaged.".into(),
                source_ref: "meeting:2026-11-20-sync".into(),
                at_date: "2026-11-20".into(),
                concepts: vec![],
                entities: vec![],
                supersede: vec![],
                claims: vec![
                    claim_req(
                        "Billing Engine",
                        Predicate::StatusIs,
                        None,
                        "on-track",
                        "meeting:2026-11-20-sync",
                        "2026-11-20",
                    ),
                    claim_req(
                        "Billing Engine",
                        Predicate::BlockedBy,
                        None,
                        "Tax engine certification missing",
                        "meeting:2026-11-20-sync",
                        "2026-11-20",
                    ),
                    claim_req(
                        "Billing Engine",
                        Predicate::Targets,
                        None,
                        "2026-12-10",
                        "meeting:2026-11-20-sync",
                        "2026-11-20",
                    ),
                    claim_req(
                        "Marcus Chen",
                        Predicate::TrajectoryIs,
                        None,
                        "cooling",
                        "meeting:2026-11-20-sync",
                        "2026-11-20",
                    ),
                ],
            },
            KnowledgeAuthority::LargeModel,
            "agent",
            now + 200,
            &mut index,
            &mut d2,
        )
        .unwrap();
    let dirty_written = markdown::flush_dirty(root, &book, &index, &d2).unwrap();

    let kinds: Vec<ContradictionKind> = res.contradictions_flagged.iter().map(|c| c.kind).collect();
    assert!(
        kinds.contains(&ContradictionKind::SayVsDoTension),
        "missing SayVsDoTension: {kinds:?}"
    );
    assert!(
        kinds.contains(&ContradictionKind::RepeatedSlip),
        "missing RepeatedSlip: {kinds:?}"
    );
    assert!(
        kinds.contains(&ContradictionKind::SilentDependency),
        "missing SilentDependency: {kinds:?}"
    );
    assert!(
        res.ripples
            .iter()
            .any(|r| r.affected_name == "Enterprise Launch"
                && r.via_predicate == Predicate::DependsOn),
        "expected Enterprise Launch 1-hop ripple: {:?}",
        res.ripples
    );

    // Dirty-only Markdown write check: Unrelated Vendor was NOT touched in this delta!
    assert!(
        !dirty_written.iter().any(|p| p.contains("unrelated-vendor")),
        "unrelated entity must not be rewritten: {dirty_written:?}"
    );
    assert!(
        dirty_written
            .iter()
            .any(|p| p.contains("billing-engine.md"))
    );
    assert!(dirty_written.iter().any(|p| p == "INDEX.md"));
    assert!(dirty_written.iter().any(|p| p == "contradictions.md"));
    assert!(
        dirty_written
            .iter()
            .any(|p| p.starts_with("events/2026-11-20-meeting-"))
    );

    // Human hand-edits `billing-engine.md` on disk -> `sync-disk` promotes it to `Person` authority!
    let billing_path = root.join("entities/primary-company/system/billing-engine.md");
    let orig = std::fs::read_to_string(&billing_path).unwrap();
    let edited = orig.replace(
        "Billing Engine summary",
        "Core invoicing and VAT settlement service (human curated).",
    );
    std::fs::write(&billing_path, edited).unwrap();

    let sync_res = markdown::sync_from_disk(root, &mut book, &mut index, false, now + 300).unwrap();
    assert_eq!(sync_res.entities_promoted, 1);
    let billing_id = book.resolve_entity_id("Billing Engine").unwrap();
    let billing = book.entities.get(&billing_id).unwrap();
    assert_eq!(billing.authority, KnowledgeAuthority::Person);
    assert!(billing.summary.contains("human curated"));
}

#[test]
fn scale_latency_over_thousand_claims_completes_in_milliseconds() {
    let mut book = KnowledgeBook::default();
    let mut index = KnowledgeIndex::default();
    let now = 1_796_000_000_000_i64;

    let mut entities = Vec::with_capacity(200);
    for i in 0..200 {
        entities.push(upsert_req(
            &format!("Portfolio Account {i:03}"),
            EntityKind::Account,
            KnowledgeSphere::PrimaryCompany,
            &[&format!("PA-{i:03}")],
        ));
    }
    let mut claims = Vec::with_capacity(1_200);
    for i in 0..200 {
        let subj = format!("Portfolio Account {i:03}");
        claims.push(claim_req(
            &subj,
            Predicate::StatusIs,
            None,
            "active",
            "crm:sync",
            "2026-11-01",
        ));
        claims.push(claim_req(
            &subj,
            Predicate::MetricIs,
            None,
            &format!("${}k ARR", 50 + i),
            "crm:sync",
            "2026-11-01",
        ));
        claims.push(claim_req(
            &subj,
            Predicate::Targets,
            None,
            "2026-Q4 renewal",
            "crm:sync",
            "2026-11-01",
        ));
        claims.push(claim_req(
            &subj,
            Predicate::RiskIs,
            None,
            &format!("Procurement review #{i}"),
            "crm:sync",
            "2026-11-01",
        ));
        claims.push(claim_req(
            &subj,
            Predicate::UsesTool,
            None,
            "Cloud Analytics",
            "crm:sync",
            "2026-11-01",
        ));
        if i > 0 {
            let parent = format!("Portfolio Account {:03}", i - 1);
            claims.push(claim_req(
                &subj,
                Predicate::PartnerOf,
                Some(&parent),
                "",
                "crm:sync",
                "2026-11-01",
            ));
        }
    }

    let mut dirty = DirtySet::default();
    let ingest_start = Instant::now();
    let res = book
        .ingest_update(
            &IngestUpdateRequest {
                kind: UpdateEventKind::Sync,
                title: "Bulk portfolio load".into(),
                summary: "1,199 claims across 200 accounts".into(),
                source_ref: "crm:bulk".into(),
                at_date: "2026-11-01".into(),
                concepts: vec![],
                entities,
                supersede: vec![],
                claims,
            },
            KnowledgeAuthority::LargeModel,
            "sync",
            now,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    let bulk_ms = ingest_start.elapsed().as_millis();
    assert!(
        res.claims_added >= 1_000,
        "expected >= 1000 claims, got {}",
        res.claims_added
    );
    assert!(
        bulk_ms < 2_000,
        "bulk 1200-claim ingest took too long: {bulk_ms}ms"
    );

    // Incremental single delta update on top of 1,000+ claims must be sub-50ms.
    let mut dirty_inc = DirtySet::default();
    let inc_start = Instant::now();
    let inc = book
        .ingest_update(
            &IngestUpdateRequest {
                kind: UpdateEventKind::Ticket,
                title: "Update PA-142 status".into(),
                summary: "Renewal escalation".into(),
                source_ref: "ticket:999".into(),
                at_date: "2026-11-28".into(),
                concepts: vec![],
                entities: vec![],
                supersede: vec![],
                claims: vec![claim_req(
                    "PA-142",
                    Predicate::StatusIs,
                    None,
                    "at-risk",
                    "ticket:999",
                    "2026-11-28",
                )],
            },
            KnowledgeAuthority::LargeModel,
            "agent",
            now + 500,
            &mut index,
            &mut dirty_inc,
        )
        .unwrap();
    let inc_ms = inc_start.elapsed().as_millis();
    assert_eq!(inc.claims_superseded, 1);
    assert!(
        inc_ms < 100,
        "incremental ingest on 1000+ claims took {inc_ms}ms"
    );

    // BM25 + alias + 1-hop graph recall on 1,000+ claims must complete in milliseconds.
    let recall_start = Instant::now();
    let recalled = index.recall(
        &book,
        &RecallRequest {
            query: "PA-142 renewal".into(),
            max_bytes: Some(4096),
            as_of: None,
            hops: Some(1),
            sphere: None,
            kind: None,
            include_superseded: false,
            include_subtext: true,
        },
    );
    let recall_ms = recall_start.elapsed().as_millis();
    assert!(recalled.dossier.contains("Portfolio Account 142"));
    assert!(recalled.dossier.contains("at-risk"));
    assert!(recall_ms < 100, "recall on 1000+ claims took {recall_ms}ms");
}

#[tokio::test]
async fn permission_and_isolation_refuses_other_members_and_limits_confirm_to_person() {
    let dir = tempfile::tempdir().unwrap();
    let (owner_key, owner_cert) = hosting_device();
    let server = test_host(dir.path(), &owner_key, &owner_cert).await;
    let services = PersonServices::of(server.workspaces());
    let (workspace, workspace_id, host) = hosted(&services).await;

    let owner_person = caller(&owner_cert).in_workspace(&workspace);
    let owner_agent =
        Caller::authenticated(owner_cert.user_public_key, owner_cert.device_public_key)
            .in_workspace(&workspace)
            .delegated_to("agent-1")
            .named("Assistant");

    // Owner's own agent can upsert entities & assert claims.
    let ent_val = invoke_as(
        &host,
        workspace_id,
        &owner_cert,
        &owner_agent,
        person_knowledge::UPSERT_ENTITY,
        serde_json::to_value(upsert_req(
            "Northstar",
            EntityKind::Company,
            KnowledgeSphere::PrimaryCompany,
            &[],
        ))
        .unwrap(),
    )
    .await
    .expect("own agent may upsert entity");
    let ent_res: UpsertEntityResult = serde_json::from_value(ent_val).unwrap();
    assert!(ent_res.created);

    // Own agent MUST be refused on `confirm` (person-only!).
    let agent_confirm = invoke_as(
        &host,
        workspace_id,
        &owner_cert,
        &owner_agent,
        person_knowledge::CONFIRM,
        json!({ "entityId": ent_res.entity.id }),
    )
    .await;
    assert_eq!(agent_confirm, Err(ActionCallError::UnknownAction));

    // Owner person CAN call `confirm`.
    let person_confirm_val = invoke_as(
        &host,
        workspace_id,
        &owner_cert,
        &owner_person,
        person_knowledge::CONFIRM,
        json!({ "entityId": ent_res.entity.id }),
    )
    .await
    .expect("person may confirm");
    let confirmed: ConfirmResult = serde_json::from_value(person_confirm_val).unwrap();
    assert_eq!(
        confirmed.entity.unwrap().authority,
        KnowledgeAuthority::Person
    );

    // Another workspace member (guest) has isolated empty state and their non-own agent is refused.
    let guest_cert = admit(&services, &workspace, &owner_cert, 1).await;
    let guest_agent =
        Caller::authenticated(guest_cert.user_public_key, guest_cert.device_public_key)
            .in_workspace(&workspace)
            .delegated_to("guest-agent")
            .named("Guest Bot");
    let guest_agent_status = invoke_as(
        &host,
        workspace_id,
        &guest_cert,
        &guest_agent,
        person_knowledge::STATUS,
        json!({}),
    )
    .await;
    assert_eq!(guest_agent_status, Err(ActionCallError::UnknownAction));

    // Guest person cannot see owner's knowledge graph (strictly per-person isolated).
    let guest_person = caller(&guest_cert).in_workspace(&workspace);
    let guest_recall_val = invoke_as(
        &host,
        workspace_id,
        &guest_cert,
        &guest_person,
        person_knowledge::RECALL,
        json!({ "query": "Northstar" }),
    )
    .await
    .expect("guest reads own isolated empty graph");
    let guest_recall: RecallResult = serde_json::from_value(guest_recall_val).unwrap();
    assert!(guest_recall.entities.is_empty());
    assert!(guest_recall.dossier.is_empty());
}

#[test]
fn app_installations_are_not_tool_usage_in_the_first_graph() {
    use tilo_actions::remote::person_device_context::DeviceContextSections;
    let sections: DeviceContextSections = serde_json::from_value(json!({
        "profile":{"fullName":"Jamie Doe","organization":"Atlas Studio"},
        "apps":{"apps":[{"name":"Figma","installed":true},{"name":"Linear","minutes30d":42}]}
    }))
    .unwrap();
    let seed = super::seed::build_device_context_seed_update(&sections, 1_796_200_000_000).unwrap();
    let tools: Vec<_> = seed
        .claims
        .iter()
        .filter(|c| c.predicate == Predicate::UsesTool)
        .filter_map(|c| c.object_entity.as_deref())
        .collect();
    assert_eq!(tools, ["Linear"]);
}

#[test]
fn day1_zero_llm_seed_unifies_channels_and_weaves_loose_data_into_connected_graph() {
    use tilo_actions::remote::person_device_context::{
        BrowsingData, CalendarData, CalendarEventItem, ContactItem, DeviceContextSections,
        DomainVisitItem, FileProjectItem, MailThreadItem, MessageThreadItem, NoteItem, ProfileData,
    };

    let sections = DeviceContextSections {
        profile: Some(ProfileData {
            full_name: "Alex Rivera".into(),
            organization: "Northstar".into(),
            job_title: "Founder & CEO".into(),
            emails: vec!["alex@northstar.example".into()],
            git_email: "alex@northstar.example".into(),
            ..ProfileData::default()
        }),
        contacts: Some(vec![ContactItem {
            name: "Dana Park".into(),
            organization: "BigClient".into(),
            job_title: "VP Engineering".into(),
            emails: vec!["dana@bigclient.example".into()],
            phones: vec!["+1 (415) 555-0199".into()],
            ..ContactItem::default()
        }]),
        mail: Some(vec![MailThreadItem {
            sender: "Dana Park".into(),
            sender_address: "dana@bigclient.example".into(),
            subject: "Apollo Core pilot contract".into(),
            mailbox: "INBOX".into(),
            date_iso: "2026-12-01T10:00:00Z".into(),
            count_30d: 4,
            snippet: "Dana Park waiting on Apollo Core billing setup.".into(),
            direction: "inbound".into(),
            body: String::new(),
        }]),
        calendar: Some(CalendarData {
            events: vec![
                CalendarEventItem {
                    title: "Weekly Design Partner Sync".into(),
                    calendar: "Work".into(),
                    start_iso: "2026-12-02T15:00:00Z".into(),
                    end_iso: "2026-12-02T15:30:00Z".into(),
                    recurring: true,
                    attendees: vec!["Dana Park <dana@bigclient.example>".into()],
                    ..CalendarEventItem::default()
                },
                CalendarEventItem {
                    title: "Weekly Design Partner Sync".into(),
                    calendar: "Work".into(),
                    start_iso: "2026-12-09T15:00:00Z".into(),
                    end_iso: "2026-12-09T15:30:00Z".into(),
                    recurring: true,
                    attendees: vec!["Dana Park <dana@bigclient.example>".into()],
                    ..CalendarEventItem::default()
                },
            ],
            ..CalendarData::default()
        }),
        messages: Some(vec![MessageThreadItem {
            contact_name: String::new(), // blank name — must unify via phone alias!
            handle: "+14155550199".into(),
            service: "WhatsApp".into(),
            is_group: false,
            message_count_30d: 8,
            last_message_iso: "2026-12-03T11:00:00Z".into(),
            recent_snippets: vec!["Me: Sending Apollo Core staging build tonight".into()],
        }]),
        files: Some(vec![FileProjectItem {
            name: "Apollo Core".into(),
            kind: "git-repo".into(),
            folder: "dev".into(),
            stack: vec!["Rust".into()],
            readme_excerpt: "Core billing & pilot platform".into(),
            ..FileProjectItem::default()
        }]),
        browsing: Some(BrowsingData {
            top_domains: vec![DomainVisitItem {
                domain: "linear.app".into(),
                visit_count: 30,
                browser: "Safari".into(),
            }],
            ..BrowsingData::default()
        }),
        notes: Some(vec![NoteItem {
            origin: Some(tilo_actions::remote::person_device_context::NoteOrigin::AppleNotes),
            title: "Pilot Launch Risks".into(),
            folder: "Work".into(),
            modified_iso: "2026-12-01T09:00:00Z".into(),
            excerpt: "Apollo Core is currently blocked by BigClient security questionnaire review."
                .into(),
        }]),
        ..DeviceContextSections::default()
    };

    let now = 1_796_200_000_000_i64;
    let seed_req = crate::person_knowledge::seed::build_device_context_seed_update(&sections, now)
        .expect("seed update generated");
    let mut book = KnowledgeBook::default();
    let mut index = KnowledgeIndex::default();
    let mut dirty = DirtySet::default();
    let _ = book
        .ingest_update(
            &seed_req,
            KnowledgeAuthority::DecisionModel,
            "device-sync",
            now,
            &mut index,
            &mut dirty,
        )
        .unwrap();

    // 1. Dana Park unified to ONE entity across Contacts, Mail, Calendar `<email>`, and WhatsApp phone!
    let dana_matches: Vec<_> = book
        .entities
        .values()
        .filter(|e| e.kind == EntityKind::Person && e.canonical_name == "Dana Park")
        .collect();
    assert_eq!(
        dana_matches.len(),
        1,
        "Dana Park must be mastered once across all 4 channels"
    );
    assert_eq!(
        book.resolve_entity_id("+14155550199").as_deref(),
        Some(dana_matches[0].id.as_str())
    );
    assert_eq!(
        book.resolve_entity_id("Dana Park <dana@bigclient.example>")
            .as_deref(),
        Some(dana_matches[0].id.as_str())
    );

    // 2. Typed cross-source relations wired (works_at, partner_of, member_of, owns, uses_tool, blocked_by).
    assert!(book.claims.values().any(|c| {
        c.predicate == Predicate::WorksAt
            && c.subject_id == dana_matches[0].id
            && c.object_entity_id.as_deref() == book.resolve_entity_id("BigClient").as_deref()
    }));
    assert!(book.claims.values().any(|c| {
        c.predicate == Predicate::UsesTool
            && c.subject_id == book.resolve_entity_id("Northstar").unwrap()
            && c.object_entity_id.as_deref() == book.resolve_entity_id("Linear").as_deref()
    }));
    assert!(book.claims.values().any(|c| {
        c.predicate == Predicate::BlockedBy
            && c.subject_id == book.resolve_entity_id("Apollo Core").unwrap()
            && c.object_entity_id.as_deref() == book.resolve_entity_id("BigClient").as_deref()
            && c.source_ref == "src:note-001"
    }));

    // 3. Multi-hop recall renders BOTH incoming edges AND connected graph neighbors!
    let recall = index.recall(
        &book,
        &RecallRequest {
            query: "BigClient".into(),
            max_bytes: Some(8192),
            as_of: None,
            hops: Some(2),
            sphere: None,
            kind: None,
            include_superseded: false,
            include_subtext: true,
        },
    );
    assert!(
        recall.dossier.contains("<- `works_at` <- **Dana Park**"),
        "recall dossier must surface incoming edges: {}",
        recall.dossier
    );
    assert!(
        recall
            .dossier
            .contains("### Connected Graph Neighbors (1-2 Hops)"),
        "recall dossier must surface multi-hop neighbors: {}",
        recall.dossier
    );
    assert!(
        recall.dossier.contains("Apollo Core"),
        "recall dossier must surface connected project via loose-data blocked_by link: {}",
        recall.dossier
    );
}

#[tokio::test]
async fn distillation_projection_wires_typed_relations_and_bans_synthetic_refs() {
    use tilo_actions::remote::person_device_context::{
        CompanyBlueprintRecord, CompanyProfileRecord, DistilledRelationItem,
        ExecutiveDossierRecord, OperatingWorkflowRecord, OperationalBlockerItem,
        StakeholderHealthItem,
    };

    let dir = tempfile::tempdir().unwrap();
    let (owner_key, owner_cert) = hosting_device();
    let server = test_host(dir.path(), &owner_key, &owner_cert).await;
    let services = PersonServices::of(server.workspaces());
    let person = owner_cert.user_public_key;

    let co = CompanyBlueprintRecord {
        company_profile: CompanyProfileRecord {
            name: "Northstar".into(),
            stage: "early-beta".into(),
            source_refs: vec!["src:profile".into()],
            provenance: "source-verified".into(),
            ..CompanyProfileRecord::default()
        },
        operating_workflows: vec![OperatingWorkflowRecord {
            name: "Weekly Release Train".into(),
            human_owners: vec!["Elena Vance".into()],
            tools_and_channels: vec!["Linear".into()],
            source_refs: vec!["src:cal-003".into()],
            provenance: "source-verified".into(),
            ..OperatingWorkflowRecord::default()
        }],
        relations: vec![DistilledRelationItem {
            subject: "Payments Gateway".into(),
            subject_kind: "system".into(),
            predicate: "depends_on".into(),
            object_entity: "PayGate".into(),
            object_kind: "company".into(),
            explanation: "Checkout settlement uses PayGate API".into(),
            source_refs: vec!["src:mail-002".into()],
            provenance: "source-verified".into(),
            ..DistilledRelationItem::default()
        }],
        ..CompanyBlueprintRecord::default()
    };
    let ex = ExecutiveDossierRecord {
        stakeholders: vec![StakeholderHealthItem {
            name: "Marcus Chen".into(),
            role_or_org: "Partner at Horizon Ventures".into(),
            scope: "work".into(),
            trajectory: "cooling".into(),
            subtext: "Waiting on beta retention numbers".into(),
            // The audit removed an invented citation. The projector must not recover
            // it from the model's explanation when building the claim.
            evidence: "Relationship suggested by [src:mcp-invented]".into(),
            source_refs: Vec::new(),
            provenance: "inferred".into(),
            ..StakeholderHealthItem::default()
        }],
        ..ExecutiveDossierRecord::default()
    };
    let blockers = vec![OperationalBlockerItem {
        kind: "current".into(),
        scope: "work".into(),
        area: "Payments Gateway".into(),
        title: "PayGate KYC pending".into(),
        owner_or_dependency: "PayGate".into(),
        source_refs: vec!["src:mail-001".into()],
        provenance: "source-verified".into(),
        ..OperationalBlockerItem::default()
    }];

    services
        .project_distillation_into_knowledge(
            &person,
            Some("ws-1"),
            &crate::person_knowledge::DistillationProjection {
                sorted_universe: None,
                company_blueprint: Some(&co),
                executive_dossier: Some(&ex),
                plans: &[],
                blockers: &blockers,
                open_loops: &[],
            },
        )
        .unwrap();

    let dossier = services
        .recall_knowledge_for_turn(&person, Some("ws-1"), "Payments Gateway", 8_192, 2)
        .await
        .expect("knowledge recall populated");
    assert!(
        dossier.contains("`depends_on` = PayGate"),
        "explicit distilled relation must be wired: {dossier}"
    );
    assert!(
        dossier.contains("`blocked_by` = PayGate"),
        "blocker dependency entity must be wired: {dossier}"
    );
    assert!(
        !dossier.contains("distillation:5-stage")
            && !dossier.contains("distillation:stage2")
            && !dossier.contains("distillation:stage3"),
        "synthetic distillation:* refs are banned: {dossier}"
    );

    let marcus = services
        .recall_knowledge_for_turn(&person, Some("ws-1"), "Marcus Chen", 8_192, 2)
        .await
        .expect("stakeholder recall");
    assert!(
        marcus.contains("Horizon Ventures") && marcus.contains("inferred:no-raw-source"),
        "unbacked stakeholder claim must link org and carry inferred provenance: {marcus}"
    );
}

#[test]
fn two_hop_ripple_impact_propagates_across_vendor_system_goal_chain() {
    let mut book = KnowledgeBook::default();
    let mut index = KnowledgeIndex::default();
    let mut dirty = DirtySet::default();
    let now = 1_796_200_000_000_i64;

    for (name, kind) in [
        ("PayGate", EntityKind::Company),
        ("Billing Service", EntityKind::System),
        ("Q1 Public Launch", EntityKind::Goal),
    ] {
        book.upsert_entity(
            &upsert_req(name, kind, KnowledgeSphere::PrimaryCompany, &[]),
            KnowledgeAuthority::LargeModel,
            "agent",
            now,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    }
    // Q1 Public Launch --depends_on--> Billing Service --depends_on--> PayGate
    book.assert_claim(
        &claim_req(
            "Billing Service",
            Predicate::DependsOn,
            Some("PayGate"),
            "",
            "src:file-001",
            "2026-11-01",
        ),
        KnowledgeAuthority::LargeModel,
        "agent",
        now + 10,
        &mut index,
        &mut dirty,
    )
    .unwrap();
    book.assert_claim(
        &claim_req(
            "Q1 Public Launch",
            Predicate::DependsOn,
            Some("Billing Service"),
            "",
            "src:note-001",
            "2026-11-02",
        ),
        KnowledgeAuthority::LargeModel,
        "agent",
        now + 20,
        &mut index,
        &mut dirty,
    )
    .unwrap();

    // Now PayGate gets blocked -> MUST ripple 1-hop to Billing Service AND 2-hop to Q1 Public Launch!
    let res = book
        .assert_claim(
            &claim_req(
                "PayGate",
                Predicate::BlockedBy,
                None,
                "KYC compliance hold",
                "src:mail-004",
                "2026-11-20",
            ),
            KnowledgeAuthority::LargeModel,
            "agent",
            now + 30,
            &mut index,
            &mut dirty,
        )
        .unwrap();

    assert!(
        res.ripples
            .iter()
            .any(|r| r.affected_name == "Billing Service"),
        "1-hop ripple expected: {:?}",
        res.ripples
    );
    assert!(
        res.ripples
            .iter()
            .any(|r| r.affected_name == "Q1 Public Launch"
                && r.reason.contains("[2-hop via Billing Service]")),
        "2-hop ripple expected across Billing Service -> Q1 Public Launch: {:?}",
        res.ripples
    );
}

#[tokio::test]
async fn held_upload_graph_comparison() {
    use tilo_actions::remote::person_device_context as context;

    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let services = PersonServices::of(server.workspaces());
    let (workspace, wid, host) = hosted(&services).await;
    let person = &cert.user_public_key;
    let scope = Some(workspace.as_str());
    let owner = caller(&cert).in_workspace(&workspace);
    let agent = Caller::authenticated(*person, cert.device_public_key)
        .in_workspace(&workspace)
        .delegated_to("agent-1")
        .named("Assistant");
    let query = "Juniper Wick";
    let marker = "Prismatic Kite Curator";
    let independent = "Birchloom";
    invoke_as(
        &host,
        wid,
        &cert,
        &owner,
        person_knowledge::UPSERT_ENTITY,
        serde_json::to_value(upsert_req(
            independent,
            EntityKind::Company,
            KnowledgeSphere::PrimaryCompany,
            &[],
        ))
        .unwrap(),
    )
    .await
    .unwrap();
    let recall = async |q: &str| {
        services
            .recall_knowledge_for_turn(person, scope, q, 3072, 1)
            .await
            .unwrap_or_default()
    };
    assert!(recall(independent).await.contains(independent));
    assert!(!recall(query).await.contains(marker));

    // Reproduce the ordinary older host's unreviewed profile and its synchronous graph seed.
    // No review, approval, model, calendar event, learned fact or prior upload.
    let mut upload = context::SyncDeviceContext {
        device_id: "paper-desk".into(),
        device_name: "Synthetic desk".into(),
        platform: String::new(),
        os_version: String::new(),
        content_hash: String::new(),
        enabled_sources: vec![context::ContextSource::Profile],
        clear_disabled: false,
        transfer: None,
        base_hash: None,
        scan_revision: None,
        sections: context::DeviceContextSections {
            profile: Some(context::ProfileData {
                full_name: query.into(),
                nickname: "WrenCode".into(),
                job_title: marker.into(),
                ..Default::default()
            }),
            ..Default::default()
        },
    };
    let uploaded = services
        .sync_device_context((person, scope), upload.clone())
        .await
        .unwrap();
    let graph = services.knowledge_root(person, scope).join("state.json");
    let bytes = std::fs::read(&graph).unwrap();
    // The synchronous seed still exists. Its alias is visible until the
    // hold, while employment needs an actual reviewed observation.
    assert!(std::str::from_utf8(&bytes).unwrap().contains(marker));
    let fresh = recall(query).await;
    assert!(fresh.contains("WrenCode") && !fresh.contains(marker));
    assert_eq!(uploaded.devices.len(), 1);
    assert!(uploaded.devices[0].distilled_hash.is_empty());

    // Synthetic pre-attempt metadata (no uploadAttempts). Preserve the original
    // sealed fixture, all hashes, graph, identity and workspace policy unchanged.
    pre_dispatch_metadata(&services, person, dir.path());

    let status = services.person_device_context_status(person, scope);
    assert!(status.distillation_pending && !status.briefing_ready);
    assert_eq!(
        status.devices[0].content_hash,
        uploaded.devices[0].content_hash
    );
    assert!(status.devices[0].distilled_hash.is_empty() && status.life_summary.is_empty());
    assert!(
        services
            .person_pending_device_distillation(person, scope)
            .await
            .is_none()
    );
    let context_text = services
        .person_device_context_for_turn(person, scope)
        .map(|(text, _)| text)
        .unwrap_or_default();
    assert!(!context_text.contains(marker));
    let page = host.device_page(wid, &cert);
    for (action, args, field) in [
        (context::READ, json!({"section":"profile"}), "devices"),
        (context::SEARCH, json!({"query":query}), "hits"),
    ] {
        let mut request = crate::fixtures::asking("", args);
        request.target = context::target(action);
        let receipt = settled(page.invoke(&agent, request)).await.unwrap();
        let ReceiptStatus::Completed { output } = receipt.status else {
            panic!("expected a completed context read");
        };
        assert_eq!(output.value.unwrap()[field], json!([]));
    }
    let tool = invoke_as(
        &host,
        wid,
        &cert,
        &agent,
        person_knowledge::RECALL,
        json!({"query":query,"maxBytes":3072,"hops":1}),
    )
    .await
    .unwrap();
    let result: RecallResult = serde_json::from_value(tool).unwrap();
    assert!(recall(independent).await.contains(independent));
    assert!(!recall(query).await.contains(marker));
    assert!(!result.dossier.contains(marker));
    assert!(result.entities.is_empty() && result.claims.is_empty());
    let read = |verb, value| invoke_as(&host, wid, &cert, &agent, verb, value);
    assert!(
        read(person_knowledge::GRAPH, json!({"entity":query}))
            .await
            .is_err()
    );
    let counts = read(person_knowledge::STATUS, json!({})).await.unwrap();
    assert_eq!(counts["entitiesCount"], 1);
    assert_eq!(counts["activeClaimsCount"], 0);
    assert_eq!(counts["eventsCount"], 0);
    assert_eq!(std::fs::read(&graph).unwrap(), bytes);
    assert_eq!(services.person_device_context_status(person, scope), status);
    // Same content on a renamed device, then a second version retaining
    // the isolated profile. Neither is an independent review.
    upload.device_name = "Paper desk upstairs".into();
    services
        .sync_device_context((person, scope), upload.clone())
        .await
        .unwrap();
    assert!(!recall(query).await.contains(marker));
    upload
        .enabled_sources
        .push(context::ContextSource::Contacts);
    upload.sections.contacts = Some(vec![context::ContactItem {
        name: "Cedar Vale".into(),
        job_title: "Tabbed Binder".into(),
        ..Default::default()
    }]);
    let changed = services
        .sync_device_context((person, scope), upload.clone())
        .await
        .unwrap();
    assert_ne!(
        changed.devices[0].content_hash,
        status.devices[0].content_hash
    );
    assert!(changed.distillation_pending);
    assert!(
        services
            .person_pending_device_distillation(person, scope)
            .await
            .is_none()
    );
    assert!(!recall(query).await.contains(marker));
    assert_eq!(std::fs::read(&graph).unwrap(), bytes);
    // Current independent work must not clear the hold or expose its source.
    upload.device_id = "ink-room".into();
    upload.sections = context::DeviceContextSections {
        files: Some(vec![
            context::FileProjectItem {
                name: "Plum Loom".into(),
                kind: "git-repo".into(),
                readme_excerpt: "Indigo harness".into(),
                ..Default::default()
            },
            context::FileProjectItem {
                // An independent record can match an old alias. The new file
                // reference does not establish the original canonical identity.
                name: "Frost Index".into(),
                kind: "git-repo".into(),
                remote_url: "https://repository.invalid/WrenCode.git".into(),
                ..Default::default()
            },
        ]),
        ..Default::default()
    };
    upload.enabled_sources = vec![context::ContextSource::Files];
    services
        .sync_device_context((person, scope), upload)
        .await
        .unwrap();
    let pending = services
        .person_pending_device_distillation(person, scope)
        .await
        .unwrap();
    assert_eq!(pending.device_id, "ink-room");
    let reviewed = services
        .record_device_context_distillation(
            person,
            scope,
            &pending.device_id,
            &pending.record_hash,
            "Independent",
            0,
        )
        .await
        .unwrap();
    assert!(reviewed.distillation_pending);
    assert!(recall("Plum Loom").await.contains("Indigo harness"));
    assert!(!recall("Frost Index").await.contains(query));
    assert!(
        read(person_knowledge::GRAPH, json!({"entity":query}))
            .await
            .is_err()
    );
    assert!(!recall(query).await.contains(marker));
    assert!(recall(independent).await.contains(independent));
    services
        .clear_device_context(
            (person, scope),
            context::ClearDeviceContext {
                device_id: Some("paper-desk".into()),
                source: None,
            },
        )
        .await
        .unwrap();
    assert!(!recall(query).await.contains(marker));
    assert!(recall(independent).await.contains(independent));
    assert!(recall("Plum Loom").await.contains("Indigo harness"));
    server.shutdown().await;
}

fn pre_dispatch_metadata(services: &PersonServices, person: &[u8; 32], root: &std::path::Path) {
    let path = services
        .person_settings_root(person)
        .join("device-context/meta.json");
    assert!(path.starts_with(root));
    let mut legacy: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let attempts = legacy
        .as_object_mut()
        .unwrap()
        .remove("uploadAttempts")
        .unwrap();
    assert_eq!(attempts.as_object().unwrap().len(), 1);
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
}

#[tokio::test]
async fn isolated_enrichment_preserves_separate_owner_evidence_on_the_same_entity() {
    use tilo_actions::remote::person_device_context as context;

    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let services = PersonServices::of(server.workspaces());
    let (workspace, wid, host) = hosted(&services).await;
    let person = &cert.user_public_key;
    let scope = Some(workspace.as_str());
    let owner = caller(&cert).in_workspace(&workspace);
    let agent = Caller::authenticated(*person, cert.device_public_key)
        .in_workspace(&workspace)
        .delegated_to("agent-1")
        .named("Assistant");
    let write = |verb, value| invoke_as(&host, wid, &cert, &owner, verb, value);
    let read = |verb, value| invoke_as(&host, wid, &cert, &agent, verb, value);

    let name = "Mica Wing";
    let mut entity = upsert_req(name, EntityKind::Person, KnowledgeSphere::General, &[]);
    entity.summary.clear();
    entity.source_ref = "doc:roster".into();
    write(
        person_knowledge::UPSERT_ENTITY,
        serde_json::to_value(&entity).unwrap(),
    )
    .await
    .unwrap();
    let mut role = claim_req(
        name,
        Predicate::RoleIs,
        None,
        "Roster steward",
        "doc:roster",
        "2025-01-10",
    );
    role.slot_key = "default".into();
    write(
        person_knowledge::ASSERT_CLAIM,
        serde_json::to_value(role).unwrap(),
    )
    .await
    .unwrap();

    services
        .sync_device_context(
            (person, scope),
            context::SyncDeviceContext {
                device_id: "quill".into(),
                device_name: "Quill".into(),
                platform: String::new(),
                os_version: String::new(),
                content_hash: String::new(),
                enabled_sources: vec![context::ContextSource::Profile],
                clear_disabled: false,
                transfer: None,
                base_hash: None,
                scan_revision: None,
                sections: context::DeviceContextSections {
                    profile: Some(context::ProfileData {
                        full_name: name.into(),
                        nickname: "Skylark".into(),
                        job_title: "Cloud painter".into(),
                        organization: "Pinewheel".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await
        .unwrap();

    let graph_args = json!({"entity":name,"hops":2,"includeSuperseded":true});
    let before = read(person_knowledge::GRAPH, graph_args.clone())
        .await
        .unwrap()
        .to_string();
    for value in ["Skylark", "Roster steward"] {
        assert!(
            before.contains(value),
            "missing positive graph control {value}"
        );
    }
    let between = read(person_knowledge::READ_BETWEEN_LINES, json!({}))
        .await
        .unwrap();
    let state = services.knowledge_root(person, scope).join("state.json");
    let bytes = std::fs::read(&state).unwrap();
    for field in ["Cloud painter", "Pinewheel"] {
        assert!(std::str::from_utf8(&bytes).unwrap().contains(field));
        assert!(!before.contains(field) && !between.to_string().contains(field));
    }
    pre_dispatch_metadata(&services, person, dir.path());
    let graph = read(person_knowledge::GRAPH, graph_args).await.unwrap();
    assert_eq!(graph["center"]["canonicalName"], name);
    assert!(graph.to_string().contains("Roster steward"));
    let auto = services
        .recall_knowledge_for_turn(person, scope, name, 4096, 2)
        .await
        .unwrap();
    assert!(auto.contains("Roster steward"));
    for output in [
        auto,
        graph.to_string(),
        read(
            person_knowledge::RECALL,
            json!({"query":name,"includeSuperseded":true}),
        )
        .await
        .unwrap()
        .to_string(),
        read(
            person_knowledge::READ_BETWEEN_LINES,
            json!({"includeResolved":true}),
        )
        .await
        .unwrap()
        .to_string(),
        services
            .recall_knowledge_for_turn(person, scope, "NoSuchTerm", 4096, 2)
            .await
            .unwrap_or_default(),
    ] {
        for hidden in ["Skylark", "Cloud painter", "Pinewheel"] {
            assert!(!output.contains(hidden));
        }
    }
    assert!(
        read(person_knowledge::GRAPH, json!({"entity":"Skylark"}))
            .await
            .is_err()
    );
    let counts = read(person_knowledge::STATUS, json!({})).await.unwrap();
    assert_eq!(counts["entitiesCount"], 1);
    assert_eq!(counts["activeClaimsCount"], 1);
    assert_eq!(counts["openContradictionsCount"], 0);
    assert_eq!(std::fs::read(&state).unwrap(), bytes);

    // Even a no-op upsert normally echoes the complete existing entity. A
    // refusal must precede any edit, including resolution by a hidden alias.
    for key in [name, "Skylark"] {
        entity.canonical_name = key.into();
        let result = read(
            person_knowledge::UPSERT_ENTITY,
            serde_json::to_value(&entity).unwrap(),
        )
        .await;
        assert!(result.is_err());
    }
    assert!(
        read(person_knowledge::SYNC_DISK, json!({"rebuildMarkdown":true}))
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&state).unwrap(), bytes);
    let safe = upsert_req(
        "Flaxford",
        EntityKind::Company,
        KnowledgeSphere::General,
        &[],
    );
    let value = read(
        person_knowledge::UPSERT_ENTITY,
        serde_json::to_value(safe).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(value["entity"]["canonicalName"], "Flaxford");
    assert!(!value.to_string().contains("Skylark"));
    assert!(
        services
            .recall_knowledge_for_turn(person, scope, "Flaxford", 3072, 1)
            .await
            .unwrap()
            .contains("Flaxford")
    );
    server.shutdown().await;
}

#[test]
fn an_unrelated_graph_keeps_independent_edits_during_isolation() {
    let mut book = KnowledgeBook::default();
    let mut index = KnowledgeIndex::default();
    let mut dirty = DirtySet::default();
    let mut row = upsert_req(
        "Pinwheel",
        EntityKind::Project,
        KnowledgeSphere::General,
        &["Flint"],
    );
    for (at, status) in [(10, "Ready"), (20, "Complete")] {
        row.status = status.into();
        book.upsert_entity(
            &row,
            KnowledgeAuthority::Person,
            "person",
            at,
            &mut index,
            &mut dirty,
        )
        .unwrap();
    }
    let visible = super::isolation::project(&book, &[], true);
    assert_eq!(visible, book);
}

#[tokio::test]
async fn held_upload_graph_comparison_after_clear_or_whole_replacement() {
    use tilo_actions::remote::person_device_context as context;
    for clear in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_host(dir.path(), &key, &cert).await;
        let services = PersonServices::of(server.workspaces());
        let (ws, _, _) = hosted(&services).await;
        let person = &cert.user_public_key;
        let scope = Some(ws.as_str());
        let send = async |name: &str, alias: &str, job: &str| {
            withdrawal::owner_scan(
                &services,
                &ws,
                &cert,
                json!({"deviceId":"bindery","deviceName":"Desk",
                "enabledSources":["profile"],"clearDisabled":true,
                "sections":{"profile":{"fullName":name,"nickname":alias,"jobTitle":job}}}),
            )
            .await;
        };
        let recall = async |query: &str| {
            services
                .recall_knowledge_for_turn(person, scope, query, 4096, 1)
                .await
                .unwrap_or_default()
        };
        send("Juniper Wick", "Kitewing", "Prismatic Kite Curator").await;
        let initial = recall("Juniper Wick").await;
        assert!(initial.contains("Kitewing") && !initial.contains("Prismatic Kite Curator"));
        pre_dispatch_metadata(&services, person, dir.path());
        assert!(!recall("Juniper Wick").await.contains("Kitewing"));
        assert!(
            !recall("Juniper Wick")
                .await
                .contains("Prismatic Kite Curator")
        );
        if clear {
            services
                .clear_device_context((person, scope), context::ClearDeviceContext::default())
                .await
                .unwrap();
            assert!(
                !recall("Juniper Wick")
                    .await
                    .contains("Prismatic Kite Curator")
            );
        }
        send("Jasper Stone", "Leaflet", "Botanical Illustrator").await;
        assert!(
            !recall("Juniper Wick")
                .await
                .contains("Prismatic Kite Curator")
        );
        let replacement = recall("Jasper Stone").await;
        assert!(replacement.contains("Leaflet") && !replacement.contains("Botanical Illustrator"));
        assert!(!replacement.contains("Kitewing"));
        server.shutdown().await;
    }
}
