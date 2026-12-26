//! Controlled, folder-backed, bi-temporal knowledge graph (`so.tilo.assistant` / `assistant.knowledge`).
//!
//! Persists JSON state and a dirty-file-only Markdown mirror under
//! `person_settings_root(person)/knowledge/<workspace>/` with an incremental in-memory BM25 +
//! alias + 1-2-hop typed adjacency index.

pub mod index;
mod isolation;
pub mod markdown;
pub mod model;
pub mod seed;
pub mod synthesis;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tilo_actions::remote::person_device_context::{
    CompanyBlueprintRecord, DeviceContextSections, DistilledRelationItem, ExecutiveDossierRecord,
    OpenLoopItem, OperationalBlockerItem, Stage2SortSummaryRecord, StrategicPlanItem,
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

impl<'a> DistillationProjection<'a> {
    pub(crate) fn reports(book: &'a crate::person_device_context::OpenLoopsBook) -> Self {
        Self {
            sorted_universe: book.sorted_universe.as_ref(),
            company_blueprint: book.company_blueprint.as_ref(),
            executive_dossier: book.executive_dossier.as_ref(),
            ..Default::default()
        }
    }
}

impl PersonServices {
    #[must_use]
    pub fn knowledge_root(&self, person: &[u8; 32], workspace: Option<&str>) -> PathBuf {
        self.person_settings_root(person)
            .join("knowledge")
            .join(safe_workspace_dir(workspace))
    }

    async fn with_knowledge_read<R>(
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
        let sources = self.graph_projection(person, workspace);
        let dossier = match (&sources, workspace) {
            (Some(view), Some(ws)) if view.isolated => self.learned_dossier(person, ws).await,
            _ => None,
        };
        let guard = slot.lock_recover();
        if let Some(sources) = sources {
            // Filter before scoring, alias lookup, traversal and automatic fallback.
            // Never replace the cached book or save a projected view.
            let project = || self.before_reseeding(person, &guard.book, &sources);
            let mut visible = project();
            let mut index = KnowledgeIndex::build(&visible);
            for (device, sections, ts) in
                self.replacement_seeds(person, workspace, &sources.independent, sources.isolated)
            {
                if let Some(req) = seed::visible_seed(&sections, ts, Some((&sources, &device)))
                    && visible
                        .ingest_update(
                            &req,
                            KnowledgeAuthority::DecisionModel,
                            "device-sync",
                            ts,
                            &mut index,
                            &mut DirtySet::default(),
                        )
                        .is_err()
                {
                    visible = project();
                    index = KnowledgeIndex::build(&visible);
                    break;
                }
            }
            if !sources.isolated {
                isolation::prune(&mut visible, &sources.independent, false);
                index.rebuild(&visible);
            }
            if let Some(dossier) = dossier {
                let projection = DistillationProjection {
                    executive_dossier: Some(&dossier),
                    ..Default::default()
                };
                if Self::project_profile(&projection, dossier.updated_at_ms, |req, ts| {
                    visible.ingest_update(
                        req,
                        KnowledgeAuthority::LargeModel,
                        "distillation",
                        ts,
                        &mut index,
                        &mut DirtySet::default(),
                    )?;
                    Ok(())
                })
                .is_err()
                {
                    visible = project();
                    index = KnowledgeIndex::build(&visible);
                }
            }
            return f(&visible, &index, &root);
        }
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
    pub async fn recall_knowledge_for_turn(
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
        .await
    }

    /// Zero-LLM Day-1 deterministic raw-to-graph seeding from synced `DeviceContextSections`.
    /// Runs at `KnowledgeAuthority::DecisionModel` so distillation (`LargeModel`) and human
    /// confirmations (`Person`) can seamlessly enrich without false authority conflicts.
    pub fn seed_knowledge_from_device_context(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        sections: &DeviceContextSections,
    ) -> Result<(), String> {
        let ts = now_ms();
        let Some(req) = seed::build_device_context_seed_update(sections, ts) else {
            return Ok(());
        };
        self.with_knowledge_write(person, workspace, |book, index, root| {
            let mut dirty = DirtySet::default();
            let _ = book.ingest_update(
                &req,
                KnowledgeAuthority::DecisionModel,
                "device-sync",
                ts,
                index,
                &mut dirty,
            )?;
            let _ = markdown::flush_dirty(root, book, index, &dirty)?;
            Ok(((), !dirty.is_empty()))
        })
    }

    /// Idempotently projects 5-stage distillation outputs into `assistant.knowledge` at
    /// `KnowledgeAuthority::LargeModel` so `Person`-confirmed records are never overwritten.
    /// Carries audited raw `[src:...]` pointers (never fabricating `distillation:*` refs;
    /// items lacking a raw pointer are tagged `EpistemicKind::Inferred` + `inferred:no-raw-source`)
    /// and wires typed entity-to-entity edges across projects, workflows, org members, agents,
    /// stakeholders, delegations, plans, blockers, open loops, and explicit distilled relations.
    pub fn project_distillation_into_knowledge(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        proj: &DistillationProjection<'_>,
    ) -> Result<(), String> {
        Self::project_profile(proj, now_ms(), |req, ts| {
            self.with_knowledge_write(person, workspace, |book, index, root| {
            let mut dirty = DirtySet::default();
            if !req.entities.is_empty() || !req.claims.is_empty() {
                let _ = book.ingest_update(
                    req,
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
        })
    }

    fn project_profile(
        proj: &DistillationProjection<'_>,
        ts: i64,
        apply: impl FnOnce(&IngestUpdateRequest, i64) -> Result<(), String>,
    ) -> Result<(), String> {
        let Some(req) = Self::profile_update(proj) else {
            return Ok(());
        };
        apply(&req, ts)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "projects structured stage 2-5 distillation records into mastered entities and typed entity-to-entity claims"
    )]
    fn profile_update(proj: &DistillationProjection<'_>) -> Option<IngestUpdateRequest> {
        const NO_RAW_SOURCE_REF: &str = "inferred:no-raw-source";

        // The distillation audit already checked the structured references. Never
        // reconstitute a discarded citation by scanning untrusted model prose.
        fn pick_provenance(
            refs: &[String],
            provenance: &str,
            default_epistemic: EpistemicKind,
        ) -> (String, EpistemicKind) {
            let is_inferred = provenance.trim().eq_ignore_ascii_case("inferred");
            if let Some(first_raw) = refs
                .iter()
                .map(|s| s.trim())
                .find(|s| s.starts_with("src:") && s.len() > 4)
            {
                let ep = if is_inferred && default_epistemic == EpistemicKind::Observed {
                    EpistemicKind::Inferred
                } else {
                    default_epistemic
                };
                return (clean_one_line(first_raw, 180), ep);
            }
            let ep = if default_epistemic == EpistemicKind::Subtext {
                EpistemicKind::Subtext
            } else {
                EpistemicKind::Inferred
            };
            (NO_RAW_SOURCE_REF.to_owned(), ep)
        }

        fn extract_org_from_role(role_or_org: &str) -> Option<String> {
            let trimmed = role_or_org.trim();
            for sep in [" at ", " @ ", ", ", " — ", " - "] {
                if let Some((_, rhs)) = trimmed.rsplit_once(sep) {
                    let cand = clean_one_line(rhs, 100);
                    if cand.len() >= 2 && !cand.eq_ignore_ascii_case("self") {
                        return Some(cand);
                    }
                }
            }
            None
        }

        fn kind_or(raw: &str, fallback: EntityKind) -> EntityKind {
            if raw.trim().is_empty() {
                return fallback;
            }
            if let Some(v) = EntityKind::parse(raw) {
                v
            } else {
                tracing::warn!(%raw, "distillation emitted unknown entity kind; using fallback");
                fallback
            }
        }

        let mut req = IngestUpdateRequest {
            kind: UpdateEventKind::Distillation,
            title: "Distillation world-model projection".to_owned(),
            summary: "Projected mastered entities, company architecture, typed relations, goals, stakeholders, subtext, plans, blockers, and open loops from 5-stage distillation.".to_owned(),
            source_ref: "event:distillation".to_owned(),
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
                          aliases: Vec<String>,
                          summary: &str,
                          status: &str,
                          source_ref: &str| {
            let clean = clean_one_line(name, 140);
            let fk = fold_key(&clean);
            if clean.is_empty() || fk.is_empty() {
                return None;
            }
            if let Some(&idx) = seen.get(&fk) {
                if let Some(existing) = entities.get_mut(idx) {
                    for a in aliases {
                        let ca = clean_one_line(&a, 120);
                        if !ca.is_empty()
                            && !existing
                                .aliases
                                .iter()
                                .any(|x| fold_key(x) == fold_key(&ca))
                        {
                            existing.aliases.push(ca);
                        }
                    }
                    if existing.summary.is_empty() && !summary.trim().is_empty() {
                        existing.summary = clean_one_line(summary, 300);
                    }
                    if existing.status.is_empty() && !status.trim().is_empty() {
                        existing.status = clean_one_line(status, 64);
                    }
                    return Some(existing.canonical_name.clone());
                }
                return Some(clean);
            }
            let idx = entities.len();
            seen.insert(fk, idx);
            entities.push(UpsertEntityRequest {
                canonical_name: clean.clone(),
                kind,
                sphere,
                aliases,
                summary: clean_one_line(summary, 300),
                status: clean_one_line(status, 64),
                attributes: BTreeMap::new(),
                source_ref: if source_ref.trim().is_empty() {
                    NO_RAW_SOURCE_REF.to_owned()
                } else {
                    clean_one_line(source_ref, 180)
                },
                authority: Some(KnowledgeAuthority::LargeModel),
            });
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
                          explanation: String,
                          valid_from: String| {
            if subject.is_empty() || (object_entity.is_none() && object_literal.trim().is_empty()) {
                return;
            }
            if let Some(ref obj) = object_entity
                && fold_key(obj) == fold_key(&subject)
            {
                return;
            }
            let final_ref = if source_ref.trim().is_empty() {
                NO_RAW_SOURCE_REF.to_owned()
            } else {
                clean_one_line(&source_ref, 180)
            };
            let final_ep = if final_ref == NO_RAW_SOURCE_REF && epistemic == EpistemicKind::Observed
            {
                EpistemicKind::Inferred
            } else {
                epistemic
            };
            claims.push(AssertClaimRequest {
                subject,
                predicate,
                object_entity,
                object_literal,
                slot_key,
                explanation,
                epistemic: final_ep,
                confidence,
                blind_spots: String::new(),
                source_ref: final_ref,
                excerpt: String::new(),
                valid_from,
                authority: Some(KnowledgeAuthority::LargeModel),
            });
        };

        let project_relations =
            |relations: &[DistilledRelationItem],
             entities: &mut Vec<UpsertEntityRequest>,
             seen: &mut BTreeMap<String, usize>,
             claims: &mut Vec<AssertClaimRequest>| {
                for rel in relations.iter().take(64) {
                    let Some(pred) = Predicate::parse(&rel.predicate) else {
                        tracing::warn!(
                            predicate = %rel.predicate,
                            "distillation emitted unrecognized relation predicate; skipping"
                        );
                        continue;
                    };
                    let (src, ep) =
                        pick_provenance(&rel.source_refs, &rel.provenance, EpistemicKind::Observed);
                    let subj_kind = kind_or(&rel.subject_kind, EntityKind::Topic);
                    let Some(subj) = add_entity(
                        entities,
                        seen,
                        &rel.subject,
                        subj_kind,
                        KnowledgeSphere::PrimaryCompany,
                        Vec::new(),
                        "",
                        "",
                        &src,
                    ) else {
                        continue;
                    };
                    let obj_ent = if rel.object_entity.trim().is_empty() {
                        None
                    } else {
                        let obj_kind = kind_or(&rel.object_kind, EntityKind::Topic);
                        add_entity(
                            entities,
                            seen,
                            &rel.object_entity,
                            obj_kind,
                            KnowledgeSphere::PrimaryCompany,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        )
                    };
                    let slot = if pred.is_single_valued() {
                        "default".to_owned()
                    } else {
                        let target_slug = obj_ent
                            .as_deref()
                            .map_or_else(|| slugify(&rel.object_literal), slugify);
                        format!("rel-{}-{target_slug}", pred.as_str())
                    };
                    push_claim(
                        claims,
                        subj,
                        pred,
                        obj_ent,
                        rel.object_literal.clone(),
                        slot,
                        ep,
                        if ep == EpistemicKind::Observed {
                            ConfidenceLevel::High
                        } else {
                            ConfidenceLevel::Medium
                        },
                        src,
                        rel.explanation.clone(),
                        rel.valid_from.clone(),
                    );
                }
            };

        // Stage 2 sorted universe
        if let Some(s2) = proj.sorted_universe {
            for ent in &s2.entities {
                let sphere = sphere_or(&ent.sphere, KnowledgeSphere::General);
                let (src, ep) =
                    pick_provenance(&ent.source_refs, &ent.provenance, EpistemicKind::Observed);
                if let Some(ename) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &ent.name,
                    EntityKind::Company,
                    sphere,
                    ent.domains.clone(),
                    &ent.summary,
                    "",
                    &src,
                ) {
                    for repo in ent.repos.iter().take(8) {
                        if let Some(rname) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            repo,
                            EntityKind::Project,
                            sphere,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        ) {
                            push_claim(
                                &mut req.claims,
                                ename.clone(),
                                Predicate::Owns,
                                Some(rname),
                                String::new(),
                                format!("repo-{}", slugify(repo)),
                                ep,
                                ConfidenceLevel::Medium,
                                src.clone(),
                                String::new(),
                                String::new(),
                            );
                        }
                    }
                }
            }
            for person_item in &s2.sorted_people {
                let sphere = sphere_or(&person_item.sphere, KnowledgeSphere::General);
                let (src, ep) = pick_provenance(
                    &person_item.source_refs,
                    &person_item.provenance,
                    EpistemicKind::Observed,
                );
                if let Some(pname) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &person_item.name,
                    EntityKind::Person,
                    sphere,
                    Vec::new(),
                    &person_item.verified_role,
                    "",
                    &src,
                ) {
                    if !person_item.verified_role.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            pname.clone(),
                            Predicate::RoleIs,
                            None,
                            person_item.verified_role.clone(),
                            "default".to_owned(),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            String::new(),
                            String::new(),
                        );
                    }
                    if let Some(org) = add_entity(
                        &mut req.entities,
                        &mut seen_entities,
                        &person_item.entity,
                        EntityKind::Company,
                        sphere,
                        Vec::new(),
                        "",
                        "",
                        &src,
                    ) {
                        push_claim(
                            &mut req.claims,
                            pname,
                            Predicate::WorksAt,
                            Some(org),
                            String::new(),
                            "primary-org".to_owned(),
                            ep,
                            ConfidenceLevel::Medium,
                            src,
                            String::new(),
                            String::new(),
                        );
                    }
                }
            }
            for project in &s2.sorted_projects {
                let sphere = sphere_or(&project.sphere, KnowledgeSphere::PrimaryCompany);
                let (src, ep) = pick_provenance(
                    &project.source_refs,
                    &project.provenance,
                    EpistemicKind::Observed,
                );
                if let Some(proj_name) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &project.name,
                    EntityKind::Project,
                    sphere,
                    Vec::new(),
                    &project.summary,
                    &project.stage,
                    &src,
                ) {
                    if !project.stage.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            proj_name.clone(),
                            Predicate::StatusIs,
                            None,
                            project.stage.clone(),
                            "default".to_owned(),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            project.summary.clone(),
                            String::new(),
                        );
                    }
                    if let Some(org) = add_entity(
                        &mut req.entities,
                        &mut seen_entities,
                        &project.entity,
                        EntityKind::Company,
                        sphere,
                        Vec::new(),
                        "",
                        "",
                        &src,
                    ) {
                        push_claim(
                            &mut req.claims,
                            org,
                            Predicate::Owns,
                            Some(proj_name.clone()),
                            String::new(),
                            format!("project-{}", slugify(&project.name)),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            String::new(),
                            String::new(),
                        );
                    }
                    for tech in project.stack.iter().take(6) {
                        if let Some(tname) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            tech,
                            EntityKind::System,
                            sphere,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        ) {
                            push_claim(
                                &mut req.claims,
                                proj_name.clone(),
                                Predicate::UsesTool,
                                Some(tname),
                                String::new(),
                                format!("stack-{}", slugify(tech)),
                                ep,
                                ConfidenceLevel::Medium,
                                src.clone(),
                                String::new(),
                                String::new(),
                            );
                        }
                    }
                }
            }
        }

        // Stage 3 company blueprint
        let mut primary_company_name: Option<String> = None;
        if let Some(co) = proj.company_blueprint {
            let (co_src, co_ep) = pick_provenance(
                &co.company_profile.source_refs,
                &co.company_profile.provenance,
                EpistemicKind::Observed,
            );
            if let Some(cname) = add_entity(
                &mut req.entities,
                &mut seen_entities,
                &co.company_profile.name,
                EntityKind::Company,
                KnowledgeSphere::PrimaryCompany,
                Vec::new(),
                &co.company_profile.mission_and_product,
                &co.company_profile.stage,
                &co_src,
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
                        co_ep,
                        ConfidenceLevel::High,
                        co_src.clone(),
                        co.company_profile.business_model.clone(),
                        String::new(),
                    );
                }
                for tool in co.company_profile.core_systems_and_tools.iter().take(16) {
                    if let Some(tname) = add_entity(
                        &mut req.entities,
                        &mut seen_entities,
                        tool,
                        EntityKind::System,
                        KnowledgeSphere::PrimaryCompany,
                        Vec::new(),
                        "",
                        "",
                        &co_src,
                    ) {
                        push_claim(
                            &mut req.claims,
                            cname.clone(),
                            Predicate::UsesTool,
                            Some(tname),
                            String::new(),
                            format!("tool-{}", slugify(tool)),
                            co_ep,
                            ConfidenceLevel::Medium,
                            co_src.clone(),
                            String::new(),
                            String::new(),
                        );
                    }
                }
                for other in co.company_profile.other_entities.iter().take(8) {
                    let _ = add_entity(
                        &mut req.entities,
                        &mut seen_entities,
                        other,
                        EntityKind::Company,
                        KnowledgeSphere::SecondaryEntity,
                        Vec::new(),
                        "",
                        "",
                        &co_src,
                    );
                }
            }

            for member in &co.org_members {
                let (src, ep) = pick_provenance(
                    &member.source_refs,
                    &member.provenance,
                    EpistemicKind::Observed,
                );
                if let Some(mname) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &member.name,
                    EntityKind::Person,
                    KnowledgeSphere::PrimaryCompany,
                    Vec::new(),
                    &member.role,
                    "",
                    &src,
                ) {
                    if !member.role.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            mname.clone(),
                            Predicate::RoleIs,
                            None,
                            member.role.clone(),
                            "default".to_owned(),
                            ep,
                            ConfidenceLevel::High,
                            src.clone(),
                            member.department.clone(),
                            String::new(),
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
                            ep,
                            ConfidenceLevel::High,
                            src.clone(),
                            String::new(),
                            String::new(),
                        );
                    }
                    if !member.department.trim().is_empty()
                        && let Some(dept) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            &member.department,
                            EntityKind::Team,
                            KnowledgeSphere::PrimaryCompany,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        )
                    {
                        push_claim(
                            &mut req.claims,
                            mname.clone(),
                            Predicate::MemberOf,
                            Some(dept.clone()),
                            String::new(),
                            format!("dept-{}", slugify(&dept)),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            String::new(),
                            String::new(),
                        );
                        if let Some(ref cname) = primary_company_name {
                            push_claim(
                                &mut req.claims,
                                cname.clone(),
                                Predicate::Owns,
                                Some(dept),
                                String::new(),
                                format!("team-{}", slugify(&member.department)),
                                ep,
                                ConfidenceLevel::Medium,
                                src.clone(),
                                String::new(),
                                String::new(),
                            );
                        }
                    }
                    for sys in member.owned_systems_or_repos.iter().take(6) {
                        if let Some(sname) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            sys,
                            EntityKind::System,
                            KnowledgeSphere::PrimaryCompany,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        ) {
                            push_claim(
                                &mut req.claims,
                                mname.clone(),
                                Predicate::Owns,
                                Some(sname),
                                String::new(),
                                format!("owns-{}", slugify(sys)),
                                ep,
                                ConfidenceLevel::Medium,
                                src.clone(),
                                String::new(),
                                String::new(),
                            );
                        }
                    }
                    for collab in member.collaborates_with.iter().take(6) {
                        if let Some(col_name) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            collab,
                            EntityKind::Person,
                            KnowledgeSphere::PrimaryCompany,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        ) {
                            push_claim(
                                &mut req.claims,
                                mname.clone(),
                                Predicate::PartnerOf,
                                Some(col_name),
                                String::new(),
                                format!("collab-{}", slugify(collab)),
                                ep,
                                ConfidenceLevel::Medium,
                                src.clone(),
                                String::new(),
                                String::new(),
                            );
                        }
                    }
                }
            }

            for goal in &co.company_goals {
                let (src, ep) =
                    pick_provenance(&goal.source_refs, &goal.provenance, EpistemicKind::Observed);
                if let Some(gname) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &goal.title,
                    EntityKind::Goal,
                    KnowledgeSphere::PrimaryCompany,
                    Vec::new(),
                    &goal.target_metric_or_deliverable,
                    &goal.status,
                    &src,
                ) {
                    if let Some(ref cname) = primary_company_name {
                        push_claim(
                            &mut req.claims,
                            cname.clone(),
                            Predicate::Owns,
                            Some(gname.clone()),
                            String::new(),
                            format!("goal-{}", slugify(&goal.title)),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            String::new(),
                            String::new(),
                        );
                    }
                    if !goal.status.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            gname.clone(),
                            Predicate::StatusIs,
                            None,
                            goal.status.clone(),
                            "default".to_owned(),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            String::new(),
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
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            goal.target_metric_or_deliverable.clone(),
                            String::new(),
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
                            Vec::new(),
                            "",
                            "",
                            &src,
                        )
                    {
                        push_claim(
                            &mut req.claims,
                            owner,
                            Predicate::Owns,
                            Some(gname),
                            String::new(),
                            format!("goal-{}", slugify(&goal.title)),
                            ep,
                            ConfidenceLevel::Medium,
                            src,
                            String::new(),
                            String::new(),
                        );
                    }
                }
            }

            for wf in &co.operating_workflows {
                let (src, ep) =
                    pick_provenance(&wf.source_refs, &wf.provenance, EpistemicKind::Observed);
                if let Some(wf_name) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &wf.name,
                    EntityKind::Workflow,
                    KnowledgeSphere::PrimaryCompany,
                    Vec::new(),
                    &wf.how_it_works_now,
                    "",
                    &src,
                ) {
                    if let Some(ref cname) = primary_company_name {
                        push_claim(
                            &mut req.claims,
                            cname.clone(),
                            Predicate::Owns,
                            Some(wf_name.clone()),
                            String::new(),
                            format!("wf-{}", slugify(&wf.name)),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            String::new(),
                            String::new(),
                        );
                    }
                    for owner in wf.human_owners.iter().take(6) {
                        if let Some(oname) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            owner,
                            EntityKind::Person,
                            KnowledgeSphere::PrimaryCompany,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        ) {
                            push_claim(
                                &mut req.claims,
                                oname,
                                Predicate::Owns,
                                Some(wf_name.clone()),
                                String::new(),
                                format!("wf-{}", slugify(&wf.name)),
                                ep,
                                ConfidenceLevel::Medium,
                                src.clone(),
                                String::new(),
                                String::new(),
                            );
                        }
                    }
                    for tool in wf.tools_and_channels.iter().take(8) {
                        if let Some(tname) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            tool,
                            EntityKind::System,
                            KnowledgeSphere::PrimaryCompany,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        ) {
                            push_claim(
                                &mut req.claims,
                                wf_name.clone(),
                                Predicate::UsesTool,
                                Some(tname),
                                String::new(),
                                format!("tool-{}", slugify(tool)),
                                ep,
                                ConfidenceLevel::Medium,
                                src.clone(),
                                String::new(),
                                String::new(),
                            );
                        }
                    }
                }
            }

            for agent in &co.proposed_agents {
                let (src, ep) = pick_provenance(
                    &agent.source_refs,
                    &agent.provenance,
                    EpistemicKind::Inferred,
                );
                if let Some(aname) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &agent.name,
                    EntityKind::System,
                    KnowledgeSphere::PrimaryCompany,
                    Vec::new(),
                    &agent.mission,
                    &agent.autonomy_level,
                    &src,
                ) {
                    if !agent.reports_to_human.trim().is_empty()
                        && let Some(mgr) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            &agent.reports_to_human,
                            EntityKind::Person,
                            KnowledgeSphere::PrimaryCompany,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        )
                    {
                        push_claim(
                            &mut req.claims,
                            aname.clone(),
                            Predicate::ReportsTo,
                            Some(mgr),
                            String::new(),
                            "default".to_owned(),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            String::new(),
                            String::new(),
                        );
                    }
                    for g in agent.assigned_goals.iter().take(4) {
                        if let Some(gname) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            g,
                            EntityKind::Goal,
                            KnowledgeSphere::PrimaryCompany,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        ) {
                            push_claim(
                                &mut req.claims,
                                aname.clone(),
                                Predicate::AssignedTo,
                                Some(gname),
                                String::new(),
                                format!("goal-{}", slugify(g)),
                                ep,
                                ConfidenceLevel::Medium,
                                src.clone(),
                                String::new(),
                                String::new(),
                            );
                        }
                    }
                    for tool in agent.connected_tools_and_mcps.iter().take(6) {
                        if let Some(tname) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            tool,
                            EntityKind::System,
                            KnowledgeSphere::PrimaryCompany,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        ) {
                            push_claim(
                                &mut req.claims,
                                aname.clone(),
                                Predicate::UsesTool,
                                Some(tname),
                                String::new(),
                                format!("tool-{}", slugify(tool)),
                                ep,
                                ConfidenceLevel::Medium,
                                src.clone(),
                                String::new(),
                                String::new(),
                            );
                        }
                    }
                }
            }

            project_relations(
                &co.relations,
                &mut req.entities,
                &mut seen_entities,
                &mut req.claims,
            );
        }

        // Stage 4/5 Executive Dossier (stakeholders, chairman subtext, delegations, typed relations)
        if let Some(ex) = proj.executive_dossier {
            for st in &ex.stakeholders {
                let sphere = sphere_or(&st.scope, KnowledgeSphere::External);
                let (src, ep) =
                    pick_provenance(&st.source_refs, &st.provenance, EpistemicKind::Observed);
                if let Some(sname) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &st.name,
                    EntityKind::Person,
                    sphere,
                    Vec::new(),
                    &st.role_or_org,
                    &st.trajectory,
                    &src,
                ) {
                    if let Some(org_raw) = extract_org_from_role(&st.role_or_org)
                        && let Some(org_name) = add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            &org_raw,
                            EntityKind::Company,
                            sphere,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        )
                    {
                        push_claim(
                            &mut req.claims,
                            sname.clone(),
                            Predicate::WorksAt,
                            Some(org_name),
                            String::new(),
                            "primary-org".to_owned(),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            String::new(),
                            String::new(),
                        );
                    }
                    if !st.trajectory.trim().is_empty() {
                        push_claim(
                            &mut req.claims,
                            sname.clone(),
                            Predicate::TrajectoryIs,
                            None,
                            st.trajectory.clone(),
                            "default".to_owned(),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            st.evidence.clone(),
                            String::new(),
                        );
                        let low_tr = st.trajectory.to_ascii_lowercase();
                        if (low_tr.contains("tense") || low_tr.contains("cooling"))
                            && let Some(ref cname) = primary_company_name
                        {
                            push_claim(
                                &mut req.claims,
                                cname.clone(),
                                Predicate::TensionWith,
                                Some(sname.clone()),
                                String::new(),
                                format!("tension-{}", slugify(&sname)),
                                EpistemicKind::Subtext,
                                ConfidenceLevel::Medium,
                                src.clone(),
                                st.subtext.clone(),
                                String::new(),
                            );
                        }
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
                            String::new(),
                        );
                    }
                }
            }

            for ch in &ex.chairman_brief {
                let (src, _) =
                    pick_provenance(&ch.source_refs, &ch.provenance, EpistemicKind::Subtext);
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
                            Vec::new(),
                            &ch.headline,
                            "",
                            &src,
                        )
                    })
                    .unwrap_or_default();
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
                        String::new(),
                    );
                }
            }

            for del in &ex.delegations {
                let (src, ep) =
                    pick_provenance(&del.source_refs, &del.provenance, EpistemicKind::Observed);
                if let Some(owner) = add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &del.owner,
                    EntityKind::Person,
                    KnowledgeSphere::PrimaryCompany,
                    Vec::new(),
                    "",
                    "",
                    &src,
                ) {
                    let target_ent = if del.area.trim().is_empty() {
                        None
                    } else {
                        add_entity(
                            &mut req.entities,
                            &mut seen_entities,
                            &del.area,
                            EntityKind::Project,
                            KnowledgeSphere::PrimaryCompany,
                            Vec::new(),
                            "",
                            "",
                            &src,
                        )
                    };
                    if let Some(ref tent) = target_ent {
                        push_claim(
                            &mut req.claims,
                            owner.clone(),
                            Predicate::AssignedTo,
                            Some(tent.clone()),
                            format!("{} [{}]", del.deliverable, del.status),
                            format!("del-{}", slugify(&del.deliverable)),
                            ep,
                            ConfidenceLevel::Medium,
                            src.clone(),
                            del.downstream_impact.clone(),
                            del.since_iso.clone(),
                        );
                    }
                    push_claim(
                        &mut req.claims,
                        owner,
                        Predicate::CommittedTo,
                        target_ent,
                        format!("{} [{}]", del.deliverable, del.status),
                        format!("del-{}", slugify(&del.deliverable)),
                        ep,
                        ConfidenceLevel::Medium,
                        src,
                        del.downstream_impact.clone(),
                        del.since_iso.clone(),
                    );
                }
            }

            project_relations(
                &ex.relations,
                &mut req.entities,
                &mut seen_entities,
                &mut req.claims,
            );
        }

        // Plans & Blockers
        for plan in proj.plans {
            let sphere = sphere_or(&plan.scope, KnowledgeSphere::PrimaryCompany);
            let (src, ep) =
                pick_provenance(&plan.source_refs, &plan.provenance, EpistemicKind::Observed);
            if let Some(pname) = add_entity(
                &mut req.entities,
                &mut seen_entities,
                &plan.title,
                EntityKind::Goal,
                sphere,
                Vec::new(),
                &plan.reality_check,
                &plan.status,
                &src,
            ) {
                if !plan.entity.trim().is_empty()
                    && let Some(ent) = add_entity(
                        &mut req.entities,
                        &mut seen_entities,
                        &plan.entity,
                        EntityKind::Company,
                        sphere,
                        Vec::new(),
                        "",
                        "",
                        &src,
                    )
                {
                    push_claim(
                        &mut req.claims,
                        ent,
                        Predicate::Owns,
                        Some(pname.clone()),
                        String::new(),
                        format!("plan-{}", slugify(&plan.title)),
                        ep,
                        ConfidenceLevel::Medium,
                        src.clone(),
                        String::new(),
                        String::new(),
                    );
                }
                push_claim(
                    &mut req.claims,
                    pname.clone(),
                    Predicate::StatusIs,
                    None,
                    plan.status.clone(),
                    "default".to_owned(),
                    ep,
                    ConfidenceLevel::Medium,
                    src.clone(),
                    plan.reality_check.clone(),
                    String::new(),
                );
                if !plan.target_date_iso.trim().is_empty() {
                    push_claim(
                        &mut req.claims,
                        pname,
                        Predicate::Targets,
                        None,
                        plan.target_date_iso.clone(),
                        "default".to_owned(),
                        ep,
                        ConfidenceLevel::Medium,
                        src,
                        String::new(),
                        String::new(),
                    );
                }
            }
        }

        for blk in proj.blockers {
            let sphere = sphere_or(&blk.scope, KnowledgeSphere::PrimaryCompany);
            let (src, ep) =
                pick_provenance(&blk.source_refs, &blk.provenance, EpistemicKind::Observed);
            let subj = if blk.area.trim().is_empty() {
                primary_company_name.clone()
            } else {
                add_entity(
                    &mut req.entities,
                    &mut seen_entities,
                    &blk.area,
                    EntityKind::Project,
                    sphere,
                    Vec::new(),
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
                let dep_ent = if blk.owner_or_dependency.trim().is_empty() {
                    None
                } else {
                    add_entity(
                        &mut req.entities,
                        &mut seen_entities,
                        &blk.owner_or_dependency,
                        EntityKind::Company,
                        sphere,
                        Vec::new(),
                        "",
                        "",
                        &src,
                    )
                };
                push_claim(
                    &mut req.claims,
                    subject,
                    pred,
                    dep_ent,
                    blk.title.clone(),
                    format!("blk-{}", slugify(&blk.title)),
                    ep,
                    confidence_or(&blk.confidence, ConfidenceLevel::Medium),
                    src,
                    blk.impact.clone(),
                    String::new(),
                );
            }
        }

        // Open loops projected as commitments on their area
        for lp in proj
            .open_loops
            .iter()
            .filter(|l| l.state.is_active())
            .take(16)
        {
            let (src, ep) =
                pick_provenance(&lp.source_refs, &lp.provenance, EpistemicKind::Observed);
            if let Some(area_ent) = add_entity(
                &mut req.entities,
                &mut seen_entities,
                &lp.area,
                EntityKind::Topic,
                KnowledgeSphere::General,
                Vec::new(),
                "",
                "",
                &src,
            ) {
                let explain = if lp.whose_move.trim().is_empty() {
                    lp.suggested_action.clone()
                } else {
                    format!("[whoseMove={}] {}", lp.whose_move, lp.suggested_action)
                };
                push_claim(
                    &mut req.claims,
                    area_ent,
                    Predicate::CommittedTo,
                    None,
                    lp.title.clone(),
                    format!("loop-{}", slugify(&lp.id)),
                    ep,
                    ConfidenceLevel::Medium,
                    src,
                    explain,
                    lp.evidence_date_iso.clone(),
                );
            }
        }

        let has_conflicts = proj
            .executive_dossier
            .is_some_and(|ex| !ex.source_conflicts.is_empty());
        if req.entities.is_empty() && req.claims.is_empty() && !has_conflicts {
            return None;
        }

        Some(req)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "dispatches all 12 controlled assistant.knowledge verbs"
    )]
    async fn invoke_knowledge_action(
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
                let res = self
                    .with_knowledge_read(person, workspace, |book, _, root| {
                        book.status(ws_name, &root.display().to_string())
                    })
                    .await;
                answer(&Ok::<_, String>(res))
            }
            person_knowledge::RECALL => {
                let args: RecallRequest = argument(request, "recall query and options")?;
                let res = self
                    .with_knowledge_read(person, workspace, |book, index, _| {
                        index.recall(book, &args)
                    })
                    .await;
                answer(&Ok::<_, String>(res))
            }
            person_knowledge::GRAPH => {
                let args: GraphRequest = argument(request, "entity name or id and optional hops")?;
                let res = self
                    .with_knowledge_read(person, workspace, |book, index, _| {
                        index.graph(book, &args)
                    })
                    .await;
                answer(&res)
            }
            person_knowledge::READ_BETWEEN_LINES => {
                let args: ReadBetweenLinesRequest =
                    argument_or_default(request, "optional entity or sphere filter")?;
                let res = self
                    .with_knowledge_read(person, workspace, |book, index, _| {
                        book.read_between_lines(&args, index)
                    })
                    .await;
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
                    self.check_graph_response(asking, book, Some(&args))?;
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
                    self.check_graph_response(asking, book, None)?;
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
                    self.check_graph_response(asking, book, None)?;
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
                    self.check_graph_response(asking, book, None)?;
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
                    self.check_graph_response(asking, book, None)?;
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
                    self.check_graph_response(asking, book, None)?;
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
            .await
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
