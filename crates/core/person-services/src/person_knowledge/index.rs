//! Incremental in-memory BM25 + folded prefix/substring + alias + 1-2-hop typed adjacency index
//! with token-budgeted `recall` and `graph` traversal.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::time::Instant;

use tilo_actions::remote::person_device_context::truncate_utf8;
use tilo_actions::remote::person_knowledge::{
    ClaimRecord, ConceptRecord, ContradictionRecord, DEFAULT_RECALL_MAX_BYTES, EntityRecord,
    EpistemicKind, GraphEdgeView, GraphNodeView, GraphRequest, GraphResult, MAX_RECALL_HOPS,
    MAX_RECALL_MAX_BYTES, Predicate, RecallRequest, RecallResult, RippleImpact,
};

use super::model::{KnowledgeBook, claim_is_active_at, fold_key};

const BM25_K1: f64 = 1.2;
const BM25_B: f64 = 0.75;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum DocKey {
    Concept(String),
    Entity(String),
}

#[derive(Clone, Debug, Default)]
pub struct KnowledgeIndex {
    doc_terms: HashMap<DocKey, HashMap<String, u32>>,
    doc_len: HashMap<DocKey, usize>,
    total_tokens: usize,
    postings: HashMap<String, HashMap<DocKey, u32>>,
    alias_to_docs: HashMap<String, Vec<DocKey>>,
    doc_aliases: HashMap<DocKey, Vec<String>>,
    active_slots: HashMap<(String, Predicate, String), String>,
    outgoing_active: HashMap<String, Vec<String>>,
    incoming_active: HashMap<String, Vec<String>>,
    subject_all_claims: HashMap<String, Vec<String>>,
    object_all_claims: HashMap<String, Vec<String>>,
}

fn tokenize(text: &str) -> Vec<String> {
    fold_key(text)
        .split_whitespace()
        .filter(|t| t.len() >= 2)
        .map(str::to_owned)
        .collect()
}

fn push_unique_str(vec: &mut Vec<String>, item: String) {
    if !vec.contains(&item) {
        vec.push(item);
    }
}

impl KnowledgeIndex {
    #[must_use]
    pub fn build(book: &KnowledgeBook) -> Self {
        let mut idx = Self::default();
        idx.rebuild(book);
        idx
    }

    pub fn rebuild(&mut self, book: &KnowledgeBook) {
        *self = Self::default();
        for claim in book.claims.values() {
            self.index_claim(claim);
        }
        for concept in book.concepts.values() {
            self.reindex_concept(concept);
        }
        for entity in book.entities.values() {
            self.reindex_entity(book, entity);
        }
    }

    #[must_use]
    pub fn active_slot(
        &self,
        subject_id: &str,
        predicate: Predicate,
        slot_key: &str,
    ) -> Option<String> {
        self.active_slots
            .get(&(subject_id.to_owned(), predicate, slot_key.to_owned()))
            .cloned()
    }

    #[must_use]
    pub fn outgoing_active_claims(&self, entity_id: &str) -> &[String] {
        self.outgoing_active
            .get(entity_id)
            .map_or(&[], Vec::as_slice)
    }

    #[must_use]
    pub fn incoming_active_claims(&self, entity_id: &str) -> &[String] {
        self.incoming_active
            .get(entity_id)
            .map_or(&[], Vec::as_slice)
    }

    #[must_use]
    pub fn all_subject_claims(&self, entity_id: &str) -> &[String] {
        self.subject_all_claims
            .get(entity_id)
            .map_or(&[], Vec::as_slice)
    }

    #[must_use]
    pub fn all_object_claims(&self, entity_id: &str) -> &[String] {
        self.object_all_claims
            .get(entity_id)
            .map_or(&[], Vec::as_slice)
    }

    pub fn index_claim(&mut self, claim: &ClaimRecord) {
        push_unique_str(
            self.subject_all_claims
                .entry(claim.subject_id.clone())
                .or_default(),
            claim.id.clone(),
        );
        if let Some(obj) = &claim.object_entity_id {
            push_unique_str(
                self.object_all_claims.entry(obj.clone()).or_default(),
                claim.id.clone(),
            );
        }
        if claim.superseded_at_ms.is_none() {
            self.active_slots.insert(
                (
                    claim.subject_id.clone(),
                    claim.predicate,
                    claim.slot_key.clone(),
                ),
                claim.id.clone(),
            );
            push_unique_str(
                self.outgoing_active
                    .entry(claim.subject_id.clone())
                    .or_default(),
                claim.id.clone(),
            );
            if let Some(obj) = &claim.object_entity_id {
                push_unique_str(
                    self.incoming_active.entry(obj.clone()).or_default(),
                    claim.id.clone(),
                );
            }
        }
    }

    pub fn supersede_claim_in_index(&mut self, claim: &ClaimRecord) {
        let slot = (
            claim.subject_id.clone(),
            claim.predicate,
            claim.slot_key.clone(),
        );
        if self.active_slots.get(&slot).map(String::as_str) == Some(claim.id.as_str()) {
            self.active_slots.remove(&slot);
        }
        if let Some(list) = self.outgoing_active.get_mut(&claim.subject_id) {
            list.retain(|id| id != &claim.id);
        }
        if let Some(obj) = &claim.object_entity_id
            && let Some(list) = self.incoming_active.get_mut(obj)
        {
            list.retain(|id| id != &claim.id);
        }
    }

    pub fn reindex_concept(&mut self, concept: &ConceptRecord) {
        let key = DocKey::Concept(concept.id.clone());
        let mut text = format!(
            "{} {} {} {} {} {}",
            concept.pref_label,
            concept.pref_label,
            concept.alt_labels.join(" "),
            concept.definition,
            concept.scope_note,
            concept.slug
        );
        if !concept.broader.is_empty() {
            let _ = write!(text, " {}", concept.broader.join(" "));
        }
        let mut aliases = vec![fold_key(&concept.pref_label), fold_key(&concept.slug)];
        aliases.extend(concept.alt_labels.iter().map(|a| fold_key(a)));
        self.upsert_doc(key, &text, aliases);
    }

    pub fn reindex_entity(&mut self, book: &KnowledgeBook, entity: &EntityRecord) {
        let key = DocKey::Entity(entity.id.clone());
        let mut text = format!(
            "{} {} {} {} {} {} {}",
            entity.canonical_name,
            entity.canonical_name,
            entity.aliases.join(" "),
            entity.kind.as_str(),
            entity.sphere.as_str(),
            entity.summary,
            entity.status
        );
        for (k, v) in &entity.attributes {
            let _ = write!(text, " {k} {v}");
        }
        if let Some(cids) = self.outgoing_active.get(&entity.id) {
            for cid in cids.iter().take(48) {
                if let Some(c) = book.claims.get(cid) {
                    let obj_name = c
                        .object_entity_id
                        .as_deref()
                        .map(|oid| book.entity_name(oid))
                        .unwrap_or_default();
                    let _ = write!(
                        text,
                        " {} {} {} {}",
                        c.predicate.as_str(),
                        obj_name,
                        c.object_literal,
                        c.explanation
                    );
                }
            }
        }
        if let Some(cids) = self.incoming_active.get(&entity.id) {
            for cid in cids.iter().take(32) {
                if let Some(c) = book.claims.get(cid) {
                    let _ = write!(
                        text,
                        " {} {}",
                        c.predicate.as_str(),
                        book.entity_name(&c.subject_id)
                    );
                }
            }
        }
        let mut aliases = vec![fold_key(&entity.canonical_name), fold_key(&entity.slug)];
        aliases.extend(entity.aliases.iter().map(|a| fold_key(a)));
        self.upsert_doc(key, &text, aliases);
    }

    pub fn remove_entity(&mut self, entity_id: &str) {
        self.remove_doc(&DocKey::Entity(entity_id.to_owned()));
        self.outgoing_active.remove(entity_id);
        self.incoming_active.remove(entity_id);
        self.subject_all_claims.remove(entity_id);
        self.object_all_claims.remove(entity_id);
        self.active_slots.retain(|(s, _, _), _| s != entity_id);
    }

    fn remove_doc(&mut self, key: &DocKey) {
        if let Some(old_terms) = self.doc_terms.remove(key) {
            for term in old_terms.keys() {
                if let Some(map) = self.postings.get_mut(term) {
                    map.remove(key);
                    if map.is_empty() {
                        self.postings.remove(term);
                    }
                }
            }
        }
        if let Some(old_len) = self.doc_len.remove(key) {
            self.total_tokens = self.total_tokens.saturating_sub(old_len);
        }
        if let Some(old_aliases) = self.doc_aliases.remove(key) {
            for alias in old_aliases {
                if let Some(list) = self.alias_to_docs.get_mut(&alias) {
                    list.retain(|d| d != key);
                    if list.is_empty() {
                        self.alias_to_docs.remove(&alias);
                    }
                }
            }
        }
    }

    fn upsert_doc(&mut self, key: DocKey, text: &str, aliases: Vec<String>) {
        self.remove_doc(&key);
        let tokens = tokenize(text);
        let len = tokens.len();
        let mut tf: HashMap<String, u32> = HashMap::new();
        for tok in tokens {
            let entry = tf.entry(tok).or_insert(0);
            *entry = entry.saturating_add(1);
        }
        for (tok, count) in &tf {
            self.postings
                .entry(tok.clone())
                .or_default()
                .insert(key.clone(), *count);
        }
        self.total_tokens = self.total_tokens.saturating_add(len);
        self.doc_len.insert(key.clone(), len);
        self.doc_terms.insert(key.clone(), tf);

        let mut clean_aliases = Vec::new();
        let mut seen = HashSet::new();
        for a in aliases {
            if !a.is_empty() && seen.insert(a.clone()) {
                let list = self.alias_to_docs.entry(a.clone()).or_default();
                if !list.contains(&key) {
                    list.push(key.clone());
                }
                clean_aliases.push(a);
            }
        }
        self.doc_aliases.insert(key, clean_aliases);
    }

    #[allow(
        clippy::too_many_lines,
        reason = "BM25 + alias/prefix scoring, multi-hop graph expansion, and token-budgeted dossier rendering"
    )]
    #[allow(
        clippy::cast_precision_loss,
        reason = "BM25 ranking scores over bounded in-memory document counts"
    )]
    pub fn recall(&self, book: &KnowledgeBook, req: &RecallRequest) -> RecallResult {
        let start = Instant::now();
        let query_folded = fold_key(&req.query);
        let query_tokens = tokenize(&req.query);
        let as_of = req
            .as_of
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let hops = req.hops.unwrap_or(1).min(MAX_RECALL_HOPS);
        let max_bytes = usize::try_from(
            req.max_bytes
                .unwrap_or_else(|| u32::try_from(DEFAULT_RECALL_MAX_BYTES).unwrap_or(4_096)),
        )
        .unwrap_or(DEFAULT_RECALL_MAX_BYTES)
        .clamp(256, MAX_RECALL_MAX_BYTES);

        let mut scores: HashMap<DocKey, f64> = HashMap::new();
        let n_docs = self.doc_len.len().max(1) as f64;
        let avg_dl = (self.total_tokens as f64 / n_docs).max(1.0);

        // 1. Exact alias hit boost (e.g. "EBITDA" or "Adj. EBITDA" or entity alias).
        if !query_folded.is_empty() {
            if let Some(hits) = self.alias_to_docs.get(&query_folded) {
                for doc in hits {
                    *scores.entry(doc.clone()).or_insert(0.0) += 25.0;
                }
            }
            // Phrase / alias containment or prefix match across aliases.
            for (alias, docs) in &self.alias_to_docs {
                if alias.len() < 2 {
                    continue;
                }
                let boost = if alias == &query_folded {
                    0.0 // already counted above
                } else if query_folded.contains(alias.as_str()) && alias.len() >= 3 {
                    14.0
                } else if alias.starts_with(query_folded.as_str()) && query_folded.len() >= 3 {
                    12.0
                } else if alias.contains(query_folded.as_str()) && query_folded.len() >= 3 {
                    8.0
                } else {
                    0.0
                };
                if boost > 0.0 {
                    for doc in docs {
                        *scores.entry(doc.clone()).or_insert(0.0) += boost;
                    }
                }
            }
        }

        // 2. BM25 token scoring + prefix bonus.
        for tok in &query_tokens {
            if let Some(postings) = self.postings.get(tok) {
                let df = postings.len() as f64;
                let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln().max(0.1);
                for (doc, &tf_u32) in postings {
                    let tf = f64::from(tf_u32);
                    let dl = self.doc_len.get(doc).copied().unwrap_or(1) as f64;
                    let bm25 = idf * (tf * (BM25_K1 + 1.0))
                        / (tf + BM25_K1 * (1.0 - BM25_B + BM25_B * (dl / avg_dl)));
                    *scores.entry(doc.clone()).or_insert(0.0) += bm25;
                }
            } else if tok.len() >= 3 {
                // Folded prefix fallback for partial terms.
                for (term, postings) in &self.postings {
                    if term.starts_with(tok.as_str()) {
                        for doc in postings.keys() {
                            *scores.entry(doc.clone()).or_insert(0.0) += 1.5;
                        }
                    }
                }
            }
        }

        let mut concept_hits: Vec<(f64, &ConceptRecord)> = Vec::new();
        let mut entity_hits: Vec<(f64, &EntityRecord)> = Vec::new();

        for (doc, score) in scores {
            match doc {
                DocKey::Concept(id) => {
                    if let Some(c) = book.concepts.get(&id)
                        && req.sphere.is_none_or(|s| c.sphere == s)
                    {
                        concept_hits.push((score, c));
                    }
                }
                DocKey::Entity(id) => {
                    if let Some(e) = book.entities.get(&id)
                        && req.sphere.is_none_or(|s| e.sphere == s)
                        && req.kind.is_none_or(|k| e.kind == k)
                    {
                        entity_hits.push((score, e));
                    }
                }
            }
        }
        concept_hits.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| a.1.pref_label.cmp(&b.1.pref_label))
        });
        entity_hits.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| a.1.canonical_name.cmp(&b.1.canonical_name))
        });

        let concepts: Vec<ConceptRecord> = concept_hits
            .into_iter()
            .take(6)
            .map(|(_, c)| c.clone())
            .collect();
        let seed_entities: Vec<EntityRecord> = entity_hits
            .into_iter()
            .take(8)
            .map(|(_, e)| e.clone())
            .collect();

        // 3. Collect claims & 1..hops neighbors around seed entities.
        let mut visited_entities: BTreeSet<String> =
            seed_entities.iter().map(|e| e.id.clone()).collect();
        let mut frontier: VecDeque<(String, u8)> =
            seed_entities.iter().map(|e| (e.id.clone(), 0_u8)).collect();
        let mut claim_ids_seen: HashSet<String> = HashSet::new();
        let mut claims: Vec<ClaimRecord> = Vec::new();
        let mut neighbor_entities: Vec<EntityRecord> = Vec::new();

        while let Some((eid, depth)) = frontier.pop_front() {
            let out_ids: &[String] = if as_of.is_some() || req.include_superseded {
                self.all_subject_claims(&eid)
            } else {
                self.outgoing_active_claims(&eid)
            };
            let in_ids: &[String] = if as_of.is_some() || req.include_superseded {
                self.all_object_claims(&eid)
            } else {
                self.incoming_active_claims(&eid)
            };
            for cid in out_ids.iter().chain(in_ids.iter()) {
                let Some(cl) = book.claims.get(cid) else {
                    continue;
                };
                if !req.include_subtext && cl.epistemic == EpistemicKind::Subtext {
                    continue;
                }
                if !req.include_superseded && !claim_is_active_at(cl, as_of) {
                    continue;
                }
                if claim_ids_seen.insert(cl.id.clone()) {
                    claims.push(cl.clone());
                }
                if depth < hops {
                    let other = if cl.subject_id == eid {
                        cl.object_entity_id.as_deref()
                    } else {
                        Some(cl.subject_id.as_str())
                    };
                    if let Some(other_id) = other
                        && visited_entities.insert(other_id.to_owned())
                        && let Some(other_ent) = book.entities.get(other_id)
                    {
                        neighbor_entities.push(other_ent.clone());
                        frontier.push_back((other_id.to_owned(), depth.saturating_add(1)));
                    }
                }
            }
        }
        claims.sort_by(|a, b| {
            a.superseded_at_ms
                .is_some()
                .cmp(&b.superseded_at_ms.is_some())
                .then_with(|| b.recorded_at_ms.cmp(&a.recorded_at_ms))
        });

        let mut all_entities = seed_entities.clone();
        let top_neighbors: Vec<EntityRecord> = neighbor_entities.into_iter().take(12).collect();
        for n in &top_neighbors {
            if !all_entities.iter().any(|e| e.id == n.id) {
                all_entities.push(n.clone());
            }
        }

        // 4. Contradictions & 1-2-hop ripples touching matched entities and connected neighbors.
        let mut contradictions: Vec<ContradictionRecord> = book
            .contradictions
            .values()
            .filter(|c| {
                !c.resolved
                    && (visited_entities.contains(c.subject_id.as_str())
                        || (c.subject_id.is_empty()
                            && (concepts
                                .iter()
                                .any(|con| c.headline.contains(&con.pref_label))
                                || query_tokens.iter().any(|tok| {
                                    tok.len() >= 3
                                        && (c.headline.to_ascii_lowercase().contains(tok.as_str())
                                            || c.detail.to_ascii_lowercase().contains(tok.as_str()))
                                }))))
            })
            .cloned()
            .collect();
        contradictions.sort_by_key(|c| std::cmp::Reverse(c.detected_at_ms));

        let mut ripples: Vec<RippleImpact> = Vec::new();
        let mut seen_rip: HashSet<(String, String)> = HashSet::new();
        for e in &seed_entities {
            for r in book.compute_ripple_impacts(
                &e.id,
                &format!("Connected to {}", e.canonical_name),
                self,
            ) {
                if seen_rip.insert((r.affected_entity_id.clone(), r.via_claim_id.clone())) {
                    ripples.push(r);
                }
            }
        }

        let dossier = format_recall_dossier(
            book,
            as_of,
            &concepts,
            &seed_entities,
            &top_neighbors,
            &claims,
            &contradictions,
            &ripples,
            req.include_subtext,
            max_bytes,
        );

        RecallResult {
            query: req.query.clone(),
            as_of: as_of.unwrap_or("").to_owned(),
            dossier,
            concepts,
            entities: all_entities,
            claims,
            contradictions,
            ripples,
            elapsed_us: u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX),
        }
    }

    pub fn graph(&self, book: &KnowledgeBook, req: &GraphRequest) -> Result<GraphResult, String> {
        let center_id = book.resolve_entity_id(&req.entity).ok_or_else(|| {
            format!(
                "Entity '{}' not found in knowledge graph.",
                req.entity.trim()
            )
        })?;
        let center = book
            .entities
            .get(&center_id)
            .cloned()
            .ok_or_else(|| format!("Entity '{center_id}' missing."))?;
        let hops = req.hops.unwrap_or(1).clamp(1, MAX_RECALL_HOPS);
        let as_of = req
            .as_of
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let mut visited: HashSet<String> = HashSet::new();
        visited.insert(center_id.clone());
        let mut queue: VecDeque<(String, u8)> = VecDeque::new();
        queue.push_back((center_id.clone(), 0));
        let mut nodes: Vec<GraphNodeView> = Vec::new();
        let mut edges: Vec<GraphEdgeView> = Vec::new();
        let mut seen_edges: HashSet<String> = HashSet::new();

        while let Some((eid, depth)) = queue.pop_front() {
            let out_ids: &[String] = if as_of.is_some() || req.include_superseded {
                self.all_subject_claims(&eid)
            } else {
                self.outgoing_active_claims(&eid)
            };
            let in_ids: &[String] = if as_of.is_some() || req.include_superseded {
                self.all_object_claims(&eid)
            } else {
                self.incoming_active_claims(&eid)
            };

            for (dir, ids) in [("outgoing", out_ids), ("incoming", in_ids)] {
                for cid in ids {
                    let Some(cl) = book.claims.get(cid) else {
                        continue;
                    };
                    if !req.include_subtext && cl.epistemic == EpistemicKind::Subtext {
                        continue;
                    }
                    if !req.include_superseded && !claim_is_active_at(cl, as_of) {
                        continue;
                    }
                    if seen_edges.insert(cl.id.clone()) {
                        edges.push(GraphEdgeView {
                            claim: cl.clone(),
                            direction: dir.to_owned(),
                        });
                    }
                    if depth < hops {
                        let neighbor_id = if dir == "outgoing" {
                            cl.object_entity_id.as_deref()
                        } else {
                            Some(cl.subject_id.as_str())
                        };
                        if let Some(nid) = neighbor_id
                            && visited.insert(nid.to_owned())
                            && let Some(nent) = book.entities.get(nid)
                        {
                            nodes.push(GraphNodeView {
                                entity: nent.clone(),
                                hop: depth.saturating_add(1),
                            });
                            queue.push_back((nid.to_owned(), depth.saturating_add(1)));
                        }
                    }
                }
            }
        }

        let contradictions: Vec<ContradictionRecord> = book
            .contradictions
            .values()
            .filter(|c| !c.resolved && visited.contains(&c.subject_id))
            .cloned()
            .collect();
        let ripples = book.compute_ripple_impacts(
            &center_id,
            &format!("Connected to {}", center.canonical_name),
            self,
        );

        Ok(GraphResult {
            center,
            nodes,
            edges,
            contradictions,
            ripples,
        })
    }
}

#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "formats compact token-budgeted knowledge dossier in priority order"
)]
fn format_recall_dossier(
    book: &KnowledgeBook,
    as_of: Option<&str>,
    concepts: &[ConceptRecord],
    seed_entities: &[EntityRecord],
    neighbor_entities: &[EntityRecord],
    claims: &[ClaimRecord],
    contradictions: &[ContradictionRecord],
    ripples: &[RippleImpact],
    include_subtext: bool,
    max_bytes: usize,
) -> String {
    if concepts.is_empty() && seed_entities.is_empty() && contradictions.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    if let Some(date) = as_of {
        let _ = writeln!(out, "## Controlled Knowledge Graph Recall (as of {date})");
    } else {
        out.push_str("## Controlled Knowledge Graph Recall\n");
    }

    if !concepts.is_empty() {
        out.push_str("### Glossary Definitions\n");
        for c in concepts {
            let alts = if c.alt_labels.is_empty() {
                String::new()
            } else {
                format!(" (aka: {})", c.alt_labels.join(", "))
            };
            let _ = write!(
                out,
                "- **{}**{alts} [{} · {}]: {}",
                c.pref_label,
                c.sphere.as_str(),
                c.authority.as_str(),
                c.definition
            );
            if !c.scope_note.is_empty() {
                let _ = write!(out, " | Scope: {}", c.scope_note);
            }
            let _ = writeln!(out, " [ref: {}]", c.source_ref);
        }
    }

    if !seed_entities.is_empty() {
        out.push_str("### Mastered Entities & Claims\n");
        for e in seed_entities {
            let st = if e.status.is_empty() {
                String::new()
            } else {
                format!(" | status: {}", e.status)
            };
            let _ = write!(
                out,
                "- **{}** ({} · {} · {}{st})",
                e.canonical_name,
                e.kind.as_str(),
                e.sphere.as_str(),
                e.authority.as_str()
            );
            if !e.aliases.is_empty() {
                let _ = write!(out, " [aka: {}]", e.aliases.join(", "));
            }
            if !e.summary.is_empty() {
                let _ = write!(out, " — {}", e.summary);
            }
            out.push('\n');

            let mut shown_out = 0_usize;
            for cl in claims {
                if cl.subject_id != e.id {
                    continue;
                }
                if !include_subtext && cl.epistemic == EpistemicKind::Subtext {
                    continue;
                }
                if shown_out >= 12 {
                    break;
                }
                shown_out = shown_out.saturating_add(1);
                let val =
                    book.describe_claim_object(cl.object_entity_id.as_deref(), &cl.object_literal);
                let tag = if cl.superseded_at_ms.is_some() {
                    format!("historical {}..{}", cl.valid_from, cl.valid_to)
                } else {
                    format!(
                        "{} · {} · {}",
                        cl.epistemic.as_str(),
                        cl.confidence.as_str(),
                        cl.authority.as_str()
                    )
                };
                let _ = writeln!(
                    out,
                    "  - `{}` = {} [{tag} | ref: {}]",
                    cl.predicate.as_str(),
                    val,
                    cl.source_ref
                );
            }

            let mut shown_in = 0_usize;
            for cl in claims {
                if cl.object_entity_id.as_deref() != Some(e.id.as_str()) || cl.subject_id == e.id {
                    continue;
                }
                if !include_subtext && cl.epistemic == EpistemicKind::Subtext {
                    continue;
                }
                if shown_in >= 6 {
                    break;
                }
                shown_in = shown_in.saturating_add(1);
                let tag = if cl.superseded_at_ms.is_some() {
                    format!("historical {}..{}", cl.valid_from, cl.valid_to)
                } else {
                    format!(
                        "{} · {} · {}",
                        cl.epistemic.as_str(),
                        cl.confidence.as_str(),
                        cl.authority.as_str()
                    )
                };
                let _ = writeln!(
                    out,
                    "  - <- `{}` <- **{}** [{tag} | ref: {}]",
                    cl.predicate.as_str(),
                    book.entity_name(&cl.subject_id),
                    cl.source_ref
                );
            }
        }
    }

    if !neighbor_entities.is_empty() {
        out.push_str("### Connected Graph Neighbors (1-2 Hops)\n");
        for n in neighbor_entities.iter().take(10) {
            let st = if n.status.is_empty() {
                String::new()
            } else {
                format!(" | status: {}", n.status)
            };
            let _ = write!(
                out,
                "- **{}** ({} · {}{st})",
                n.canonical_name,
                n.kind.as_str(),
                n.sphere.as_str()
            );
            if !n.summary.is_empty() {
                let _ = write!(out, " — {}", n.summary);
            }
            out.push('\n');
            let mut shown = 0_usize;
            for cl in claims {
                if cl.subject_id != n.id {
                    continue;
                }
                if !include_subtext && cl.epistemic == EpistemicKind::Subtext {
                    continue;
                }
                if shown >= 4 {
                    break;
                }
                shown = shown.saturating_add(1);
                let val =
                    book.describe_claim_object(cl.object_entity_id.as_deref(), &cl.object_literal);
                let _ = writeln!(
                    out,
                    "  - `{}` = {} [ref: {}]",
                    cl.predicate.as_str(),
                    val,
                    cl.source_ref
                );
            }
        }
    }

    if include_subtext && !contradictions.is_empty() {
        out.push_str("### Open Tensions & Contradictions (Read Between the Lines)\n");
        for ctr in contradictions.iter().take(8) {
            let _ = writeln!(
                out,
                "- [{}] {} — {}",
                ctr.kind.as_str(),
                ctr.headline,
                ctr.detail
            );
        }
    }

    if !ripples.is_empty() {
        out.push_str("### Downstream Ripple Impacts (1-2 Hops)\n");
        for r in ripples.iter().take(8) {
            let _ = writeln!(
                out,
                "- **{}** impacted via `{}` ({})",
                r.affected_name,
                r.via_predicate.as_str(),
                r.reason
            );
        }
    }

    truncate_utf8(out.trim_end(), max_bytes)
}
