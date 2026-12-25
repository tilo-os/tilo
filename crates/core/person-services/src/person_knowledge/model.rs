//! Core state, alias resolution, entity merging, bi-temporal slot replacement, authority guards,
//! and zero-LLM deterministic "Read Between the Lines" tension & ripple detection.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tilo_actions::remote::person_device_context::truncate_utf8;
use tilo_actions::remote::person_knowledge::{
    AssertClaimRequest, AssertClaimResult, ClaimRecord, ConceptRecord, ConfidenceLevel,
    ConfirmRequest, ConfirmResult, ContradictionKind, ContradictionRecord, DefineConceptRequest,
    DefineConceptResult, EntityKind, EntityRecord, EpistemicKind, IngestUpdateRequest,
    IngestUpdateResult, KnowledgeAuthority, KnowledgeEventRecord, KnowledgeSphere,
    KnowledgeStatusResult, MergeEntitiesRequest, MergeEntitiesResult, Predicate,
    ReadBetweenLinesRequest, ReadBetweenLinesResult, RippleImpact, SupersedeClaimRequest,
    SupersedeClaimResult, UpsertEntityRequest, UpsertEntityResult,
};

use super::index::KnowledgeIndex;
use crate::person_device_context::open_loops::civil_from_days;

const MAX_EVENTS_STORED: usize = 500;
const MAX_CONTRADICTIONS_STORED: usize = 400;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KnowledgeBook {
    pub concepts: BTreeMap<String, ConceptRecord>,
    pub entities: BTreeMap<String, EntityRecord>,
    pub claims: BTreeMap<String, ClaimRecord>,
    pub contradictions: BTreeMap<String, ContradictionRecord>,
    pub events: Vec<KnowledgeEventRecord>,
    pub merged_into: BTreeMap<String, String>,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, Default)]
pub struct DirtySet {
    pub concepts: BTreeSet<String>,
    pub entities: BTreeSet<String>,
    pub removed_files: Vec<String>,
    pub events: Vec<KnowledgeEventRecord>,
    pub write_contradictions: bool,
    pub write_index: bool,
}

impl DirtySet {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.concepts.is_empty()
            && self.entities.is_empty()
            && self.removed_files.is_empty()
            && self.events.is_empty()
            && !self.write_contradictions
            && !self.write_index
    }
}

#[must_use]
pub fn clean_text(raw: &str, max_bytes: usize) -> String {
    let collapsed = raw
        .chars()
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect::<String>();
    let lines: Vec<String> = collapsed
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    truncate_utf8(&lines.join("\n"), max_bytes)
}

#[must_use]
pub fn clean_one_line(raw: &str, max_bytes: usize) -> String {
    let s = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    truncate_utf8(&s, max_bytes)
}

/// Case-folded, punctuation-stripped normalization key for alias & entity resolution.
#[must_use]
pub fn fold_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_owned()
}

/// Deterministic ASCII filename slug (`a-z0-9-`, max 64 chars).
#[must_use]
pub fn slugify(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    let mut prev_dash = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                if lc.is_ascii_alphanumeric() {
                    out.push(lc);
                    prev_dash = false;
                }
            }
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        let h = blake3::hash(raw.as_bytes()).to_hex();
        format!("item-{}", h.as_str().get(..8).unwrap_or("00000000"))
    } else {
        trimmed.to_owned()
    }
}

#[must_use]
pub fn today_iso(now_ms: i64) -> String {
    let days = now_ms.div_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

#[must_use]
pub fn entity_rel_path(e: &EntityRecord) -> String {
    format!(
        "entities/{}/{}/{}.md",
        e.sphere.as_str(),
        e.kind.as_str(),
        e.slug
    )
}

#[must_use]
pub fn concept_rel_path(c: &ConceptRecord) -> String {
    format!("glossary/{}.md", c.slug)
}

#[must_use]
pub fn event_rel_path(ev: &KnowledgeEventRecord) -> String {
    let date = if ev.at_date.len() >= 10 {
        ev.at_date.get(..10).unwrap_or("unknown")
    } else {
        "unknown"
    };
    let short_id = ev.id.strip_prefix("evt-").unwrap_or(&ev.id);
    let suffix = short_id.get(..6).unwrap_or(short_id);
    format!(
        "events/{}-{}-{}-{suffix}.md",
        date,
        ev.kind.as_str(),
        slugify(&ev.title)
    )
}

/// Whether `claim` was valid at `as_of` (`None` = currently active / unsuperseded;
/// `Some("YYYY-MM-DD")` = bi-temporal valid-time point query `[validFrom, validTo)`).
#[must_use]
pub fn claim_is_active_at(claim: &ClaimRecord, as_of: Option<&str>) -> bool {
    let Some(date) = as_of.map(str::trim).filter(|s| !s.is_empty()) else {
        return claim.superseded_at_ms.is_none();
    };
    let vf = claim.valid_from.trim();
    if !vf.is_empty() && vf > date {
        return false;
    }
    let vt = claim.valid_to.trim();
    if !vt.is_empty() {
        return date < vt;
    }
    match claim.superseded_at_ms {
        None => true,
        Some(ts) => {
            let sup_day = today_iso(ts);
            date < sup_day.as_str()
        }
    }
}

fn stable_id(prefix: &str, seed: &str) -> String {
    let h = blake3::hash(seed.as_bytes()).to_hex();
    format!("{prefix}{}", h.as_str().get(..10).unwrap_or(h.as_str()))
}

fn merge_unique_strings(
    dst: &mut Vec<String>,
    src: &[String],
    skip_folded: &str,
    max_items: usize,
) {
    let mut seen: HashSet<String> = dst.iter().map(|s| fold_key(s)).collect();
    if !skip_folded.is_empty() {
        seen.insert(skip_folded.to_owned());
    }
    for raw in src {
        let cleaned = clean_one_line(raw, 120);
        let folded = fold_key(&cleaned);
        if cleaned.is_empty() || folded.is_empty() || !seen.insert(folded) {
            continue;
        }
        if dst.len() < max_items {
            dst.push(cleaned);
        }
    }
}

fn is_optimistic_status(val: &str) -> bool {
    let low = fold_key(val);
    matches!(
        low.as_str(),
        "on track"
            | "ontrack"
            | "green"
            | "healthy"
            | "shipped"
            | "complete"
            | "completed"
            | "done"
            | "good"
            | "smooth"
    ) || low.contains("on track")
        || low.contains("green")
        || low.contains("healthy")
}

fn is_cooling_trajectory(val: &str) -> bool {
    let low = fold_key(val);
    low.contains("cooling")
        || low.contains("tense")
        || low.contains("neglected")
        || low.contains("stalled")
        || low.contains("at risk")
        || low.contains("strained")
        || low.contains("deteriorating")
}

fn is_degraded_status(val: &str) -> bool {
    let low = fold_key(val);
    low.contains("blocked")
        || low.contains("at risk")
        || low.contains("red")
        || low.contains("drifting")
        || low.contains("delayed")
        || low.contains("slipped")
        || low.contains("stalled")
        || low.contains("overdue")
        || low.contains("critical")
}

fn same_claim_value(a: &ClaimRecord, object_entity_id: Option<&str>, object_literal: &str) -> bool {
    a.object_entity_id.as_deref() == object_entity_id
        && fold_key(&a.object_literal) == fold_key(object_literal)
}

impl KnowledgeBook {
    #[must_use]
    pub fn status(&self, workspace: &str, folder_path: &str) -> KnowledgeStatusResult {
        let count_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let active_claims = self
            .claims
            .values()
            .filter(|c| c.superseded_at_ms.is_none())
            .count();
        let superseded_claims = self.claims.len().saturating_sub(active_claims);
        let open_contradictions = self.contradictions.values().filter(|c| !c.resolved).count();
        KnowledgeStatusResult {
            workspace: workspace.to_owned(),
            folder_path: folder_path.to_owned(),
            concepts_count: count_u32(self.concepts.len()),
            entities_count: count_u32(self.entities.len()),
            active_claims_count: count_u32(active_claims),
            superseded_claims_count: count_u32(superseded_claims),
            open_contradictions_count: count_u32(open_contradictions),
            events_count: count_u32(self.events.len()),
            updated_at_ms: self.updated_at_ms,
        }
    }

    /// Resolve a concept by id, slug, prefLabel, or altLabel (case-folded, punctuation-stripped).
    #[must_use]
    pub fn resolve_concept_id(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if self.concepts.contains_key(trimmed) {
            return Some(trimmed.to_owned());
        }
        let folded = fold_key(trimmed);
        let slug = slugify(trimmed);
        for c in self.concepts.values() {
            if c.slug == slug
                || fold_key(&c.pref_label) == folded
                || c.alt_labels.iter().any(|a| fold_key(a) == folded)
            {
                return Some(c.id.clone());
            }
        }
        None
    }

    /// Resolve an entity by id (following `merged_into`), slug, canonicalName, alias,
    /// `"Name <email>"` participant formatting, or normalized phone digits.
    #[must_use]
    pub fn resolve_entity_id(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut cursor = trimmed;
        for _ in 0..8 {
            if let Some(next) = self.merged_into.get(cursor) {
                cursor = next.as_str();
            } else {
                break;
            }
        }
        if self.entities.contains_key(cursor) {
            return Some(cursor.to_owned());
        }
        let find_by_key = |needle: &str| -> Option<String> {
            let folded = fold_key(needle);
            let slug = slugify(needle);
            if folded.is_empty() {
                return None;
            }
            for e in self.entities.values() {
                if e.slug == slug
                    || fold_key(&e.canonical_name) == folded
                    || e.aliases.iter().any(|a| fold_key(a) == folded)
                {
                    return Some(e.id.clone());
                }
            }
            None
        };
        if let Some(hit) = find_by_key(cursor) {
            return Some(hit);
        }
        // Handle `"Name <email@domain>"` formatted strings by trying email first, then display name.
        if let Some(lt) = cursor.find('<')
            && let Some(rest) = cursor.get(lt.saturating_add(1)..)
            && let Some(gt) = rest.find('>')
        {
            let email = rest.get(..gt).unwrap_or("").trim();
            if email.contains('@')
                && let Some(hit) = find_by_key(email)
            {
                return Some(hit);
            }
            let name_part = cursor.get(..lt).unwrap_or("").trim();
            if !name_part.is_empty()
                && let Some(hit) = find_by_key(name_part)
            {
                return Some(hit);
            }
        }
        // Handle normalized phone numbers (match last 10 digits against stored phone aliases).
        let digits: String = cursor.chars().filter(char::is_ascii_digit).collect();
        if digits.len() >= 10 {
            let suffix = digits
                .get(digits.len().saturating_sub(10)..)
                .unwrap_or(&digits);
            if let Some(hit) = find_by_key(suffix) {
                return Some(hit);
            }
        }
        None
    }

    fn unique_concept_slug(&self, base: &str, ignore_id: Option<&str>) -> String {
        let mut candidate = slugify(base);
        let mut n = 2_u32;
        while self
            .concepts
            .values()
            .any(|c| c.slug == candidate && ignore_id != Some(c.id.as_str()))
        {
            candidate = format!("{}-{n}", slugify(base));
            n = n.saturating_add(1);
        }
        candidate
    }

    fn unique_entity_slug(
        &self,
        sphere: KnowledgeSphere,
        kind: EntityKind,
        base: &str,
        ignore_id: Option<&str>,
    ) -> String {
        let mut candidate = slugify(base);
        let mut n = 2_u32;
        while self.entities.values().any(|e| {
            e.sphere == sphere
                && e.kind == kind
                && e.slug == candidate
                && ignore_id != Some(e.id.as_str())
        }) {
            candidate = format!("{}-{n}", slugify(base));
            n = n.saturating_add(1);
        }
        candidate
    }

    #[allow(
        clippy::too_many_arguments,
        clippy::needless_pass_by_value,
        reason = "internal helper populating all ContradictionRecord fields"
    )]
    pub(super) fn record_contradiction(
        &mut self,
        id_seed: &str,
        kind: ContradictionKind,
        subject_id: &str,
        headline: String,
        detail: String,
        claim_ids: Vec<String>,
        source_refs: Vec<String>,
        now_ms: i64,
        dirty: &mut DirtySet,
    ) -> Option<ContradictionRecord> {
        let id = stable_id("ctr-", id_seed);
        if let Some(existing) = self.contradictions.get_mut(&id) {
            if !existing.resolved {
                let mut changed = false;
                for cid in claim_ids {
                    if !existing.claim_ids.contains(&cid) {
                        existing.claim_ids.push(cid);
                        changed = true;
                    }
                }
                for sr in source_refs {
                    if !sr.is_empty() && !existing.source_refs.contains(&sr) {
                        existing.source_refs.push(sr);
                        changed = true;
                    }
                }
                if changed {
                    existing.detail = detail;
                    dirty.write_contradictions = true;
                }
                return Some(existing.clone());
            }
            return None;
        }
        let rec = ContradictionRecord {
            id: id.clone(),
            kind,
            subject_id: subject_id.to_owned(),
            headline: clean_one_line(&headline, 180),
            detail: clean_text(&detail, 600),
            claim_ids,
            source_refs,
            resolved: false,
            resolution: String::new(),
            detected_at_ms: now_ms,
            resolved_at_ms: None,
            resolved_by: String::new(),
        };
        self.contradictions.insert(id, rec.clone());
        self.trim_contradictions();
        dirty.write_contradictions = true;
        dirty.write_index = true;
        if !subject_id.is_empty() {
            dirty.entities.insert(subject_id.to_owned());
        }
        Some(rec)
    }

    fn trim_contradictions(&mut self) {
        if self.contradictions.len() <= MAX_CONTRADICTIONS_STORED {
            return;
        }
        let mut resolved_ids: Vec<(i64, String)> = self
            .contradictions
            .values()
            .filter(|c| c.resolved)
            .map(|c| (c.resolved_at_ms.unwrap_or(c.detected_at_ms), c.id.clone()))
            .collect();
        resolved_ids.sort_by_key(|(ts, _)| *ts);
        for (_, id) in resolved_ids {
            if self.contradictions.len() <= MAX_CONTRADICTIONS_STORED {
                break;
            }
            self.contradictions.remove(&id);
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "concept creation, alias dedup, authority guard, and index update"
    )]
    pub fn define_concept(
        &mut self,
        req: &DefineConceptRequest,
        caller_authority: KnowledgeAuthority,
        actor: &str,
        now_ms: i64,
        index: &mut KnowledgeIndex,
        dirty: &mut DirtySet,
    ) -> Result<DefineConceptResult, String> {
        let pref_label = clean_one_line(&req.pref_label, 120);
        let definition = clean_text(&req.definition, 2_000);
        let source_ref = clean_one_line(&req.source_ref, 200);
        if pref_label.is_empty() {
            return Err("define-concept requires a non-empty prefLabel.".to_owned());
        }
        if definition.is_empty() {
            return Err("define-concept requires an actual non-empty definition.".to_owned());
        }
        if source_ref.is_empty() {
            return Err("define-concept requires a mandatory sourceRef.".to_owned());
        }
        let eff_auth = effective_authority(caller_authority, req.authority);
        let scope_note = clean_text(&req.scope_note, 1_200);
        let excerpt = clean_text(&req.excerpt, 600);

        let existing_id = self.resolve_concept_id(&pref_label).or_else(|| {
            req.alt_labels
                .iter()
                .find_map(|a| self.resolve_concept_id(a))
        });

        if let Some(cid) = existing_id
            && let Some(existing) = self.concepts.get(&cid).cloned()
        {
            let diff_def = fold_key(&existing.definition) != fold_key(&definition);
            let diff_scope =
                !scope_note.is_empty() && fold_key(&existing.scope_note) != fold_key(&scope_note);
            if !eff_auth.may_overwrite(existing.authority) && (diff_def || diff_scope) {
                let conflict = self.record_contradiction(
                    &format!("auth-concept|{cid}|{}", fold_key(&definition)),
                    ContradictionKind::AuthorityConflict,
                    "",
                    format!(
                        "Authority conflict on concept '{}' ({} cannot overwrite {})",
                        existing.pref_label,
                        eff_auth.as_str(),
                        existing.authority.as_str()
                    ),
                    format!(
                        "Kept {} definition: \"{}\". Proposed ({}, ref {}): \"{}\".",
                        existing.authority.as_str(),
                        clean_one_line(&existing.definition, 200),
                        eff_auth.as_str(),
                        source_ref,
                        clean_one_line(&definition, 200)
                    ),
                    Vec::new(),
                    vec![existing.source_ref.clone(), source_ref],
                    now_ms,
                    dirty,
                );
                self.updated_at_ms = now_ms;
                return Ok(DefineConceptResult {
                    concept: existing,
                    created: false,
                    authority_conflict: true,
                    contradiction: conflict,
                    dirty_files: Vec::new(),
                });
            }

            let mut updated = existing;
            let mut changed = false;
            if eff_auth.may_overwrite(updated.authority) {
                if updated.definition != definition {
                    updated.definition = definition;
                    changed = true;
                }
                if !scope_note.is_empty() && updated.scope_note != scope_note {
                    updated.scope_note = scope_note;
                    changed = true;
                }
                if updated.authority.rank() < eff_auth.rank() {
                    updated.authority = eff_auth;
                    changed = true;
                }
                if !excerpt.is_empty() && updated.excerpt != excerpt {
                    updated.excerpt = excerpt;
                    changed = true;
                }
                if updated.source_ref != source_ref {
                    updated.source_ref = source_ref;
                    changed = true;
                }
                if req.sphere != KnowledgeSphere::General && updated.sphere != req.sphere {
                    updated.sphere = req.sphere;
                    changed = true;
                }
            }
            let pref_folded = fold_key(&updated.pref_label);
            let before_alts = updated.alt_labels.len();
            if fold_key(&pref_label) != pref_folded {
                merge_unique_strings(&mut updated.alt_labels, &[pref_label], &pref_folded, 32);
            }
            merge_unique_strings(&mut updated.alt_labels, &req.alt_labels, &pref_folded, 32);
            merge_unique_strings(&mut updated.broader, &req.broader, "", 16);
            merge_unique_strings(&mut updated.narrower, &req.narrower, "", 16);
            merge_unique_strings(&mut updated.related, &req.related, "", 24);
            if updated.alt_labels.len() != before_alts {
                changed = true;
            }
            if changed {
                updated.by = clean_one_line(actor, 64);
                updated.updated_at_ms = now_ms;
                self.updated_at_ms = now_ms;
                self.concepts.insert(cid.clone(), updated.clone());
                index.reindex_concept(&updated);
                dirty.concepts.insert(cid);
                dirty.write_index = true;
            }
            return Ok(DefineConceptResult {
                concept: updated,
                created: false,
                authority_conflict: false,
                contradiction: None,
                dirty_files: Vec::new(),
            });
        }

        let slug = self.unique_concept_slug(&pref_label, None);
        let mut id = stable_id("con-", &format!("concept|{}", fold_key(&pref_label)));
        if self.concepts.contains_key(&id) {
            id = stable_id("con-", &format!("concept|{slug}|{now_ms}"));
        }
        let pref_folded = fold_key(&pref_label);
        let mut alt_labels = Vec::new();
        merge_unique_strings(&mut alt_labels, &req.alt_labels, &pref_folded, 32);
        let mut broader = Vec::new();
        merge_unique_strings(&mut broader, &req.broader, "", 16);
        let mut narrower = Vec::new();
        merge_unique_strings(&mut narrower, &req.narrower, "", 16);
        let mut related = Vec::new();
        merge_unique_strings(&mut related, &req.related, "", 24);

        let rec = ConceptRecord {
            id: id.clone(),
            slug,
            pref_label,
            alt_labels,
            definition,
            scope_note,
            sphere: req.sphere,
            broader,
            narrower,
            related,
            source_ref,
            excerpt,
            authority: eff_auth,
            by: clean_one_line(actor, 64),
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        };
        self.concepts.insert(id.clone(), rec.clone());
        self.updated_at_ms = now_ms;
        index.reindex_concept(&rec);
        dirty.concepts.insert(id);
        dirty.write_index = true;
        Ok(DefineConceptResult {
            concept: rec,
            created: true,
            authority_conflict: false,
            contradiction: None,
            dirty_files: Vec::new(),
        })
    }

    pub(super) fn upsert_target(&self, req: &UpsertEntityRequest) -> (String, Option<String>) {
        let canonical_name = clean_one_line(&req.canonical_name, 140);
        let existing_id = self
            .resolve_entity_id(&canonical_name)
            .or_else(|| req.aliases.iter().find_map(|a| self.resolve_entity_id(a)));
        (canonical_name, existing_id)
    }

    pub fn upsert_entity(
        &mut self,
        req: &UpsertEntityRequest,
        caller_authority: KnowledgeAuthority,
        actor: &str,
        now_ms: i64,
        index: &mut KnowledgeIndex,
        dirty: &mut DirtySet,
    ) -> Result<UpsertEntityResult, String> {
        self.upsert_resolved(
            req,
            self.upsert_target(req),
            caller_authority,
            actor,
            now_ms,
            index,
            dirty,
        )
    }

    /// The profile pass resolves typed identities strictly before applying the same
    /// upsert. Keep the public action's normal lookup and authority checks intact.
    #[allow(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "resolved entity mastering, authority guard, and reindexing"
    )]
    pub(super) fn upsert_resolved(
        &mut self,
        req: &UpsertEntityRequest,
        (canonical_name, existing_id): (String, Option<String>),
        caller_authority: KnowledgeAuthority,
        actor: &str,
        now_ms: i64,
        index: &mut KnowledgeIndex,
        dirty: &mut DirtySet,
    ) -> Result<UpsertEntityResult, String> {
        let source_ref = clean_one_line(&req.source_ref, 200);
        if canonical_name.is_empty() {
            return Err("upsert-entity requires a non-empty canonicalName.".to_owned());
        }
        if source_ref.is_empty() {
            return Err("upsert-entity requires a mandatory sourceRef.".to_owned());
        }
        let eff_auth = effective_authority(caller_authority, req.authority);
        let summary = clean_text(&req.summary, 1_500);
        let status = clean_one_line(&req.status, 80);

        if let Some(eid) = existing_id
            && let Some(existing) = self.entities.get(&eid).cloned()
        {
            let old_path = entity_rel_path(&existing);
            let mut updated = existing;
            let mut changed = false;
            let may_over = eff_auth.may_overwrite(updated.authority);
            if may_over {
                if !summary.is_empty() && updated.summary != summary {
                    updated.summary = summary;
                    changed = true;
                }
                if !status.is_empty() && updated.status != status {
                    updated.status = status;
                    changed = true;
                }
                if req.sphere != KnowledgeSphere::General && updated.sphere != req.sphere {
                    updated.sphere = req.sphere;
                    changed = true;
                }
                if updated.kind == EntityKind::Topic && req.kind != EntityKind::Topic {
                    updated.kind = req.kind;
                    changed = true;
                }
                if updated.authority.rank() < eff_auth.rank() {
                    updated.authority = eff_auth;
                    changed = true;
                }
                if updated.source_ref != source_ref {
                    updated.source_ref = source_ref;
                    changed = true;
                }
            } else {
                if updated.summary.is_empty() && !summary.is_empty() {
                    updated.summary = summary;
                    changed = true;
                }
                if updated.status.is_empty() && !status.is_empty() {
                    updated.status = status;
                    changed = true;
                }
            }
            let canon_folded = fold_key(&updated.canonical_name);
            let prev_aliases = updated.aliases.len();
            if fold_key(&canonical_name) != canon_folded {
                merge_unique_strings(&mut updated.aliases, &[canonical_name], &canon_folded, 40);
            }
            merge_unique_strings(&mut updated.aliases, &req.aliases, &canon_folded, 40);
            if updated.aliases.len() != prev_aliases {
                changed = true;
            }
            for (k, v) in &req.attributes {
                let ck = clean_one_line(k, 64);
                let cv = clean_one_line(v, 240);
                if ck.is_empty() || cv.is_empty() {
                    continue;
                }
                if (may_over || !updated.attributes.contains_key(&ck))
                    && updated.attributes.get(&ck).map(String::as_str) != Some(cv.as_str())
                {
                    updated.attributes.insert(ck, cv);
                    changed = true;
                }
            }
            if changed {
                let new_path = entity_rel_path(&updated);
                if new_path != old_path {
                    dirty.removed_files.push(old_path);
                }
                updated.by = clean_one_line(actor, 64);
                updated.updated_at_ms = now_ms;
                self.updated_at_ms = now_ms;
                self.entities.insert(eid.clone(), updated.clone());
                index.reindex_entity(self, &updated);
                dirty.entities.insert(eid);
                dirty.write_index = true;
            }
            return Ok(UpsertEntityResult {
                entity: updated,
                created: false,
                dirty_files: Vec::new(),
            });
        }

        let slug = self.unique_entity_slug(req.sphere, req.kind, &canonical_name, None);
        let mut id = stable_id(
            "ent-",
            &format!("{}|{}", req.kind.as_str(), fold_key(&canonical_name)),
        );
        if self.entities.contains_key(&id) || self.merged_into.contains_key(&id) {
            id = stable_id("ent-", &format!("{}|{slug}|{now_ms}", req.kind.as_str()));
        }
        let canon_folded = fold_key(&canonical_name);
        let mut aliases = Vec::new();
        merge_unique_strings(&mut aliases, &req.aliases, &canon_folded, 40);
        let mut attributes = BTreeMap::new();
        for (k, v) in &req.attributes {
            let ck = clean_one_line(k, 64);
            let cv = clean_one_line(v, 240);
            if !ck.is_empty() && !cv.is_empty() && attributes.len() < 40 {
                attributes.insert(ck, cv);
            }
        }
        let rec = EntityRecord {
            id: id.clone(),
            slug,
            kind: req.kind,
            sphere: req.sphere,
            canonical_name,
            aliases,
            summary,
            status,
            attributes,
            source_ref,
            authority: eff_auth,
            by: clean_one_line(actor, 64),
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        };
        self.entities.insert(id.clone(), rec.clone());
        self.updated_at_ms = now_ms;
        index.reindex_entity(self, &rec);
        dirty.entities.insert(id);
        dirty.write_index = true;
        Ok(UpsertEntityResult {
            entity: rec,
            created: true,
            dirty_files: Vec::new(),
        })
    }

    #[allow(
        clippy::too_many_lines,
        reason = "atomic entity merge rewiring redirects, claims, slots, and contradictions"
    )]
    pub fn merge_entities(
        &mut self,
        req: &MergeEntitiesRequest,
        actor: &str,
        now_ms: i64,
        index: &mut KnowledgeIndex,
        dirty: &mut DirtySet,
    ) -> Result<MergeEntitiesResult, String> {
        let from_id = self
            .resolve_entity_id(&req.from_id)
            .ok_or_else(|| format!("Source entity '{}' not found.", req.from_id.trim()))?;
        let into_id = self
            .resolve_entity_id(&req.into_id)
            .ok_or_else(|| format!("Target entity '{}' not found.", req.into_id.trim()))?;
        if from_id == into_id {
            return Err("fromId and intoId resolve to the same entity.".to_owned());
        }
        let from_ent = self
            .entities
            .remove(&from_id)
            .ok_or_else(|| format!("Entity '{from_id}' missing."))?;
        let old_rel = entity_rel_path(&from_ent);
        index.remove_entity(&from_id);

        let mut into_ent = self
            .entities
            .get(&into_id)
            .cloned()
            .ok_or_else(|| format!("Target entity '{into_id}' missing."))?;

        let canon_folded = fold_key(&into_ent.canonical_name);
        let mut incoming_aliases = vec![from_ent.canonical_name.clone(), from_ent.id.clone()];
        incoming_aliases.extend(from_ent.aliases.iter().cloned());
        merge_unique_strings(&mut into_ent.aliases, &incoming_aliases, &canon_folded, 64);
        if into_ent.summary.is_empty() && !from_ent.summary.is_empty() {
            into_ent.summary = from_ent.summary;
        }
        if into_ent.status.is_empty() && !from_ent.status.is_empty() {
            into_ent.status = from_ent.status;
        }
        for (k, v) in from_ent.attributes {
            into_ent.attributes.entry(k).or_insert(v);
        }
        if from_ent.authority.rank() > into_ent.authority.rank() {
            into_ent.authority = from_ent.authority;
        }
        into_ent.by = clean_one_line(actor, 64);
        into_ent.updated_at_ms = now_ms;
        self.entities.insert(into_id.clone(), into_ent.clone());

        // Update redirect chain so any older retired ids point directly to `into_id`.
        for dst in self.merged_into.values_mut() {
            if dst == &from_id {
                dst.clone_from(&into_id);
            }
        }
        self.merged_into.insert(from_id.clone(), into_id.clone());

        // Rewire all claims touching `from_id`.
        let mut claims_rewired = 0_u32;
        let mut touched_entities: BTreeSet<String> = BTreeSet::new();
        touched_entities.insert(into_id.clone());
        let claim_ids: Vec<String> = self.claims.keys().cloned().collect();
        let today = today_iso(now_ms);
        for cid in claim_ids {
            let Some(mut claim) = self.claims.get(&cid).cloned() else {
                continue;
            };
            let mut moved = false;
            if claim.subject_id == from_id {
                claim.subject_id.clone_from(&into_id);
                moved = true;
            }
            if claim.object_entity_id.as_deref() == Some(from_id.as_str()) {
                claim.object_entity_id = Some(into_id.clone());
                moved = true;
            }
            if !moved {
                continue;
            }
            claims_rewired = claims_rewired.saturating_add(1);
            touched_entities.insert(claim.subject_id.clone());
            if let Some(obj) = &claim.object_entity_id {
                touched_entities.insert(obj.clone());
            }
            // Prevent duplicate active slot collisions after rewire.
            if claim.superseded_at_ms.is_none()
                && let Some(existing_active_id) =
                    index.active_slot(&claim.subject_id, claim.predicate, &claim.slot_key)
                && existing_active_id != claim.id
                && let Some(existing_active) = self.claims.get(&existing_active_id).cloned()
            {
                let incoming_wins = claim.authority.rank() > existing_active.authority.rank()
                    || (claim.authority.rank() == existing_active.authority.rank()
                        && claim.recorded_at_ms > existing_active.recorded_at_ms);
                if incoming_wins {
                    if let Some(old_mut) = self.claims.get_mut(&existing_active_id) {
                        old_mut.superseded_at_ms = Some(now_ms);
                        old_mut.superseded_by = Some(claim.id.clone());
                        if old_mut.valid_to.is_empty() {
                            old_mut.valid_to.clone_from(&today);
                        }
                    }
                    claim.supersedes = Some(existing_active_id);
                } else {
                    claim.superseded_at_ms = Some(now_ms);
                    claim.superseded_by = Some(existing_active_id);
                    if claim.valid_to.is_empty() {
                        claim.valid_to.clone_from(&today);
                    }
                }
            }
            self.claims.insert(cid, claim);
        }

        // Rewire contradictions touching `from_id`.
        let mut contradictions_rewired = 0_u32;
        for ctr in self.contradictions.values_mut() {
            if ctr.subject_id == from_id {
                ctr.subject_id.clone_from(&into_id);
                contradictions_rewired = contradictions_rewired.saturating_add(1);
                dirty.write_contradictions = true;
            }
        }

        // Rebuild adjacency cleanly from current book (merges are rare and atomic).
        index.rebuild(self);
        self.updated_at_ms = now_ms;
        dirty.removed_files.push(old_rel.clone());
        for eid in touched_entities {
            dirty.entities.insert(eid);
        }
        dirty.write_index = true;

        Ok(MergeEntitiesResult {
            merged_into: into_ent,
            retired_id: from_id,
            claims_rewired,
            contradictions_rewired,
            removed_files: vec![old_rel],
            dirty_files: Vec::new(),
        })
    }

    #[allow(
        clippy::too_many_lines,
        reason = "bi-temporal O(1) slot claim assertion with authority guard and deterministic subtext detector"
    )]
    pub fn assert_claim(
        &mut self,
        req: &AssertClaimRequest,
        caller_authority: KnowledgeAuthority,
        actor: &str,
        now_ms: i64,
        index: &mut KnowledgeIndex,
        dirty: &mut DirtySet,
    ) -> Result<AssertClaimResult, String> {
        let source_ref = clean_one_line(&req.source_ref, 240);
        if source_ref.is_empty() {
            return Err("assert-claim requires a mandatory sourceRef.".to_owned());
        }
        let subject_id = self.resolve_entity_id(&req.subject).ok_or_else(|| {
            format!(
                "Subject entity '{}' not found; call upsert-entity first.",
                req.subject.trim()
            )
        })?;
        let object_entity_id = match req.object_entity.as_deref().map(str::trim) {
            Some(obj) if !obj.is_empty() => Some(self.resolve_entity_id(obj).ok_or_else(|| {
                format!("Object entity '{obj}' not found; call upsert-entity first.")
            })?),
            _ => None,
        };
        let object_literal = clean_text(&req.object_literal, 1_000);
        if object_entity_id.is_none() && object_literal.is_empty() {
            return Err(
                "assert-claim requires either objectEntity or a non-empty objectLiteral."
                    .to_owned(),
            );
        }
        let eff_auth = effective_authority(caller_authority, req.authority);
        let valid_from = {
            let vf = clean_one_line(&req.valid_from, 32);
            if vf.is_empty() { today_iso(now_ms) } else { vf }
        };
        let slot_key = compute_slot_key(
            req.predicate,
            &req.slot_key,
            object_entity_id.as_deref(),
            &object_literal,
        );

        let mut superseded_claim_id: Option<String> = None;
        if let Some(existing_id) = index.active_slot(&subject_id, req.predicate, &slot_key)
            && let Some(existing) = self.claims.get(&existing_id).cloned()
        {
            if same_claim_value(&existing, object_entity_id.as_deref(), &object_literal)
                && existing.epistemic == req.epistemic
            {
                // Idempotent assertion: upgrade authority/confidence if stronger, else leave intact.
                let mut updated = existing;
                let mut changed = false;
                if eff_auth.rank() > updated.authority.rank() {
                    updated.authority = eff_auth;
                    updated.by = clean_one_line(actor, 64);
                    changed = true;
                }
                if !req.explanation.trim().is_empty() && updated.explanation.is_empty() {
                    updated.explanation = clean_text(&req.explanation, 800);
                    changed = true;
                }
                if changed {
                    self.claims.insert(existing_id, updated.clone());
                    self.updated_at_ms = now_ms;
                    if let Some(e) = self.entities.get(&subject_id).cloned() {
                        index.reindex_entity(self, &e);
                    }
                    dirty.entities.insert(subject_id);
                }
                return Ok(AssertClaimResult {
                    claim: updated,
                    replaced: false,
                    superseded_claim_id: None,
                    authority_conflict: false,
                    contradictions_flagged: Vec::new(),
                    ripples: Vec::new(),
                    dirty_files: Vec::new(),
                });
            }

            if !eff_auth.may_overwrite(existing.authority) {
                let subj_name = self.entity_name(&subject_id);
                let proposed_desc =
                    self.describe_claim_object(object_entity_id.as_deref(), &object_literal);
                let kept_desc = self.describe_claim_object(
                    existing.object_entity_id.as_deref(),
                    &existing.object_literal,
                );
                let conflict = self.record_contradiction(
                    &format!(
                        "auth-claim|{subject_id}|{}|{slot_key}|{}",
                        req.predicate.as_str(),
                        fold_key(&proposed_desc)
                    ),
                    ContradictionKind::AuthorityConflict,
                    &subject_id,
                    format!(
                        "Authority conflict on {subj_name} ({}.{})",
                        req.predicate.as_str(),
                        slot_key
                    ),
                    format!(
                        "Kept {} claim: '{}' [{}]. Refused {} overwrite with '{}' [{}].",
                        existing.authority.as_str(),
                        kept_desc,
                        existing.source_ref,
                        eff_auth.as_str(),
                        proposed_desc,
                        source_ref
                    ),
                    vec![existing.id.clone()],
                    vec![existing.source_ref.clone(), source_ref],
                    now_ms,
                    dirty,
                );
                self.updated_at_ms = now_ms;
                return Ok(AssertClaimResult {
                    claim: existing,
                    replaced: false,
                    superseded_claim_id: None,
                    authority_conflict: true,
                    contradictions_flagged: conflict.into_iter().collect(),
                    ripples: Vec::new(),
                    dirty_files: Vec::new(),
                });
            }

            superseded_claim_id = Some(existing_id);
        }

        let seq = self.claims.len();
        let mut new_id = stable_id(
            "clm-",
            &format!(
                "{subject_id}|{}|{slot_key}|{valid_from}|{now_ms}|{seq}",
                req.predicate.as_str()
            ),
        );
        if self.claims.contains_key(&new_id) {
            new_id = crate::person_doc_store::short_id("clm-", 10);
        }

        if let Some(old_id) = &superseded_claim_id
            && let Some(old) = self.claims.get_mut(old_id)
        {
            old.superseded_at_ms = Some(now_ms);
            old.superseded_by = Some(new_id.clone());
            if old.valid_to.is_empty() {
                old.valid_to.clone_from(&valid_from);
            }
            let old_snapshot = old.clone();
            index.supersede_claim_in_index(&old_snapshot);
        }

        let claim = ClaimRecord {
            id: new_id.clone(),
            subject_id: subject_id.clone(),
            predicate: req.predicate,
            object_entity_id: object_entity_id.clone(),
            object_literal,
            slot_key,
            explanation: clean_text(&req.explanation, 800),
            epistemic: req.epistemic,
            confidence: req.confidence,
            blind_spots: clean_text(&req.blind_spots, 400),
            source_ref,
            excerpt: clean_text(&req.excerpt, 600),
            authority: eff_auth,
            by: clean_one_line(actor, 64),
            valid_from,
            valid_to: String::new(),
            recorded_at_ms: now_ms,
            superseded_at_ms: None,
            superseded_by: None,
            supersedes: superseded_claim_id.clone(),
        };

        // Mirror `StatusIs` onto `entity.status` for crisp Markdown headers.
        if claim.predicate == Predicate::StatusIs
            && let Some(ent) = self.entities.get_mut(&subject_id)
            && eff_auth.may_overwrite(ent.authority)
        {
            ent.status = clean_one_line(&claim.object_literal, 80);
            ent.updated_at_ms = now_ms;
        }

        self.claims.insert(new_id, claim.clone());
        self.updated_at_ms = now_ms;
        index.index_claim(&claim);
        if let Some(e) = self.entities.get(&subject_id).cloned() {
            index.reindex_entity(self, &e);
        }
        dirty.entities.insert(subject_id.clone());
        if let Some(obj) = &object_entity_id {
            if let Some(obj_ent) = self.entities.get(obj).cloned() {
                index.reindex_entity(self, &obj_ent);
            }
            dirty.entities.insert(obj.clone());
        }
        dirty.write_index = true;

        // Zero-LLM deterministic "Read Between the Lines" detection & ripple propagation.
        let (contradictions_flagged, ripples) =
            self.detect_subtext_after_claim(&claim, now_ms, index, dirty);

        Ok(AssertClaimResult {
            claim,
            replaced: superseded_claim_id.is_some(),
            superseded_claim_id,
            authority_conflict: false,
            contradictions_flagged,
            ripples,
            dirty_files: Vec::new(),
        })
    }

    pub fn supersede_claim(
        &mut self,
        req: &SupersedeClaimRequest,
        caller_authority: KnowledgeAuthority,
        actor: &str,
        now_ms: i64,
        index: &mut KnowledgeIndex,
        dirty: &mut DirtySet,
    ) -> Result<SupersedeClaimResult, String> {
        let cid = req.claim_id.trim();
        let existing = self
            .claims
            .get(cid)
            .cloned()
            .ok_or_else(|| format!("Claim '{cid}' not found."))?;
        if !caller_authority.may_overwrite(existing.authority) {
            return Err(format!(
                "Cannot supersede {}-confirmed claim '{}' with {} authority.",
                existing.authority.as_str(),
                cid,
                caller_authority.as_str()
            ));
        }
        let valid_to = {
            let vt = clean_one_line(&req.valid_to, 32);
            if vt.is_empty() { today_iso(now_ms) } else { vt }
        };
        if let Some(c) = self.claims.get_mut(cid) {
            c.superseded_at_ms = Some(now_ms);
            c.valid_to = valid_to;
            if !req.reason.trim().is_empty() {
                let reason = clean_one_line(&req.reason, 240);
                if c.explanation.is_empty() {
                    c.explanation = format!("Superseded: {reason}");
                } else {
                    let _ = write!(c.explanation, " | Superseded: {reason}");
                }
            }
            let snap = c.clone();
            index.supersede_claim_in_index(&snap);
        }
        dirty.entities.insert(existing.subject_id.clone());
        if let Some(obj) = &existing.object_entity_id {
            dirty.entities.insert(obj.clone());
        }
        dirty.write_index = true;
        self.updated_at_ms = now_ms;

        let mut replacement_claim = None;
        let mut contradictions_flagged = Vec::new();
        let mut ripples = Vec::new();

        if let Some(repl) = &req.replacement {
            let res = self.assert_claim(repl, caller_authority, actor, now_ms, index, dirty)?;
            let repl_id = res.claim.id.clone();
            if let Some(old) = self.claims.get_mut(cid) {
                old.superseded_by = Some(repl_id.clone());
            }
            if let Some(new_c) = self.claims.get_mut(&repl_id)
                && new_c.supersedes.is_none()
            {
                new_c.supersedes = Some(cid.to_owned());
            }
            replacement_claim = self.claims.get(&repl_id).cloned();
            contradictions_flagged = res.contradictions_flagged;
            ripples = res.ripples;
        }

        if let Some(e) = self.entities.get(&existing.subject_id).cloned() {
            index.reindex_entity(self, &e);
        }

        let superseded = self.claims.get(cid).cloned().unwrap_or(existing);

        Ok(SupersedeClaimResult {
            superseded,
            replacement: replacement_claim,
            contradictions_flagged,
            ripples,
            dirty_files: Vec::new(),
        })
    }

    #[allow(
        clippy::too_many_lines,
        reason = "atomic batch delta ingest across concepts, entities, supersessions, claims, and event log"
    )]
    pub fn ingest_update(
        &mut self,
        req: &IngestUpdateRequest,
        caller_authority: KnowledgeAuthority,
        actor: &str,
        now_ms: i64,
        index: &mut KnowledgeIndex,
        dirty: &mut DirtySet,
    ) -> Result<IngestUpdateResult, String> {
        let start = Instant::now();
        let title = clean_one_line(&req.title, 160);
        let source_ref = clean_one_line(&req.source_ref, 240);
        if title.is_empty() {
            return Err("ingest-update requires a non-empty title.".to_owned());
        }
        if source_ref.is_empty() {
            return Err("ingest-update requires a mandatory sourceRef.".to_owned());
        }
        let at_date = {
            let d = clean_one_line(&req.at_date, 32);
            if d.is_empty() { today_iso(now_ms) } else { d }
        };

        let mut concepts_touched = 0_u32;
        let mut entities_touched = 0_u32;
        let mut claims_added = 0_u32;
        let mut claims_superseded = 0_u32;
        let mut contradictions_flagged = Vec::new();
        let mut seen_ctr: HashSet<String> = HashSet::new();
        let mut ripples = Vec::new();
        let mut seen_ripples: HashSet<(String, String)> = HashSet::new();

        for c in &req.concepts {
            let mut c_req = c.clone();
            if c_req.source_ref.trim().is_empty() {
                c_req.source_ref.clone_from(&source_ref);
            }
            let res = self.define_concept(&c_req, caller_authority, actor, now_ms, index, dirty)?;
            concepts_touched = concepts_touched.saturating_add(1);
            if let Some(ctr) = res.contradiction
                && seen_ctr.insert(ctr.id.clone())
            {
                contradictions_flagged.push(ctr);
            }
        }

        for e in &req.entities {
            let mut e_req = e.clone();
            if e_req.source_ref.trim().is_empty() {
                e_req.source_ref.clone_from(&source_ref);
            }
            let _ = self.upsert_entity(&e_req, caller_authority, actor, now_ms, index, dirty)?;
            entities_touched = entities_touched.saturating_add(1);
        }

        for s in &req.supersede {
            let mut s_req = s.clone();
            if s_req.valid_to.trim().is_empty() {
                s_req.valid_to.clone_from(&at_date);
            }
            if let Some(repl) = &mut s_req.replacement {
                if repl.source_ref.trim().is_empty() {
                    repl.source_ref.clone_from(&source_ref);
                }
                if repl.valid_from.trim().is_empty() {
                    repl.valid_from.clone_from(&at_date);
                }
            }
            let res =
                self.supersede_claim(&s_req, caller_authority, actor, now_ms, index, dirty)?;
            claims_superseded = claims_superseded.saturating_add(1);
            if res.replacement.is_some() {
                claims_added = claims_added.saturating_add(1);
            }
            for ctr in res.contradictions_flagged {
                if seen_ctr.insert(ctr.id.clone()) {
                    contradictions_flagged.push(ctr);
                }
            }
            for r in res.ripples {
                if seen_ripples.insert((r.affected_entity_id.clone(), r.via_claim_id.clone())) {
                    ripples.push(r);
                }
            }
        }

        for cl in &req.claims {
            let mut cl_req = cl.clone();
            if cl_req.source_ref.trim().is_empty() {
                cl_req.source_ref.clone_from(&source_ref);
            }
            if cl_req.valid_from.trim().is_empty() {
                cl_req.valid_from.clone_from(&at_date);
            }
            let res = self.assert_claim(&cl_req, caller_authority, actor, now_ms, index, dirty)?;
            if !res.authority_conflict {
                claims_added = claims_added.saturating_add(1);
            }
            if res.replaced {
                claims_superseded = claims_superseded.saturating_add(1);
            }
            for ctr in res.contradictions_flagged {
                if seen_ctr.insert(ctr.id.clone()) {
                    contradictions_flagged.push(ctr);
                }
            }
            for r in res.ripples {
                if seen_ripples.insert((r.affected_entity_id.clone(), r.via_claim_id.clone())) {
                    ripples.push(r);
                }
            }
        }

        let event = KnowledgeEventRecord {
            id: stable_id(
                "evt-",
                &format!(
                    "{}|{title}|{at_date}|{now_ms}|{}",
                    req.kind.as_str(),
                    self.events.len()
                ),
            ),
            kind: req.kind,
            title,
            summary: clean_text(&req.summary, 1_200),
            source_ref,
            at_date,
            recorded_at_ms: now_ms,
            by: clean_one_line(actor, 64),
            concepts_touched,
            entities_touched,
            claims_added,
            claims_superseded,
            contradictions_flagged: u32::try_from(contradictions_flagged.len()).unwrap_or(u32::MAX),
        };
        self.events.push(event.clone());
        if self.events.len() > MAX_EVENTS_STORED {
            let drop_n = self.events.len().saturating_sub(MAX_EVENTS_STORED);
            self.events.drain(..drop_n);
        }
        self.updated_at_ms = now_ms;
        dirty.events.push(event.clone());
        dirty.write_index = true;

        Ok(IngestUpdateResult {
            event,
            concepts_touched,
            entities_touched,
            claims_added,
            claims_superseded,
            contradictions_flagged,
            ripples,
            dirty_files: Vec::new(),
            elapsed_us: u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX),
        })
    }

    pub fn confirm(
        &mut self,
        req: &ConfirmRequest,
        actor: &str,
        now_ms: i64,
        index: &mut KnowledgeIndex,
        dirty: &mut DirtySet,
    ) -> Result<ConfirmResult, String> {
        let mut out = ConfirmResult::default();
        let mut did_anything = false;

        if let Some(cid) = req
            .concept_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let resolved = self
                .resolve_concept_id(cid)
                .ok_or_else(|| format!("Concept '{cid}' not found."))?;
            if let Some(c) = self.concepts.get_mut(&resolved) {
                c.authority = KnowledgeAuthority::Person;
                c.by = clean_one_line(actor, 64);
                c.updated_at_ms = now_ms;
                let snap = c.clone();
                index.reindex_concept(&snap);
                out.concept = Some(snap);
                dirty.concepts.insert(resolved);
                dirty.write_index = true;
                did_anything = true;
            }
        }

        if let Some(eid) = req
            .entity_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let resolved = self
                .resolve_entity_id(eid)
                .ok_or_else(|| format!("Entity '{eid}' not found."))?;
            if let Some(e) = self.entities.get_mut(&resolved) {
                e.authority = KnowledgeAuthority::Person;
                e.by = clean_one_line(actor, 64);
                e.updated_at_ms = now_ms;
                let snap = e.clone();
                index.reindex_entity(self, &snap);
                out.entity = Some(snap);
                dirty.entities.insert(resolved);
                dirty.write_index = true;
                did_anything = true;
            }
        }

        if let Some(clid) = req
            .claim_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let Some(c) = self.claims.get_mut(clid) else {
                return Err(format!("Claim '{clid}' not found."));
            };
            c.authority = KnowledgeAuthority::Person;
            c.by = clean_one_line(actor, 64);
            let subj = c.subject_id.clone();
            out.claim = Some(c.clone());
            dirty.entities.insert(subj);
            dirty.write_index = true;
            did_anything = true;
        }

        if let Some(ctrid) = req
            .contradiction_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let Some(ctr) = self.contradictions.get_mut(ctrid) else {
                return Err(format!("Contradiction '{ctrid}' not found."));
            };
            ctr.resolved = true;
            ctr.resolution = clean_text(
                if req.resolution.trim().is_empty() {
                    "Confirmed and resolved by person."
                } else {
                    req.resolution.as_str()
                },
                400,
            );
            ctr.resolved_at_ms = Some(now_ms);
            ctr.resolved_by = clean_one_line(actor, 64);
            if !ctr.subject_id.is_empty() {
                dirty.entities.insert(ctr.subject_id.clone());
            }
            out.contradiction = Some(ctr.clone());
            dirty.write_contradictions = true;
            dirty.write_index = true;
            did_anything = true;
        }

        if !did_anything {
            return Err(
                "confirm requires at least one of conceptId, entityId, claimId, or contradictionId."
                    .to_owned(),
            );
        }
        self.updated_at_ms = now_ms;
        Ok(out)
    }

    /// Zero-LLM deterministic "Read Between the Lines" detector invoked automatically inside
    /// `assert_claim` and `ingest_update`.
    #[allow(
        clippy::too_many_lines,
        reason = "deterministic SayVsDo, RepeatedSlip, SilentDependency, and 1-hop ripple detection"
    )]
    fn detect_subtext_after_claim(
        &mut self,
        claim: &ClaimRecord,
        now_ms: i64,
        index: &KnowledgeIndex,
        dirty: &mut DirtySet,
    ) -> (Vec<ContradictionRecord>, Vec<RippleImpact>) {
        let mut flagged = Vec::new();
        let subj = &claim.subject_id;
        let subj_name = self.entity_name(subj);

        // 1. SayVsDoTension: optimistic status_is alongside active non-low blocked_by / risk_is.
        if matches!(
            claim.predicate,
            Predicate::StatusIs | Predicate::BlockedBy | Predicate::RiskIs
        ) {
            let active_ids = index.outgoing_active_claims(subj);
            let mut opt_status: Option<&ClaimRecord> = None;
            let mut serious_risks: Vec<&ClaimRecord> = Vec::new();
            for cid in active_ids {
                if let Some(c) = self.claims.get(cid)
                    && c.superseded_at_ms.is_none()
                {
                    if c.predicate == Predicate::StatusIs && is_optimistic_status(&c.object_literal)
                    {
                        opt_status = Some(c);
                    } else if matches!(c.predicate, Predicate::BlockedBy | Predicate::RiskIs)
                        && c.confidence != ConfidenceLevel::Low
                    {
                        serious_risks.push(c);
                    }
                }
            }
            if let Some(st) = opt_status
                && !serious_risks.is_empty()
            {
                let mut cids = vec![st.id.clone()];
                let mut refs = vec![st.source_ref.clone()];
                let risk_desc: Vec<String> = serious_risks
                    .iter()
                    .take(3)
                    .map(|r| {
                        cids.push(r.id.clone());
                        if !refs.contains(&r.source_ref) {
                            refs.push(r.source_ref.clone());
                        }
                        format!(
                            "{}: {}",
                            r.predicate.as_str(),
                            self.describe_claim_object(
                                r.object_entity_id.as_deref(),
                                &r.object_literal
                            )
                        )
                    })
                    .collect();
                let st_val = st.object_literal.clone();
                if let Some(ctr) = self.record_contradiction(
                    &format!("say-vs-do|{subj}"),
                    ContradictionKind::SayVsDoTension,
                    subj,
                    format!(
                        "Say-vs-Do tension on {subj_name}: status is '{st_val}' despite active blocker/risk"
                    ),
                    format!(
                        "{subj_name} is marked '{st_val}' while {} active non-low blocker/risk claim(s) remain open: {}.",
                        serious_risks.len(),
                        risk_desc.join("; ")
                    ),
                    cids,
                    refs,
                    now_ms,
                    dirty,
                ) {
                    flagged.push(ctr);
                }
            }
        }

        // 2. RepeatedSlip: (subject, Targets, slotKey) has >= 2 prior superseded revisions.
        let mut slipped = false;
        if claim.predicate == Predicate::Targets {
            let all_ids = index.all_subject_claims(subj);
            let mut prior: Vec<&ClaimRecord> = all_ids
                .iter()
                .filter_map(|id| self.claims.get(id))
                .filter(|c| {
                    c.predicate == Predicate::Targets
                        && c.slot_key == claim.slot_key
                        && c.superseded_at_ms.is_some()
                })
                .collect();
            prior.sort_by_key(|c| c.recorded_at_ms);
            if prior.len() >= 2 {
                slipped = true;
                let mut cids: Vec<String> = prior.iter().map(|c| c.id.clone()).collect();
                cids.push(claim.id.clone());
                let mut refs: Vec<String> = prior.iter().map(|c| c.source_ref.clone()).collect();
                if !refs.contains(&claim.source_ref) {
                    refs.push(claim.source_ref.clone());
                }
                let chain: Vec<String> = prior
                    .iter()
                    .map(|c| c.object_literal.clone())
                    .chain(std::iter::once(claim.object_literal.clone()))
                    .collect();
                if let Some(ctr) = self.record_contradiction(
                    &format!("repeated-slip|{subj}|{}", claim.slot_key),
                    ContradictionKind::RepeatedSlip,
                    subj,
                    format!(
                        "Repeated target slip on {subj_name} (slot '{}': {} prior revisions)",
                        claim.slot_key,
                        prior.len()
                    ),
                    format!(
                        "Target date/milestone shifted repeatedly: {}.",
                        chain.join(" -> ")
                    ),
                    cids,
                    refs,
                    now_ms,
                    dirty,
                ) {
                    flagged.push(ctr);
                }
            }
        }

        // 3. SilentDependency: cooling/tense/neglected trajectory while holding owns/committed_to/assigned_to.
        let mut silent_dep = false;
        if matches!(
            claim.predicate,
            Predicate::TrajectoryIs
                | Predicate::Owns
                | Predicate::CommittedTo
                | Predicate::AssignedTo
        ) {
            let active_ids = index.outgoing_active_claims(subj);
            let mut cooling: Option<&ClaimRecord> = None;
            let mut commitments: Vec<&ClaimRecord> = Vec::new();
            for cid in active_ids {
                if let Some(c) = self.claims.get(cid)
                    && c.superseded_at_ms.is_none()
                {
                    if c.predicate == Predicate::TrajectoryIs
                        && is_cooling_trajectory(&c.object_literal)
                    {
                        cooling = Some(c);
                    } else if matches!(
                        c.predicate,
                        Predicate::Owns | Predicate::CommittedTo | Predicate::AssignedTo
                    ) {
                        commitments.push(c);
                    }
                }
            }
            if let Some(tr) = cooling
                && !commitments.is_empty()
            {
                silent_dep = true;
                let mut cids = vec![tr.id.clone()];
                let mut refs = vec![tr.source_ref.clone()];
                let comm_desc: Vec<String> = commitments
                    .iter()
                    .take(4)
                    .map(|c| {
                        cids.push(c.id.clone());
                        if !refs.contains(&c.source_ref) {
                            refs.push(c.source_ref.clone());
                        }
                        format!(
                            "{} {}",
                            c.predicate.as_str(),
                            self.describe_claim_object(
                                c.object_entity_id.as_deref(),
                                &c.object_literal
                            )
                        )
                    })
                    .collect();
                let tr_val = tr.object_literal.clone();
                if let Some(ctr) = self.record_contradiction(
                    &format!("silent-dep|{subj}"),
                    ContradictionKind::SilentDependency,
                    subj,
                    format!(
                        "Silent dependency risk: {subj_name} is '{tr_val}' while holding {} active commitment(s)",
                        commitments.len()
                    ),
                    format!(
                        "{subj_name} trajectory is '{tr_val}' while still carrying: {}.",
                        comm_desc.join("; ")
                    ),
                    cids,
                    refs,
                    now_ms,
                    dirty,
                ) {
                    flagged.push(ctr);
                }
            }
        }

        // 4. 1-hop Ripple Impact whenever an entity blocks, degrades, cools, or slips.
        let triggers_ripple = matches!(claim.predicate, Predicate::BlockedBy | Predicate::RiskIs)
            || (claim.predicate == Predicate::StatusIs
                && is_degraded_status(&claim.object_literal))
            || (claim.predicate == Predicate::TrajectoryIs
                && is_cooling_trajectory(&claim.object_literal))
            || slipped
            || silent_dep;

        let ripples = if triggers_ripple {
            let reason = format!(
                "{subj_name} {} '{}'",
                claim.predicate.as_str(),
                self.describe_claim_object(
                    claim.object_entity_id.as_deref(),
                    &claim.object_literal
                )
            );
            self.compute_ripple_impacts(subj, &reason, index)
        } else {
            Vec::new()
        };

        (flagged, ripples)
    }

    /// Traverse active incoming `depends_on` / `blocked_by` / `committed_to` / `owns` /
    /// `guarantor_for` / `partner_of` edges (plus bounded 2-hop dependency propagation) to
    /// compute downstream blast radius without cycles.
    #[must_use]
    #[allow(
        clippy::too_many_lines,
        reason = "cycle-safe 1-hop incoming/outgoing plus bounded 2-hop downstream ripple traversal"
    )]
    pub fn compute_ripple_impacts(
        &self,
        source_entity_id: &str,
        reason: &str,
        index: &KnowledgeIndex,
    ) -> Vec<RippleImpact> {
        const MAX_RIPPLES: usize = 16;
        let mut out = Vec::new();
        let mut seen: HashSet<(String, Predicate)> = HashSet::new();
        let mut visited_entities: HashSet<String> = HashSet::new();
        visited_entities.insert(source_entity_id.to_owned());
        let mut hop1_entities: Vec<(String, String)> = Vec::new();

        for cid in index.incoming_active_claims(source_entity_id) {
            let Some(c) = self.claims.get(cid) else {
                continue;
            };
            if c.superseded_at_ms.is_some()
                || !c.predicate.propagates_ripple()
                || c.subject_id == source_entity_id
            {
                continue;
            }
            if !seen.insert((c.subject_id.clone(), c.predicate)) {
                continue;
            }
            let aff_name = self.entity_name(&c.subject_id);
            if visited_entities.insert(c.subject_id.clone()) {
                hop1_entities.push((c.subject_id.clone(), aff_name.clone()));
            }
            out.push(RippleImpact {
                affected_entity_id: c.subject_id.clone(),
                affected_name: aff_name,
                via_predicate: c.predicate,
                via_claim_id: c.id.clone(),
                source_entity_id: source_entity_id.to_owned(),
                reason: clean_one_line(reason, 220),
            });
        }
        // Also propagate outward along active `owns` / `committed_to` / `guarantor_for` / `partner_of`
        // when the source entity itself is an owner/guarantor/partner whose trajectory degraded.
        for cid in index.outgoing_active_claims(source_entity_id) {
            let Some(c) = self.claims.get(cid) else {
                continue;
            };
            if c.superseded_at_ms.is_some()
                || !matches!(
                    c.predicate,
                    Predicate::Owns
                        | Predicate::CommittedTo
                        | Predicate::GuarantorFor
                        | Predicate::PartnerOf
                )
            {
                continue;
            }
            let Some(target_id) = &c.object_entity_id else {
                continue;
            };
            if target_id == source_entity_id || !seen.insert((target_id.clone(), c.predicate)) {
                continue;
            }
            let aff_name = self.entity_name(target_id);
            if visited_entities.insert(target_id.clone()) {
                hop1_entities.push((target_id.clone(), aff_name.clone()));
            }
            out.push(RippleImpact {
                affected_entity_id: target_id.clone(),
                affected_name: aff_name,
                via_predicate: c.predicate,
                via_claim_id: c.id.clone(),
                source_entity_id: source_entity_id.to_owned(),
                reason: clean_one_line(reason, 220),
            });
        }

        // Bounded 2-hop propagation: e.g. Vendor Blocked -> System DependsOn Vendor -> Launch Goal DependsOn System.
        for (mid_id, mid_name) in hop1_entities {
            if out.len() >= MAX_RIPPLES {
                break;
            }
            for cid in index.incoming_active_claims(&mid_id) {
                if out.len() >= MAX_RIPPLES {
                    break;
                }
                let Some(c) = self.claims.get(cid) else {
                    continue;
                };
                if c.superseded_at_ms.is_some()
                    || !matches!(
                        c.predicate,
                        Predicate::DependsOn
                            | Predicate::BlockedBy
                            | Predicate::CommittedTo
                            | Predicate::GuarantorFor
                            | Predicate::SubsidiaryOf
                    )
                    || visited_entities.contains(&c.subject_id)
                {
                    continue;
                }
                if !seen.insert((c.subject_id.clone(), c.predicate)) {
                    continue;
                }
                visited_entities.insert(c.subject_id.clone());
                out.push(RippleImpact {
                    affected_entity_id: c.subject_id.clone(),
                    affected_name: self.entity_name(&c.subject_id),
                    via_predicate: c.predicate,
                    via_claim_id: c.id.clone(),
                    source_entity_id: source_entity_id.to_owned(),
                    reason: clean_one_line(&format!("[2-hop via {mid_name}] {reason}"), 220),
                });
            }
        }

        out.sort_by(|a, b| a.affected_name.cmp(&b.affected_name));
        out.truncate(MAX_RIPPLES);
        out
    }

    #[must_use]
    pub fn read_between_lines(
        &self,
        req: &ReadBetweenLinesRequest,
        index: &KnowledgeIndex,
    ) -> ReadBetweenLinesResult {
        let entity_filter = req
            .entity
            .as_deref()
            .and_then(|q| self.resolve_entity_id(q));

        let matches_scope = |subject_id: &str| -> bool {
            if let Some(ref want) = entity_filter
                && subject_id != want
            {
                return false;
            }
            if let Some(sphere) = req.sphere
                && let Some(e) = self.entities.get(subject_id)
                && e.sphere != sphere
            {
                return false;
            }
            true
        };

        let mut contradictions: Vec<ContradictionRecord> = self
            .contradictions
            .values()
            .filter(|c| (req.include_resolved || !c.resolved) && matches_scope(&c.subject_id))
            .cloned()
            .collect();
        contradictions.sort_by_key(|c| std::cmp::Reverse(c.detected_at_ms));

        let mut subtext_claims: Vec<ClaimRecord> = self
            .claims
            .values()
            .filter(|c| {
                c.superseded_at_ms.is_none()
                    && (c.epistemic == EpistemicKind::Subtext
                        || matches!(c.predicate, Predicate::SubtextIs | Predicate::TensionWith))
                    && matches_scope(&c.subject_id)
            })
            .cloned()
            .collect();
        subtext_claims.sort_by_key(|c| std::cmp::Reverse(c.recorded_at_ms));

        let mut ripples = Vec::new();
        let mut seen_ripples: HashSet<(String, String)> = HashSet::new();
        let ripple_sources: Vec<(String, String)> = if let Some(ref eid) = entity_filter {
            vec![(
                eid.clone(),
                format!("Impact radius of {}", self.entity_name(eid)),
            )]
        } else {
            let mut srcs = Vec::new();
            let mut seen_src = HashSet::new();
            for ctr in &contradictions {
                if !ctr.resolved
                    && !ctr.subject_id.is_empty()
                    && seen_src.insert(ctr.subject_id.clone())
                {
                    srcs.push((ctr.subject_id.clone(), ctr.headline.clone()));
                }
            }
            for cl in self.claims.values() {
                if cl.superseded_at_ms.is_none()
                    && matches!(cl.predicate, Predicate::BlockedBy | Predicate::RiskIs)
                    && cl.confidence != ConfidenceLevel::Low
                    && matches_scope(&cl.subject_id)
                    && seen_src.insert(cl.subject_id.clone())
                {
                    srcs.push((
                        cl.subject_id.clone(),
                        format!(
                            "{} {} {}",
                            self.entity_name(&cl.subject_id),
                            cl.predicate.as_str(),
                            self.describe_claim_object(
                                cl.object_entity_id.as_deref(),
                                &cl.object_literal
                            )
                        ),
                    ));
                }
            }
            srcs
        };
        for (src_id, reason) in ripple_sources {
            for r in self.compute_ripple_impacts(&src_id, &reason, index) {
                if seen_ripples.insert((r.affected_entity_id.clone(), r.via_claim_id.clone())) {
                    ripples.push(r);
                }
            }
        }

        let summary = format!(
            "{} contradiction/tension item(s), {} downstream ripple impact(s), {} active subtext claim(s).",
            contradictions.len(),
            ripples.len(),
            subtext_claims.len()
        );
        ReadBetweenLinesResult {
            contradictions,
            ripples,
            subtext_claims,
            summary,
        }
    }

    #[must_use]
    pub fn entity_name(&self, id: &str) -> String {
        self.entities
            .get(id)
            .map_or_else(|| id.to_owned(), |e| e.canonical_name.clone())
    }

    #[must_use]
    pub fn describe_claim_object(
        &self,
        object_entity_id: Option<&str>,
        object_literal: &str,
    ) -> String {
        match (object_entity_id, object_literal.trim()) {
            (Some(eid), "") => self.entity_name(eid),
            (Some(eid), lit) => format!("{} ({lit})", self.entity_name(eid)),
            (None, lit) => lit.to_owned(),
        }
    }
}

fn effective_authority(
    caller: KnowledgeAuthority,
    requested: Option<KnowledgeAuthority>,
) -> KnowledgeAuthority {
    match requested {
        Some(req) if req.rank() <= caller.rank() => req,
        _ => caller,
    }
}

fn compute_slot_key(
    predicate: Predicate,
    requested_slot: &str,
    object_entity_id: Option<&str>,
    object_literal: &str,
) -> String {
    let trimmed = clean_one_line(requested_slot, 64);
    if !trimmed.is_empty() {
        return slugify(&trimmed);
    }
    if predicate.is_single_valued() {
        return "default".to_owned();
    }
    let seed = format!(
        "{}|{}|{}",
        predicate.as_str(),
        object_entity_id.unwrap_or(""),
        fold_key(object_literal)
    );
    let h = blake3::hash(seed.as_bytes()).to_hex();
    h.as_str().get(..12).unwrap_or(h.as_str()).to_owned()
}
