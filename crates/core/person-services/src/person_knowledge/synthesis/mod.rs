//! Single-pass, source-scoped projection for the profile model. No stored book,
//! device reads, action credentials or model transport cross this boundary.
mod alerts;
mod format;
mod identity;
mod wire;

use std::collections::{BTreeMap, BTreeSet};

use super::index::KnowledgeIndex;
use super::model::{DirtySet, KnowledgeBook, clean_one_line, fold_key};
use super::{DistillationProjection, PersonServices, seed};
use tilo_actions::remote::person_device_context::{
    DeviceContextSections, SourceConflictRecord, Stage2SortSummaryRecord, ThreadDirectionRecord,
};
use tilo_actions::remote::person_knowledge::{
    AssertClaimRequest, ConfidenceLevel, ContradictionKind, EntityKind as Kind, EpistemicKind,
    KnowledgeAuthority as Authority, KnowledgeSphere, Predicate, UpsertEntityRequest,
};
pub use wire::Tier1GraphSynthesisOutput;
use wire::{ReadBetweenLinesTension, SemanticRelation};

/// A disposable view of the existing knowledge engine. The ordered IDs retain
/// the profiler's more specific labels without extending the action vocabulary.
#[derive(Default)]
pub struct ProfileKnowledge {
    book: KnowledgeBook,
    index: KnowledgeIndex,
    timestamp: i64,
    principal: Option<String>,
    identities: identity::Identities,
    admitted: BTreeSet<String>,
    edges: Vec<(String, String)>,
    alerts: Vec<(String, &'static str)>,
    excluded: Vec<String>,
}

fn entity(
    kind: Kind,
    name: &str,
    sphere: &str,
    status: &str,
    summary: &str,
) -> UpsertEntityRequest {
    let sphere = match (sphere, kind) {
        ("", Kind::Company) => "external",
        ("", Kind::Project | Kind::Goal) => "primary-company",
        _ => sphere,
    };
    let mut attributes = BTreeMap::new();
    attributes.insert("sphere".into(), sphere.to_owned());
    UpsertEntityRequest {
        kind,
        canonical_name: name.to_owned(),
        sphere: match KnowledgeSphere::parse(sphere) {
            Some(known) => known,
            None => match sphere {
                "core-team" | "founder" | "contractor" => KnowledgeSphere::PrimaryCompany,
                "personal-context" | "ex-partner" => KnowledgeSphere::Personal,
                "partner" | "advisor-board" => KnowledgeSphere::External,
                _ => KnowledgeSphere::General,
            },
        },
        attributes,
        summary: summary.to_owned(),
        status: status.to_owned(),
        ..Default::default()
    }
}

fn description(status: &str, summary: &str) -> String {
    if status.is_empty() {
        summary.to_owned()
    } else {
        format!("[{status}] {summary}").trim_end().to_owned()
    }
}

fn relation_predicate(pred: &str) -> Predicate {
    match (Predicate::parse(pred), pred) {
        (Some(known), _) => known,
        (None, "owns_goal" | "owns_project") => Predicate::Owns,
        (None, "decides_on") => Predicate::Decided,
        (None, "cofounder_of" | "investor_at") => Predicate::WorksAt,
        // More specific profiler verbs retain their exact label on the
        // edge. They never add new predicates to the durable action API.
        (None, _) => Predicate::RelatesToConcept,
    }
}

fn supported(predicate: Predicate, refs: &[String]) -> bool {
    !matches!(predicate, Predicate::WorksAt | Predicate::UsesTool)
        || refs
            .iter()
            .any(|id| !id.starts_with("src:note-") && id != "src:apps")
}

/// Call after resolving references against the current evidence. A note of
/// unknown authorship or app activity alone cannot establish employment or
/// a company's technology stack.
#[must_use]
pub fn supports_relation(predicate: &str, refs: &[String]) -> bool {
    let label = predicate
        .trim()
        .to_ascii_lowercase()
        .replace([' ', '-'], "_");
    supported(relation_predicate(&label), refs)
}

impl ProfileKnowledge {
    /// Baseline is always independent of both previously learned knowledge and
    /// the current model guesses. A real Me card can supply a missing profile.
    #[must_use]
    pub fn prepare(
        sections: &DeviceContextSections,
        sort: &Stage2SortSummaryRecord,
        valid: impl Fn(&str) -> bool,
    ) -> Self {
        let mut candidates = seed::profile_candidates(sections, sort.updated_at_ms);
        if let Some(me) = sections.contacts.iter().flatten().position(|c| c.is_me)
            && let Some(card) = sections.contacts.as_ref().and_then(|c| c.get(me))
        {
            let mut person = entity(Kind::Person, &card.name, "principal", "", &card.job_title);
            person.source_ref = format!("src:contact-{:03}", me.saturating_add(1));
            person.aliases.clone_from(&card.emails);
            person
                .attributes
                .insert("organization".into(), card.organization.clone());
            candidates.push(person);
        }
        candidates.retain(|req| valid(&req.source_ref));
        let mut graph = Self {
            timestamp: sort.updated_at_ms,
            identities: identity::Identities::from_candidates(&candidates),
            ..Self::default()
        };
        for mut req in candidates {
            let profile = req.source_ref == "src:profile";
            if req.kind == Kind::Person && (profile || req.attributes.contains_key("organization"))
            {
                if profile && let Some(p) = &sections.profile {
                    req.attributes
                        .insert("organization".into(), p.organization.clone());
                    req.attributes.insert("channel".into(), "Profile".into());
                }
                req.attributes.insert("role".into(), req.summary.clone());
                req.attributes.insert("sphere".into(), "principal".into());
                if let Some(id) = &graph.principal {
                    req.canonical_name = graph.book.entity_name(id);
                }
                graph.principal = graph.put(req, Authority::DecisionModel);
                continue;
            }
            if !matches!(
                req.kind,
                Kind::Company | Kind::Person | Kind::Project | Kind::System
            ) {
                continue;
            }
            // The common seeder suggests companies from email hosts. Those
            // guesses cannot be presented as verified organization names.
            if req.kind == Kind::Company
                && (req.source_ref.starts_with("src:mail-")
                    || req.source_ref.starts_with("src:cal-"))
            {
                continue;
            }
            if req.kind == Kind::Person {
                req.attributes.insert("role".into(), req.summary.clone());
            }
            graph.put(req, Authority::DecisionModel);
        }
        // Project the audited sort before synthesis, but only deterministic
        // records may appear in the baseline master sent alongside the sort.
        if let Some(batch) = PersonServices::profile_update(&DistillationProjection {
            sorted_universe: Some(sort),
            ..Default::default()
        }) {
            for mut req in batch.entities {
                if valid(&req.source_ref) && graph.resolve(req.kind, &req.canonical_name).is_none()
                {
                    req.aliases.clear();
                    graph.put(req, Authority::LargeModel);
                }
            }
        }
        graph
    }

    /// Only the caller's deterministic audit can establish source availability.
    /// No assertion here constitutes a lasting fact or a permission to act.
    pub fn master(
        mut self,
        reply: Tier1GraphSynthesisOutput,
        conflicts: &[SourceConflictRecord],
        directions: &[ThreadDirectionRecord],
        mentions: impl Fn(&str, &str) -> bool,
        birthday: impl Fn(&str) -> Option<(String, String)>,
        audit: impl Fn(&[String], &str) -> Vec<String>,
    ) -> Result<String, String> {
        if reply.organizations.is_none()
            && reply.people.is_none()
            && reply.projects.is_none()
            && reply.goals_and_commitments.is_none()
            && reply.relations.is_none()
            && reply.tensions.is_none()
            && reply.rejected_non_entities.is_none()
        {
            return Err("Missing graph response".into());
        }
        for item in reply.rejected_non_entities.unwrap_or_default() {
            self.reject(&item);
        }
        self.admitted.extend(self.principal.iter().cloned());
        for org in reply.organizations.unwrap_or_default() {
            let refs = audit(&org.source_refs, &org.summary);
            let mut req = entity(
                Kind::Company,
                &org.canonical_name,
                &org.sphere,
                &org.stage,
                &org.summary,
            );
            req.aliases = org
                .aliases
                .into_iter()
                .filter(|a| !a.contains('@') && (!a.contains('.') || seed::is_work_domain(a)))
                .collect();
            req.aliases
                .extend(org.domains.into_iter().filter(|d| seed::is_work_domain(d)));
            self.admit(req, &refs);
        }
        for person in reply.people.unwrap_or_default() {
            let refs = audit(&person.source_refs, &person.summary);
            let date = birthday(&person.canonical_name);
            self.person(person, &refs, date)?;
        }
        for project in reply.projects.unwrap_or_default() {
            let refs = audit(&project.source_refs, &project.summary);
            let req = entity(
                Kind::Project,
                &project.canonical_name,
                &project.sphere,
                &project.stage,
                &project.summary,
            );
            if let Some(id) = self.admit(req, &refs)
                && let Some(org) = self.organization(&project.organization, &refs)
            {
                self.link(
                    &org,
                    &id,
                    "owns_project",
                    &refs,
                    &SemanticRelation {
                        evidence: description(&project.stage, &project.summary),
                        ..Default::default()
                    },
                )?;
            }
        }
        for goal in reply.goals_and_commitments.unwrap_or_default() {
            let refs = audit(&goal.source_refs, &goal.summary);
            self.goal(goal, &refs)?;
        }
        for rel in reply.relations.unwrap_or_default() {
            let refs = audit(&rel.source_refs, &rel.evidence);
            self.relation(&rel, &refs, &mentions)?;
        }
        // Reserve room for the scoped deterministic alerts before hypotheses.
        self.conflicts(conflicts, &audit);
        self.operational_alerts(directions, &audit, &mentions)?;
        let deterministic = self.alerts.len();
        for tension in reply
            .tensions
            .unwrap_or_default()
            .into_iter()
            .take(18_usize.saturating_sub(deterministic))
        {
            let refs = audit(&tension.source_refs, &tension.detail);
            self.tension(tension, refs, false);
        }
        self.alerts.rotate_left(deterministic);
        Ok(self.format(true))
    }

    fn relation(
        &mut self,
        rel: &SemanticRelation,
        refs: &[String],
        mentions: &impl Fn(&str, &str) -> bool,
    ) -> Result<(), String> {
        let pred = rel
            .predicate
            .trim()
            .to_ascii_lowercase()
            .replace([' ', '-'], "_");
        if !valid_link(&pred, refs) {
            return Ok(());
        }
        if let Some(subject) = self.relation_endpoint(
            kind(&rel.subject_kind, Kind::Person),
            &rel.subject,
            refs,
            mentions,
        ) && let Some(object) = self.relation_endpoint(
            kind(&rel.object_kind, Kind::Company),
            &rel.object,
            refs,
            mentions,
        ) {
            self.link(&subject, &object, &pred, refs, rel)?;
        }
        Ok(())
    }

    fn conflicts(
        &mut self,
        conflicts: &[SourceConflictRecord],
        audit: &impl Fn(&[String], &str) -> Vec<String>,
    ) {
        for c in conflicts {
            let refs = audit(&[c.source_ref_a.clone(), c.source_ref_b.clone()], "");
            if refs.len() == 2 {
                self.tension(
                    ReadBetweenLinesTension {
                        kind: "competing-claim".into(),
                        title: c.topic.clone(),
                        detail: format!(
                            "Observed values: {} vs {} — {}",
                            c.claim_a, c.claim_b, c.note
                        ),
                        ..Default::default()
                    },
                    refs,
                    true,
                );
            }
        }
    }

    fn goal(
        &mut self,
        goal: wire::MasteredGoalOrCommitment,
        refs: &[String],
    ) -> Result<(), String> {
        let req = entity(
            Kind::Goal,
            &goal.title,
            &goal.sphere,
            &goal.status,
            &goal.summary,
        );
        let Some(id) = self.admit(req, refs) else {
            return Ok(());
        };
        let rel = SemanticRelation {
            evidence: description(&goal.status, &goal.summary),
            valid_from: goal.target_date_iso,
            ..Default::default()
        };
        let pred = match goal.kind.as_str() {
            "decision" => "decides_on",
            "commitment" => "committed_to",
            _ => "owns_goal",
        };
        if let Some(owner) = self.endpoint(Kind::Person, &goal.owner) {
            self.link(&owner, &id, pred, refs, &rel)?;
        }
        if let Some(org) = self.endpoint(Kind::Company, &goal.organization) {
            self.link(
                &org,
                &id,
                if pred == "owns_goal" {
                    "pursues_goal"
                } else {
                    "relates_to"
                },
                refs,
                &rel,
            )?;
        }
        Ok(())
    }

    fn link(
        &mut self,
        subject: &str,
        object: &str,
        pred: &str,
        refs: &[String],
        rel: &SemanticRelation,
    ) -> Result<(), String> {
        let predicate = relation_predicate(pred);
        if subject == object || !supported(predicate, refs) || refs.is_empty() {
            return Ok(());
        }
        // The profiler displays two citations. Keep the corroborating
        // source visible even when the first two are Notes or apps.
        let mut refs = refs.to_vec();
        refs.sort_by_key(|id| !supported(predicate, std::slice::from_ref(id)));
        let request = AssertClaimRequest {
            subject: subject.to_owned(),
            predicate,
            object_entity: Some(object.to_owned()),
            source_ref: refs.join(","),
            valid_from: rel.valid_from.clone(),
            slot_key: format!("{pred}-{object}"),
            explanation: clean_one_line(&rel.evidence, 800),
            epistemic: if rel.epistemic.is_empty() {
                EpistemicKind::Observed
            } else {
                EpistemicKind::parse(&rel.epistemic).ok_or("Unknown graph provenance")?
            },
            confidence: if rel.confidence.is_empty() {
                ConfidenceLevel::High
            } else {
                ConfidenceLevel::parse(&rel.confidence).ok_or("Unknown graph confidence")?
            },
            ..Default::default()
        };
        let result = self.book.assert_claim(
            &request,
            Authority::LargeModel,
            "distillation",
            self.timestamp,
            &mut self.index,
            &mut DirtySet::default(),
        )?;
        if !self.edges.iter().any(|(id, _)| id == &result.claim.id) {
            self.edges.push((result.claim.id, pred.to_owned()));
        }
        Ok(())
    }

    fn tension(&mut self, t: ReadBetweenLinesTension, refs: Vec<String>, deterministic: bool) {
        if refs.is_empty() || t.title.trim().is_empty() {
            return;
        }
        let (kind, label) = match t.kind.replace('_', "-").as_str() {
            "say-vs-do" => (ContradictionKind::SayVsDoTension, "Say vs. Do"),
            "competing-claim" | "conflict" => {
                (ContradictionKind::CompetingClaim, "Competing Claim")
            }
            "silent-dependency" => (ContradictionKind::SilentDependency, "Silent Dependency"),
            "cooling-relationship" => (ContradictionKind::SilentDependency, "Cooling Relationship"),
            "personal-context" => (ContradictionKind::SayVsDoTension, "Personal Context"),
            _ => (ContradictionKind::SayVsDoTension, "Hidden Risk"),
        };
        let subject = t
            .involved_entities
            .iter()
            .find_map(|name| {
                [Kind::Person, Kind::Company, Kind::Project, Kind::Goal]
                    .into_iter()
                    .find_map(|k| self.endpoint(k, name))
            })
            .unwrap_or_default();
        let key = format!(
            "{}|{}",
            if deterministic { "conflict" } else { "ai" },
            fold_key(&t.title)
        );
        if let Some(record) = self.book.record_contradiction(
            &key,
            kind,
            &subject,
            t.title,
            clean_one_line(&t.detail, 600),
            vec![],
            refs,
            self.timestamp,
            &mut DirtySet::default(),
        ) && !self.alerts.iter().any(|(id, _)| id == &record.id)
        {
            self.alerts.push((record.id, label));
        }
    }
}

fn valid_link(pred: &str, refs: &[String]) -> bool {
    !refs.is_empty()
        && !pred.is_empty()
        && pred.len() <= 40
        && pred.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        && !matches!(
            pred,
            "co_mentioned_with" | "mentioned_with" | "associated_with" | "connected_to"
        )
        && supported(relation_predicate(pred), refs)
}

fn kind(raw: &str, default: Kind) -> Kind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" => default,
        "organization" | "org" | "company" | "fund" | "vendor" | "institution" | "firm" => {
            Kind::Company
        }
        "person" | "people" | "human" => Kind::Person,
        "project" | "repo" | "system" | "product" | "initiative" => Kind::Project,
        "goal" | "milestone" | "plan" | "okr" | "commitment" | "decision" | "deliverable"
        | "risk" | "blocker" => Kind::Goal,
        "tool" | "mcp" | "app" | "service" => Kind::System,
        _ => Kind::Topic,
    }
}
