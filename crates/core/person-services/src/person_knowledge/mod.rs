//! Controlled, folder-backed, bi-temporal knowledge graph (`so.tilo.assistant` / `assistant.knowledge`).
//!
//! Persists JSON state and a dirty-file-only Markdown mirror under
//! `person_settings_root(person)/knowledge/<workspace>/` with an incremental in-memory BM25 +
//! alias + 1-2-hop typed adjacency index.

pub mod index;
pub mod markdown;
pub mod model;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tilo_actions::remote::person_device_context::{
    CompanyBlueprintRecord, ExecutiveDossierRecord, OpenLoopItem, OperationalBlockerItem,
    Stage2SortSummaryRecord, StrategicPlanItem,
};
use tilo_actions::remote::person_knowledge::{
    self, AssertClaimRequest, ConfidenceLevel, ConfirmRequest, DefineConceptRequest, EntityKind,
    EpistemicKind, GraphRequest, IngestUpdateRequest, KnowledgeAuthority, KnowledgeSphere,
    MergeEntitiesRequest, Predicate, ReadBetweenLinesRequest, RecallRequest, SupersedeClaimRequest,
    SyncDiskRequest, UpdateEventKind, UpsertEntityRequest,
};
use tilo_actions::remote::{ActionCallError, Caller, CatalogueRow, InvokeRequest};
use tilo_lock::MutexRecover as _;

use self::index::KnowledgeIndex;
use self::model::{DirtySet, KnowledgeBook, clean_one_line, fold_key, slugify};
use crate::PersonServices;
use crate::person_caller::{CallerAuth, PersonCaller, argument_or_default};
use crate::person_doc_store::{read_json_bounded, write_json_bounded};
use crate::person_settings::{answer, argument};

const MAX_KNOWLEDGE_STATE_BYTES: u64 = 16 * 1024 * 1024;
const ERR_STATE_TOO_LARGE: &str = "knowledge graph state exceeds storage limit";
const DEFAULT_WORKSPACE_SLOT: &str = "_default";

struct CachedKnowledge {
    book: KnowledgeBook,
    index: KnowledgeIndex,
}

type KnowledgeSlotMap = HashMap<([u8; 32], String), Arc<Mutex<CachedKnowledge>>>;

#[derive(Default)]
pub(crate) struct KnowledgeCache {
    slots: Mutex<KnowledgeSlotMap>,
}

impl KnowledgeCache {
    fn loaded_slot(
        &self,
        person: &[u8; 32],
        ws_key: &str,
        state_path: &std::path::Path,
    ) -> Arc<Mutex<CachedKnowledge>> {
        let mut map = self.slots.lock_recover();
        if let Some(existing) = map.get(&(*person, ws_key.to_owned())) {
            return Arc::clone(existing);
        }
        let book = match read_json_bounded::<KnowledgeBook>(
            state_path,
            MAX_KNOWLEDGE_STATE_BYTES,
            ERR_STATE_TOO_LARGE,
        ) {
            Ok(Some(b)) => b,
            Ok(None) => KnowledgeBook::default(),
            Err(error) => {
                tracing::warn!(%error, "knowledge state could not be read; starting empty");
                KnowledgeBook::default()
            }
        };
        let index = KnowledgeIndex::build(&book);
        let slot = Arc::new(Mutex::new(CachedKnowledge { book, index }));
        map.insert((*person, ws_key.to_owned()), Arc::clone(&slot));
        slot
    }
}

fn safe_workspace_dir(workspace: Option<&str>) -> String {
    let raw = workspace.map_or("", str::trim);
    if raw.is_empty() {
        return DEFAULT_WORKSPACE_SLOT.to_owned();
    }
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(80)
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        DEFAULT_WORKSPACE_SLOT.to_owned()
    } else {
        clean
    }
}

fn now_ms() -> i64 {
    i64::try_from(tilo_clock::unix_now_ms()).unwrap_or(i64::MAX)
}

fn sphere_or(raw: &str, fallback: KnowledgeSphere) -> KnowledgeSphere {
    if raw.trim().is_empty() {
        return fallback;
    }
    if let Some(v) = KnowledgeSphere::parse(raw) {
        v
    } else {
        tracing::warn!(%raw, "distillation emitted unknown knowledge sphere; using fallback");
        fallback
    }
}

fn confidence_or(raw: &str, fallback: ConfidenceLevel) -> ConfidenceLevel {
    if raw.trim().is_empty() {
        return fallback;
    }
    if let Some(v) = ConfidenceLevel::parse(raw) {
        v
    } else {
        tracing::warn!(%raw, "distillation emitted unknown confidence level; using fallback");
        fallback
    }
}

fn caller_may_knowledge(who: &PersonCaller, action: &str) -> bool {
    let agent_ok = matches!(
        action,
        person_knowledge::STATUS
            | person_knowledge::RECALL
            | person_knowledge::GRAPH
            | person_knowledge::READ_BETWEEN_LINES
            | person_knowledge::DEFINE_CONCEPT
            | person_knowledge::UPSERT_ENTITY
            | person_knowledge::MERGE_ENTITIES
            | person_knowledge::ASSERT_CLAIM
            | person_knowledge::SUPERSEDE_CLAIM
            | person_knowledge::INGEST_UPDATE
            | person_knowledge::SYNC_DISK
    );
    match who {
        PersonCaller::Person { .. } => agent_ok || action == person_knowledge::CONFIRM,
        PersonCaller::Agent { own: true, .. } => agent_ok,
        PersonCaller::Agent { own: false, .. } => false,
    }
}

/// Optional slices projected from the 5-stage distillation pipeline into `assistant.knowledge`.
#[derive(Clone, Debug, Default)]
pub struct DistillationProjection<'a> {
    pub sorted_universe: Option<&'a Stage2SortSummaryRecord>,
    pub company_blueprint: Option<&'a CompanyBlueprintRecord>,
    pub executive_dossier: Option<&'a ExecutiveDossierRecord>,
    pub plans: &'a [StrategicPlanItem],
    pub blockers: &'a [OperationalBlockerItem],
    pub open_loops: &'a [OpenLoopItem],
}

impl PersonServices {
    #[must_use]
    pub fn knowledge_root(&self, person: &[u8; 32], workspace: Option<&str>) -> PathBuf {
        self.person_settings_root(person)
            .join("knowledge")
            .join(safe_workspace_dir(workspace))
    }

    fn with_knowledge_read<R>(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        f: impl FnOnce(&KnowledgeBook, &KnowledgeIndex, &PathBuf) -> R,
    ) -> R {
        let ws_key = safe_workspace_dir(workspace);
        let root = self.knowledge_root(person, workspace);
        let state_path = root.join("state.json");
        let slot = self
            .inner
            .knowledge
            .loaded_slot(person, &ws_key, &state_path);
        let guard = slot.lock_recover();
        f(&guard.book, &guard.index, &root)
    }

    fn with_knowledge_write<R>(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        f: impl FnOnce(&mut KnowledgeBook, &mut KnowledgeIndex, &PathBuf) -> Result<(R, bool), String>,
    ) -> Result<R, String> {
        let ws_key = safe_workspace_dir(workspace);
        let root = self.knowledge_root(person, workspace);
        let state_path = root.join("state.json");
        let slot = self
            .inner
            .knowledge
            .loaded_slot(person, &ws_key, &state_path);
        let mut guard = slot.lock_recover();
        let CachedKnowledge { book, index } = &mut *guard;
        let (out, changed) = f(book, index, &root)?;
        if changed {
            write_json_bounded(
                &state_path,
                book,
                MAX_KNOWLEDGE_STATE_BYTES,
                ERR_STATE_TOO_LARGE,
            )?;
        }
        drop(guard);
        Ok(out)
    }

    /// Zero-LLM-token fast recall for live turns: returns `None` when the knowledge graph is empty
    /// or has no relevant matches/open tensions.
    #[must_use]
    pub fn recall_knowledge_for_turn(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        query: &str,
        max_bytes: usize,
        hops: u8,
    ) -> Option<String> {
        self.with_knowledge_read(person, workspace, |book, index, _| {
            if book.concepts.is_empty() && book.entities.is_empty() {
                return None;
            }
            let req = RecallRequest {
                query: query.to_owned(),
                max_bytes: Some(u32::try_from(max_bytes).unwrap_or(3_072)),
                as_of: None,
                hops: Some(hops),
                sphere: None,
                kind: None,
                include_superseded: false,
                include_subtext: true,
            };
            let res = index.recall(book, &req);
            if !res.dossier.trim().is_empty() {
                return Some(res.dossier);
            }
            // If query has no direct token hit, surface open high-signal tensions when present.
            let sub = book.read_between_lines(&ReadBetweenLinesRequest::default(), index);
            if sub.contradictions.is_empty() {
                return None;
            }
            let mut lines = vec!["## Controlled Knowledge Graph — Open Tensions".to_owned()];
            for ctr in sub.contradictions.iter().take(4) {
                lines.push(format!("- [{}] {}", ctr.kind.as_str(), ctr.headline));
            }
            Some(tilo_actions::remote::person_device_context::truncate_utf8(
                &lines.join("\n"),
                max_bytes,
            ))
        })
    }

    /// Idempotently projects 5-stage distillation outputs into `assistant.knowledge` at
    /// `KnowledgeAuthority::LargeModel` so `Person`-confirmed records are never overwritten.
    #[allow(
        clippy::too_many_lines,
        reason = "projects structured stage 2-5 distillation records into mastered entities and claims"
    )]
    pub fn project_distillation_into_knowledge(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        proj: &DistillationProjection<'_>,
    ) -> Result<(), String> {
        let mut req = IngestUpdateRequest {
            kind: UpdateEventKind::Distillation,
            title: "Distillation world-model projection".to_owned(),
            summary: "Projected mastered entities, company architecture, goals, stakeholders, subtext, plans, blockers, and open loops from 5-stage distillation.".to_owned(),
            source_ref: "distillation:5-stage".to_owned(),
            at_date: model::today_iso(now_ms()),
            concepts: Vec::new(),
            entities: Vec::new(),
            supersede: Vec::new(),
            claims: Vec::new(),
        };

        let mut seen_entities: BTreeMap<String, usize> = BTreeMap::new();
        let add_entity = |entities: &mut Vec<UpsertEntityRequest>,
                          seen: &mut BTreeMap<String, usize>,
                          name: &str,
                          kind: EntityKind,
                          sphere: KnowledgeSphere,
                          summary: &str,
                          status: &str,
                          source_ref: &str| {
            let clean = clean_one_line(name, 140);
            let fk = fold_key(&clean);
            if clean.is_empty() || fk.is_empty() {
                return None;
            }
            if let std::collections::btree_map::Entry::Vacant(e) = seen.entry(fk) {
                let idx = entities.len();
                e.insert(idx);
                entities.push(UpsertEntityRequest {
                    canonical_name: clean.clone(),
                    kind,
                    sphere,
                    aliases: Vec::new(),
                    summary: clean_one_line(summary, 300),
                    status: clean_one_line(status, 64),
                    attributes: BTreeMap::new(),
                    source_ref: if source_ref.trim().is_empty() {
                        "distillation:5-stage".to_owned()
                    } else {
                        clean_one_line(source_ref, 180)
                    },
                    authority: Some(KnowledgeAuthority::LargeModel),
                });
            }
            Some(clean)
        };

        let push_claim = |claims: &mut Vec<AssertClaimRequest>,
                          subject: String,
                          predicate: Predicate,
                          object_entity: Option<String>,
                          object_literal: String,
                          slot_key: String,
                          epistemic: EpistemicKind,
                          confidence: ConfidenceLevel,
                          source_ref: String,
                          explanation: String| {
            if subject.is_empty() || (object_entity.is_none() && object_literal.trim().is_empty()) {
                return;
            }
            claims.push(AssertClaimRequest {
                subject,
                predicate,
                object_entity,
                object_literal,
                slot_key,
                explanation,
                epistemic,
                confidence,
                blind_spots: String::new(),
                source_ref: if source_ref.trim().is_empty() {
                    "distillation:5-stage".to_owned()
                } else {
                    source_ref
                },
                excerpt: String::new(),
                valid_from: String::new(),
                authority: Some(KnowledgeAuthority::LargeModel),
            });
        };

        // Stage 2 sorted universe
        if let Some(s2) = proj.sorted_universe {
            for ent in &s2.entities {
                let sphere = sphere_or(&ent.sphere, KnowledgeSphere::General);
                let _ = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &ent.name,
                    EntityKind::Company,
                    sphere,
                    &ent.summary,
                    "",
                    &ent.evidence,
                );
            }
            for person_item in &s2.sorted_people {
                let sphere = sphere_or(&person_item.sphere, KnowledgeSphere::General);
                if let Some(pname) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &person_item.name,
                    EntityKind::Person,
                    sphere,
                    &person_item.verified_role,
                    "",
                    &person_item.evidence,
                ) {
                    if !person_item.verified_role.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            pname.clone(),
                            Predicate::RoleIs,
                            None,
                            person_item.verified_role.clone(),
                            "default".to_owned(),
                            EpistemicKind::Observed,
                            ConfidenceLevel::Medium,
                            person_item.evidence.clone(),
                            String::new(),
                        );
                    }
                    if let Some(org) = add_entity(
                        &mut req.entities,
                        &mut seen_entities,
                        &person_item.entity,
                        EntityKind::Company,
                        sphere,
                        "",
                        "",
                        &person_item.evidence,
                    ) {
                        push_claim(
                            &mut req.claims,
                            pname,
                            Predicate::WorksAt,
                            Some(org),
                            String::new(),
                            "primary-org".to_owned(),
                            EpistemicKind::Observed,
                            ConfidenceLevel::Medium,
                            person_item.evidence.clone(),
                            String::new(),
                        );
                    }
                }
            }
            for project in &s2.sorted_projects {
                let sphere = sphere_or(&project.sphere, KnowledgeSphere::PrimaryCompany);
                if let Some(proj_name) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &project.name,
                    EntityKind::Project,
                    sphere,
                    &project.summary,
                    &project.stage,
                    "distillation:stage2-projects",
                ) && !project.stage.trim().is_empty()
                {
                    push_claim(
                        &mut req.claims,
                        proj_name,
                        Predicate::StatusIs,
                        None,
                        project.stage.clone(),
                        "default".to_owned(),
                        EpistemicKind::Observed,
                        ConfidenceLevel::Medium,
                        "distillation:stage2-projects".to_owned(),
                        project.summary.clone(),
                    );
                }
            }
        }

        // Stage 3 company blueprint
        let mut primary_company_name: Option<String> = None;
        if let Some(co) = proj.company_blueprint {
            if let Some(cname) = add_entity(
                &mut req.entities,
                &mut seen_entities,
                &co.company_profile.name,
                EntityKind::Company,
                KnowledgeSphere::PrimaryCompany,
                &co.company_profile.mission_and_product,
                &co.company_profile.stage,
                "distillation:stage3-company",
            ) {
                primary_company_name = Some(cname.clone());
                if !co.company_profile.stage.trim().is_empty() {
                    push_claim(
                        &mut req.claims,
                        cname.clone(),
                        Predicate::StatusIs,
                        None,
                        co.company_profile.stage.clone(),
                        "default".to_owned(),
                        EpistemicKind::Observed,
                        ConfidenceLevel::High,
                        "distillation:stage3-company".to_owned(),
                        co.company_profile.business_model.clone(),
                    );
                }
                for tool in co.company_profile.core_systems_and_tools.iter().take(16) {
                    if let Some(tname) = add_entity(
                        &mut req.entities,
                        &mut seen_entities,
                        tool,
                        EntityKind::System,
                        KnowledgeSphere::PrimaryCompany,
                        "",
                        "",
                        "distillation:stage3-company",
                    ) {
                        push_claim(
                            &mut req.claims,
                            cname.clone(),
                            Predicate::UsesTool,
                            Some(tname),
                            String::new(),
                            format!("tool-{}", slugify(tool)),
                            EpistemicKind::Observed,
                            ConfidenceLevel::Medium,
                            "distillation:stage3-company".to_owned(),
                            String::new(),
                        );
                    }
                }
            }

            for member in &co.org_members {
                if let Some(mname) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &member.name,
                    EntityKind::Person,
                    KnowledgeSphere::PrimaryCompany,
                    &member.role,
                    "",
                    &member.evidence,
                ) {
                    if !member.role.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            mname.clone(),
                            Predicate::RoleIs,
                            None,
                            member.role.clone(),
                            "default".to_owned(),
                            EpistemicKind::Observed,
                            ConfidenceLevel::High,
                            member.evidence.clone(),
                            member.department.clone(),
                        );
                    }
                    if let Some(ref cname) = primary_company_name {
                        push_claim(
                            &mut req.claims,
                            mname.clone(),
                            Predicate::WorksAt,
                            Some(cname.clone()),
                            String::new(),
                            "primary-org".to_owned(),
                            EpistemicKind::Observed,
                            ConfidenceLevel::High,
                            member.evidence.clone(),
                            String::new(),
                        );
                    }
                    for sys in member.owned_systems_or_repos.iter().take(6) {
                        if let Some(sname) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            sys,
                            EntityKind::System,
                            KnowledgeSphere::PrimaryCompany,
                            "",
                            "",
                            &member.evidence,
                        ) {
                            push_claim(
                                &mut req.claims,
                                mname.clone(),
                                Predicate::Owns,
                                Some(sname),
                                String::new(),
                                format!("owns-{}", slugify(sys)),
                                EpistemicKind::Observed,
                                ConfidenceLevel::Medium,
                                member.evidence.clone(),
                                String::new(),
                            );
                        }
                    }
                }
            }

            for goal in &co.company_goals {
                if let Some(gname) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &goal.title,
                    EntityKind::Goal,
                    KnowledgeSphere::PrimaryCompany,
                    &goal.target_metric_or_deliverable,
                    &goal.status,
                    &goal.evidence,
                ) {
                    if !goal.status.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            gname.clone(),
                            Predicate::StatusIs,
                            None,
                            goal.status.clone(),
                            "default".to_owned(),
                            EpistemicKind::Observed,
                            ConfidenceLevel::Medium,
                            goal.evidence.clone(),
                            String::new(),
                        );
                    }
                    if !goal.target_date_iso.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            gname.clone(),
                            Predicate::Targets,
                            None,
                            goal.target_date_iso.clone(),
                            "default".to_owned(),
                            EpistemicKind::Observed,
                            ConfidenceLevel::Medium,
                            goal.evidence.clone(),
                            goal.target_metric_or_deliverable.clone(),
                        );
                    }
                    if !goal.human_owner.trim().is_empty()
                        && !goal.human_owner.eq_ignore_ascii_case("unowned")
                        && let Some(owner) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            &goal.human_owner,
                            EntityKind::Person,
                            KnowledgeSphere::PrimaryCompany,
                            "",
                            "",
                            &goal.evidence,
                        )
                    {
                        push_claim(
                            &mut req.claims,
                            owner,
                            Predicate::Owns,
                            Some(gname),
                            String::new(),
                            format!("goal-{}", slugify(&goal.title)),
                            EpistemicKind::Observed,
                            ConfidenceLevel::Medium,
                            goal.evidence.clone(),
                            String::new(),
                        );
                    }
                }
            }

            for wf in &co.operating_workflows {
                let _ = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &wf.name,
                    EntityKind::Workflow,
                    KnowledgeSphere::PrimaryCompany,
                    &wf.how_it_works_now,
                    "",
                    &wf.evidence,
                );
            }
        }

        // Stage 4/5 Executive Dossier (stakeholders, chairman subtext, delegations)
        if let Some(ex) = proj.executive_dossier {
            for st in &ex.stakeholders {
                let sphere = sphere_or(&st.scope, KnowledgeSphere::External);
                let src = st
                    .source_refs
                    .first()
                    .cloned()
                    .unwrap_or_else(|| st.evidence.clone());
                if let Some(sname) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &st.name,
                    EntityKind::Person,
                    sphere,
                    &st.role_or_org,
                    &st.trajectory,
                    &src,
                ) {
                    if !st.trajectory.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            sname.clone(),
                            Predicate::TrajectoryIs,
                            None,
                            st.trajectory.clone(),
                            "default".to_owned(),
                            EpistemicKind::Observed,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            st.evidence.clone(),
                        );
                    }
                    if !st.subtext.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            sname,
                            Predicate::SubtextIs,
                            None,
                            st.subtext.clone(),
                            "stakeholder-subtext".to_owned(),
                            EpistemicKind::Subtext,
                            ConfidenceLevel::Medium,
                            src,
                            st.next_move.clone(),
                        );
                    }
                }
            }

            for ch in &ex.chairman_brief {
                let subject = primary_company_name
                    .clone()
                    .or_else(|| {
                        add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            if ch.theme.trim().is_empty() {
                                "Executive Strategy"
                            } else {
                                ch.theme.as_str()
                            },
                            EntityKind::Topic,
                            KnowledgeSphere::PrimaryCompany,
                            &ch.headline,
                            "",
                            &ch.evidence,
                        )
                    })
                    .unwrap_or_default();
                let src = ch
                    .source_refs
                    .first()
                    .cloned()
                    .unwrap_or_else(|| ch.evidence.clone());
                if !subject.is_empty() && !ch.headline.trim().is_empty() {
                    push_claim(
                        &mut req.claims,
                        subject,
                        Predicate::SubtextIs,
                        None,
                        format!("{} — {}", ch.headline, ch.subtext),
                        format!("chairman-{}", slugify(&ch.headline)),
                        EpistemicKind::Subtext,
                        confidence_or(&ch.confidence, ConfidenceLevel::Medium),
                        src,
                        ch.executive_move.clone(),
                    );
                }
            }

            for del in &ex.delegations {
                let src = del
                    .source_refs
                    .first()
                    .cloned()
                    .unwrap_or_else(|| del.evidence.clone());
                if let Some(owner) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &del.owner,
                    EntityKind::Person,
                    KnowledgeSphere::PrimaryCompany,
                    "",
                    "",
                    &src,
                ) {
                    push_claim(
                        &mut req.claims,
                        owner,
                        Predicate::CommittedTo,
                        None,
                        format!("{} [{}]", del.deliverable, del.status),
                        format!("del-{}", slugify(&del.deliverable)),
                        EpistemicKind::Observed,
                        ConfidenceLevel::Medium,
                        src,
                        del.downstream_impact.clone(),
                    );
                }
            }
        }

        // Plans & Blockers
        for plan in proj.plans {
            let sphere = sphere_or(&plan.scope, KnowledgeSphere::PrimaryCompany);
            let src = plan
                .source_refs
                .first()
                .cloned()
                .unwrap_or_else(|| plan.evidence.clone());
            if let Some(pname) = add_entity(
                &mut req.entities,
                &mut seen_entities,
                &plan.title,
                EntityKind::Goal,
                sphere,
                &plan.reality_check,
                &plan.status,
                &src,
            ) {
                push_claim(
                    &mut req.claims,
                    pname.clone(),
                    Predicate::StatusIs,
                    None,
                    plan.status.clone(),
                    "default".to_owned(),
                    EpistemicKind::Observed,
                    ConfidenceLevel::Medium,
                    src.clone(),
                    plan.reality_check.clone(),
                );
                if !plan.target_date_iso.trim().is_empty() {
                    push_claim(
                        &mut req.claims,
                        pname,
                        Predicate::Targets,
                        None,
                        plan.target_date_iso.clone(),
                        "default".to_owned(),
                        EpistemicKind::Observed,
                        ConfidenceLevel::Medium,
                        src,
                        String::new(),
                    );
                }
            }
        }

        for blk in proj.blockers {
            let sphere = sphere_or(&blk.scope, KnowledgeSphere::PrimaryCompany);
            let src = blk
                .source_refs
                .first()
                .cloned()
                .unwrap_or_else(|| blk.evidence.clone());
            let subj = if blk.area.trim().is_empty() {
                primary_company_name.clone()
            } else {
                add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &blk.area,
                    EntityKind::Topic,
                    sphere,
                    "",
                    "",
                    &src,
                )
            };
            if let Some(subject) = subj {
                let pred = if blk.kind == "predicted" {
                    Predicate::RiskIs
                } else {
                    Predicate::BlockedBy
                };
                push_claim(
                    &mut req.claims,
                    subject,
                    pred,
                    None,
                    blk.title.clone(),
                    format!("blk-{}", slugify(&blk.title)),
                    EpistemicKind::Observed,
                    confidence_or(&blk.confidence, ConfidenceLevel::Medium),
                    src,
                    blk.impact.clone(),
                );
            }
        }

        // Open loops projected as commitments / risks on their area
        for lp in proj
            .open_loops
            .iter()
            .filter(|l| l.state.is_active())
            .take(16)
        {
            let src = lp
                .source_refs
                .first()
                .cloned()
                .unwrap_or_else(|| lp.opened_evidence.clone());
            if let Some(area_ent) = add_entity(
                &mut req.entities,
                &mut seen_entities,
                &lp.area,
                EntityKind::Topic,
                KnowledgeSphere::General,
                "",
                "",
                &src,
            ) {
                push_claim(
                    &mut req.claims,
                    area_ent,
                    Predicate::CommittedTo,
                    None,
                    lp.title.clone(),
                    format!("loop-{}", slugify(&lp.id)),
                    EpistemicKind::Observed,
                    ConfidenceLevel::Medium,
                    src,
                    lp.suggested_action.clone(),
                );
            }
        }

        let has_conflicts = proj
            .executive_dossier
            .is_some_and(|ex| !ex.source_conflicts.is_empty());
        if req.entities.is_empty() && req.claims.is_empty() && !has_conflicts {
            return Ok(());
        }

        let ts = now_ms();
        self.with_knowledge_write(person, workspace, |book, index, root| {
            let mut dirty = DirtySet::default();
            if !req.entities.is_empty() || !req.claims.is_empty() {
                let _ = book.ingest_update(
                    &req,
                    KnowledgeAuthority::LargeModel,
                    "distillation",
                    ts,
                    index,
                    &mut dirty,
                )?;
            }
            // Project explicit raw SourceConflicts as first-class `CompetingClaim` contradictions.
            if let Some(ex) = proj.executive_dossier {
                for sc in &ex.source_conflicts {
                    let subj = book
                        .resolve_entity_id(&sc.entity_id)
                        .or_else(|| book.resolve_entity_id(&sc.topic))
                        .unwrap_or_default();
                    let seed = format!(
                        "competing|{}|{}|{}",
                        fold_key(&sc.topic),
                        fold_key(&sc.claim_a),
                        fold_key(&sc.claim_b)
                    );
                    let id = format!(
                        "ctr-{}",
                        blake3::hash(seed.as_bytes())
                            .to_hex()
                            .as_str()
                            .get(..10)
                            .unwrap_or("0000000000")
                    );
                    if !book.contradictions.contains_key(&id) {
                        book.contradictions.insert(
                            id.clone(),
                            tilo_actions::remote::person_knowledge::ContradictionRecord {
                                id,
                                kind: tilo_actions::remote::person_knowledge::ContradictionKind::CompetingClaim,
                                subject_id: subj.clone(),
                                headline: clean_one_line(
                                    &format!("Conflicting sources on {}", sc.topic),
                                    180,
                                ),
                                detail: format!(
                                    "Claim A ({}, {}): {} VS Claim B ({}, {}): {}. {}",
                                    sc.source_ref_a,
                                    sc.date_a,
                                    sc.claim_a,
                                    sc.source_ref_b,
                                    sc.date_b,
                                    sc.claim_b,
                                    sc.note
                                ),
                                claim_ids: Vec::new(),
                                source_refs: vec![sc.source_ref_a.clone(), sc.source_ref_b.clone()],
                                resolved: false,
                                resolution: String::new(),
                                detected_at_ms: ts,
                                resolved_at_ms: None,
                                resolved_by: String::new(),
                            },
                        );
                        dirty.write_contradictions = true;
                        dirty.write_index = true;
                        if !subj.is_empty() {
                            dirty.entities.insert(subj);
                        }
                    }
                }
            }
            let _ = markdown::flush_dirty(root, book, index, &dirty)?;
            Ok(((), !dirty.is_empty()))
        })
    }

    #[allow(
        clippy::too_many_lines,
        reason = "dispatches all 12 controlled assistant.knowledge verbs"
    )]
    fn invoke_knowledge_action(
        &self,
        asking: &PersonCaller,
        workspace: Option<&str>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let person = asking.person();
        let actor = asking.writer_name().unwrap_or("person");
        let caller_authority = if asking.is_person() {
            KnowledgeAuthority::Person
        } else {
            KnowledgeAuthority::LargeModel
        };
        let ts = now_ms();
        let ws_name = workspace.unwrap_or(DEFAULT_WORKSPACE_SLOT);

        match request.target.address.action.as_str() {
            person_knowledge::STATUS => {
                let res = self.with_knowledge_read(person, workspace, |book, _, root| {
                    book.status(ws_name, &root.display().to_string())
                });
                answer(&Ok::<_, String>(res))
            }
            person_knowledge::RECALL => {
                let args: RecallRequest = argument(request, "recall query and options")?;
                let res = self.with_knowledge_read(person, workspace, |book, index, _| {
                    index.recall(book, &args)
                });
                answer(&Ok::<_, String>(res))
            }
            person_knowledge::GRAPH => {
                let args: GraphRequest = argument(request, "entity name or id and optional hops")?;
                let res = self.with_knowledge_read(person, workspace, |book, index, _| {
                    index.graph(book, &args)
                });
                answer(&res)
            }
            person_knowledge::READ_BETWEEN_LINES => {
                let args: ReadBetweenLinesRequest =
                    argument_or_default(request, "optional entity or sphere filter")?;
                let res = self.with_knowledge_read(person, workspace, |book, index, _| {
                    book.read_between_lines(&args, index)
                });
                answer(&Ok::<_, String>(res))
            }
            person_knowledge::DEFINE_CONCEPT => {
                let args: DefineConceptRequest =
                    argument(request, "concept prefLabel, definition, and sourceRef")?;
                let res = self.with_knowledge_write(person, workspace, |book, index, root| {
                    let mut dirty = DirtySet::default();
                    let mut out =
                        book.define_concept(&args, caller_authority, actor, ts, index, &mut dirty)?;
                    out.dirty_files = markdown::flush_dirty(root, book, index, &dirty)?;
                    let changed = !dirty.is_empty();
                    Ok((out, changed))
                });
                answer(&res)
            }
            person_knowledge::UPSERT_ENTITY => {
                let args: UpsertEntityRequest =
                    argument(request, "entity canonicalName, kind, and sourceRef")?;
                let res = self.with_knowledge_write(person, workspace, |book, index, root| {
                    let mut dirty = DirtySet::default();
                    let mut out =
                        book.upsert_entity(&args, caller_authority, actor, ts, index, &mut dirty)?;
                    out.dirty_files = markdown::flush_dirty(root, book, index, &dirty)?;
                    let changed = !dirty.is_empty();
                    Ok((out, changed))
                });
                answer(&res)
            }
            person_knowledge::MERGE_ENTITIES => {
                let args: MergeEntitiesRequest =
                    argument(request, "fromId and intoId entities to merge")?;
                let res = self.with_knowledge_write(person, workspace, |book, index, root| {
                    let mut dirty = DirtySet::default();
                    let mut out = book.merge_entities(&args, actor, ts, index, &mut dirty)?;
                    out.dirty_files = markdown::flush_dirty(root, book, index, &dirty)?;
                    Ok((out, true))
                });
                answer(&res)
            }
            person_knowledge::ASSERT_CLAIM => {
                let args: AssertClaimRequest =
                    argument(request, "subject, predicate, object, and sourceRef")?;
                let res = self.with_knowledge_write(person, workspace, |book, index, root| {
                    let mut dirty = DirtySet::default();
                    let mut out =
                        book.assert_claim(&args, caller_authority, actor, ts, index, &mut dirty)?;
                    out.dirty_files = markdown::flush_dirty(root, book, index, &dirty)?;
                    let changed = !dirty.is_empty();
                    Ok((out, changed))
                });
                answer(&res)
            }
            person_knowledge::SUPERSEDE_CLAIM => {
                let args: SupersedeClaimRequest =
                    argument(request, "claimId to supersede and optional replacement")?;
                let res = self.with_knowledge_write(person, workspace, |book, index, root| {
                    let mut dirty = DirtySet::default();
                    let mut out = book.supersede_claim(
                        &args,
                        caller_authority,
                        actor,
                        ts,
                        index,
                        &mut dirty,
                    )?;
                    out.dirty_files = markdown::flush_dirty(root, book, index, &dirty)?;
                    Ok((out, true))
                });
                answer(&res)
            }
            person_knowledge::INGEST_UPDATE => {
                let args: IngestUpdateRequest =
                    argument(request, "event title, sourceRef, and delta payload")?;
                let res = self.with_knowledge_write(person, workspace, |book, index, root| {
                    let mut dirty = DirtySet::default();
                    let mut out =
                        book.ingest_update(&args, caller_authority, actor, ts, index, &mut dirty)?;
                    out.dirty_files = markdown::flush_dirty(root, book, index, &dirty)?;
                    Ok((out, true))
                });
                answer(&res)
            }
            person_knowledge::SYNC_DISK => {
                let args: SyncDiskRequest =
                    argument_or_default(request, "optional rebuildMarkdown flag")?;
                let res = self.with_knowledge_write(person, workspace, |book, index, root| {
                    let out =
                        markdown::sync_from_disk(root, book, index, args.rebuild_markdown, ts)?;
                    let changed = out.concepts_promoted > 0 || out.entities_promoted > 0;
                    Ok((out, changed))
                });
                answer(&res)
            }
            person_knowledge::CONFIRM => {
                if !asking.is_person() {
                    return Err(ActionCallError::UnknownAction);
                }
                let args: ConfirmRequest =
                    argument(request, "conceptId, entityId, claimId, or contradictionId")?;
                let res = self.with_knowledge_write(person, workspace, |book, index, root| {
                    let mut dirty = DirtySet::default();
                    let mut out = book.confirm(&args, actor, ts, index, &mut dirty)?;
                    out.dirty_files = markdown::flush_dirty(root, book, index, &dirty)?;
                    Ok((out, true))
                });
                answer(&res)
            }
            _ => Err(ActionCallError::UnknownAction),
        }
    }

    pub(crate) async fn knowledge_invoke(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let resolved = self
            .authorize_person_target(
                workspace_id,
                caller,
                auth,
                request,
                (person_knowledge::PROVIDER, person_knowledge::RESOURCE),
                |r, a| caller_may_knowledge(&r.caller, a),
            )
            .await?;
        self.invoke_knowledge_action(&resolved.caller, Some(resolved.caller.workspace()), request)
    }

    pub(crate) async fn knowledge_catalogue_rows(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
    ) -> Vec<CatalogueRow> {
        let Ok(resolved) = self.resolve_person_caller(workspace_id, caller, auth).await else {
            return Vec::new();
        };
        if resolved.caller.agent_own() != Some(true) {
            return Vec::new();
        }
        let ws = resolved.caller.workspace();
        Self::filter_hosted_rows(
            auth,
            ws,
            crate::actions::knowledge::agent_rows(true),
            |_| true,
        )
    }
}
