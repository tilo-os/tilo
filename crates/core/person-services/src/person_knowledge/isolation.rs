//! Temporary knowledge view during device isolation. Raw section keys are local
//! to a seed, not stable device IDs. Distillation keeps just the first citation
//! of a possibly mixed inference. Neither a later writer nor higher authority
//! establishes which device supplied the other fields.
use std::collections::BTreeSet;

use tilo_actions::remote::person_device_context::ContextSource;

use super::model::KnowledgeBook;
use crate::person_device_context::ProfileDecisions;

/// Profile keys are local to a scan. A person can decline an employment
/// statement after several devices have contributed to one mastered entity.
/// Recheck each current Profile independently, including after a replacement
/// has left a historical role or company in the cached graph.
pub(super) struct Projection {
    pub(super) independent: Vec<ContextSource>,
    pub(super) decisions: Option<ProfileDecisions>,
    pub(super) isolated: bool,
}

impl super::PersonServices {
    pub(super) fn graph_projection(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> Option<Projection> {
        let (sources, decisions) = self.graph_sources(person, workspace);
        if sources.is_none() && decisions.is_none() {
            return None;
        }
        let isolated = sources.is_some();
        let mut independent = sources.unwrap_or_else(|| ContextSource::ALL.to_vec());
        if decisions.is_some() {
            independent.retain(|s| *s != ContextSource::Profile);
        }
        Some(Projection {
            independent,
            decisions,
            isolated,
        })
    }
}

fn seed_section(reference: &str) -> Option<ContextSource> {
    use ContextSource as Source;
    match reference.strip_prefix("src:")?.split('-').next()? {
        "profile" | "wallet" => Some(Source::Profile),
        "contact" => Some(Source::Contacts),
        "cal" => Some(Source::Calendar),
        "rem" => Some(Source::Reminders),
        "msg" => Some(Source::Messages),
        "note" => Some(Source::Notes),
        "mail" => Some(Source::Mail),
        "browsing" => Some(Source::Browsing),
        "apps" => Some(Source::Apps),
        "file" | "ai" => Some(Source::Files),
        _ => None,
    }
}

fn imported(by: &str) -> bool {
    matches!(by, "device-sync" | "distillation")
}

fn visible(reference: &str, by: &str, independent: &[ContextSource], isolated: bool) -> bool {
    if !isolated {
        // A statement decision is narrower than a source withdrawal.
        // Other evidence, including ordinary distillation, remains visible.
        return reference != "src:profile" || (!by.is_empty() && !imported(by));
    }
    if by == "distillation"
        || matches!(
            reference,
            "" | "inferred:no-raw-source" | "event:distillation" | "src:device-sync"
        )
    {
        return false;
    }
    match seed_section(reference) {
        Some(section) => independent.contains(&section),
        None => !imported(by),
    }
}

// A refused role has no claim of its own. The earlier weak entity
// upsert can still have filled the person's blank summary.
fn refused_profile_roles(book: &KnowledgeBook) -> BTreeSet<&String> {
    book.contradictions
        .values()
        .filter(|conflict| {
            conflict.source_refs.iter().any(|r| r == "src:profile")
                && conflict.claim_ids.iter().any(|id| {
                    book.claims
                        .get(id)
                        .is_some_and(|c| c.predicate == super::Predicate::RoleIs)
                })
        })
        .map(|conflict| &conflict.subject_id)
        .collect()
}

pub(super) fn project(
    book: &KnowledgeBook,
    independent: &[ContextSource],
    isolated: bool,
) -> KnowledgeBook {
    let visible = |reference: &str, by: &str| visible(reference, by, independent, isolated);
    // A person can have several workspace graphs. A hold elsewhere must
    // not strip a hand-edited graph with no device import material.
    if !book.events.iter().any(|e| imported(&e.by))
        && !book
            .entities
            .values()
            .any(|e| imported(&e.by) || !visible(&e.source_ref, &e.by))
        && !book
            .claims
            .values()
            .any(|c| imported(&c.by) || !visible(&c.source_ref, &c.by))
        && !book
            .contradictions
            .values()
            .any(|c| c.claim_ids.is_empty() || c.source_refs.iter().any(|r| !visible(r, "")))
    {
        return book.clone();
    }
    let mut view = filter_sources(book, independent, isolated);
    prune(&mut view, independent, isolated);
    view
}

fn filter_sources(
    book: &KnowledgeBook,
    independent: &[ContextSource],
    isolated: bool,
) -> KnowledgeBook {
    let visible = |reference: &str, by: &str| visible(reference, by, independent, isolated);
    let mut view = book.clone();
    view.events.retain(|e| visible(&e.source_ref, &e.by));
    view.concepts.retain(|_, c| visible(&c.source_ref, &c.by));

    // A weaker upsert may fill blanks and add aliases without changing the
    // authoritative source. A claim can also mirror its value onto status.
    let mut mixed = if isolated {
        book.merged_into.values().collect()
    } else {
        refused_profile_roles(book)
    };
    let mut roles = BTreeSet::new();
    for c in book
        .claims
        .values()
        .filter(|c| !visible(&c.source_ref, &c.by))
    {
        if isolated {
            mixed.insert(&c.subject_id);
            mixed.extend(c.object_entity_id.iter());
        } else if c.predicate == super::Predicate::RoleIs {
            roles.insert((&c.subject_id, &c.object_literal));
        }
    }
    view.entities.retain(|id, e| {
        if !isolated {
            // A weaker profile upsert can fill an independent identity's
            // blank summary without changing its source or authority.
            if roles.contains(&(id, &e.summary)) || (mixed.contains(id) && imported(&e.by)) {
                e.summary.clear();
            }
            return visible(&e.source_ref, &e.by);
        }
        let independent_identity = visible(&e.source_ref, "")
            && seed_section(&e.source_ref).is_none()
            && (e.authority.is_person() || e.by == "device-sync");
        if !independent_identity && !visible(&e.source_ref, &e.by) {
            return false;
        }
        let amended = mixed.contains(id) || e.updated_at_ms != e.created_at_ms;
        // A later seed can match an old alias. Its new section reference
        // does not prove the origin of the original canonical name.
        if amended && !independent_identity && seed_section(&e.source_ref).is_some() {
            return false;
        }
        if amended || (imported(&e.by) && independent_identity) {
            e.aliases.clear();
            e.attributes.clear();
            e.summary.clear();
            e.status.clear();
        }
        true
    });
    view.claims.retain(|_, c| visible(&c.source_ref, &c.by));
    view
}

// Prune only once the visible endpoints are known. An ordinary Profile
// replacement can restore the same person, with independent incoming and
// outgoing edges. Isolation must prune before any replacement is applied.
pub(super) fn prune(view: &mut KnowledgeBook, independent: &[ContextSource], isolated: bool) {
    view.merged_into
        .retain(|_, id| !isolated && view.entities.contains_key(id));
    view.claims.retain(|_, c| {
        view.entities.contains_key(&c.subject_id)
            && c.object_entity_id
                .as_ref()
                .is_none_or(|id| view.entities.contains_key(id))
    });
    let claims = view.claims.keys().cloned().collect::<BTreeSet<_>>();
    for c in view.claims.values_mut() {
        // Reassertion can fill an empty explanation without replacing by or source.
        if isolated {
            c.explanation.clear();
        }
        c.supersedes = c.supersedes.take().filter(|id| claims.contains(id));
        c.superseded_by = c.superseded_by.take().filter(|id| claims.contains(id));
    }
    view.contradictions.retain(|_, c| {
        // A competing report may have no claim, or quote a refused assertion.
        (!isolated || !c.claim_ids.is_empty())
            && c.claim_ids.iter().all(|id| claims.contains(id))
            && (!isolated || !c.source_refs.is_empty())
            && c.source_refs
                .iter()
                .all(|r| visible(r, "", independent, isolated))
            && (c.subject_id.is_empty() || view.entities.contains_key(&c.subject_id))
    });
    view.updated_at_ms = view
        .entities
        .values()
        .map(|e| e.updated_at_ms)
        .chain(view.concepts.values().map(|c| c.updated_at_ms))
        .chain(view.claims.values().map(|c| c.recorded_at_ms))
        .chain(view.events.iter().map(|e| e.recorded_at_ms))
        .max()
        .unwrap_or_default();
}

impl super::PersonServices {
    pub(super) fn before_reseeding(
        &self,
        person: &[u8; 32],
        book: &KnowledgeBook,
        sources: &Projection,
    ) -> KnowledgeBook {
        if sources.isolated {
            return project(book, &sources.independent, true);
        }
        let mut view = filter_sources(book, &sources.independent, false);
        if view.entities.values().any(|e| e.by == "distillation")
            || view.claims.values().any(|c| c.by == "distillation")
        {
            match self.load_device_open_loops(person) {
                Ok(reports) => exclude_flattened(book, &mut view, reports),
                Err(error) => {
                    // With an unreadable ledger the lossy report rows cannot
                    // prove their origin. Independent writers and raw seeds
                    // are unaffected, and no stored material is changed.
                    tracing::warn!(%error, "could not check prior report citations");
                    view.entities
                        .retain(|_, e| e.by != "distillation" || e.authority.is_person());
                    view.claims
                        .retain(|_, c| c.by != "distillation" || c.authority.is_person());
                }
            }
        }
        view
    }

    /// An edit receipt can itself read existing data. Check before changing
    /// anything, under the same graph slot as the action. Single-entity
    /// upserts have a precise target. Other graph edits can return conflicts,
    /// rewired neighbours, downstream impacts or paths from the whole graph.
    pub(super) fn check_graph_response(
        &self,
        asking: &super::PersonCaller,
        book: &KnowledgeBook,
        upsert: Option<&super::UpsertEntityRequest>,
    ) -> Result<(), String> {
        if asking.is_person() {
            return Ok(());
        }
        let Some(sources) = self.graph_projection(asking.person(), Some(asking.workspace())) else {
            return Ok(());
        };
        let mut visible = self.before_reseeding(asking.person(), book, &sources);
        if !sources.isolated {
            prune(&mut visible, &sources.independent, false);
        }
        let safe = if let Some(request) = upsert {
            let (_, id) = book.upsert_target(request);
            id == visible.upsert_target(request).1
                && id.is_none_or(|id| book.entities.get(&id) == visible.entities.get(&id))
        } else {
            book.entities == visible.entities
                && book.claims == visible.claims
                && book.contradictions == visible.contradictions
                && book.merged_into == visible.merged_into
        };
        if !safe {
            return Err(
                "Knowledge changes involving unverified device context are on hold.".into(),
            );
        }
        Ok(())
    }
}

// Older versions mastered reports *before* checking all the citations.
// Compare the two typed projections of the same sealed report. Only exclude
// exact distillation contributions missing from the independent projection.
// No inference from job words, goal titles, or unrelated file citations.
fn exclude_flattened(
    book: &KnowledgeBook,
    view: &mut KnowledgeBook,
    mut reports: crate::person_device_context::OpenLoopsBook,
) {
    use super::{DistillationProjection, PersonServices};
    use std::collections::BTreeMap;

    let Some(original) = PersonServices::profile_update(&DistillationProjection::reports(&reports))
    else {
        return;
    };
    ProfileDecisions::default().project_reports(&mut reports);
    let independent = PersonServices::profile_update(&DistillationProjection::reports(&reports));
    let retained = independent
        .iter()
        .flat_map(|u| &u.entities)
        .map(|e| ((e.kind, &e.canonical_name), e))
        .collect::<BTreeMap<_, _>>();
    let original_entities = original
        .entities
        .iter()
        .map(|e| ((e.kind, &e.canonical_name), e))
        .collect::<BTreeMap<_, _>>();

    // Compare the exact typed endpoints in the original book, even if a
    // Profile endpoint is temporarily absent while the view is reseeded.
    let key = |c: &super::AssertClaimRequest| {
        (
            c.subject.clone(),
            c.predicate,
            c.object_entity.clone(),
            super::model::clean_text(&c.object_literal, 1000),
            c.source_ref.clone(),
        )
    };
    let mut excluded = original.claims.iter().map(key).collect::<BTreeSet<_>>();
    for edge in independent.iter().flat_map(|u| &u.claims).map(key) {
        excluded.remove(&edge);
    }
    let endpoint = |id: &String| book.entities.get(id).map(|e| e.canonical_name.clone());
    view.claims.retain(|_, c| {
        c.by != "distillation"
            || c.authority.is_person()
            || !endpoint(&c.subject_id).is_some_and(|subject| {
                excluded.contains(&(
                    subject,
                    c.predicate,
                    c.object_entity_id.as_ref().and_then(endpoint),
                    c.object_literal.clone(),
                    c.source_ref.clone(),
                ))
            })
    });
    view.entities.retain(|_, e| {
        if e.by != "distillation" || e.authority.is_person() {
            return true;
        }
        let id = (e.kind, &e.canonical_name);
        let Some(old) = original_entities.get(&id) else {
            return true;
        };
        if old.source_ref != e.source_ref {
            return true;
        }
        let Some(kept) = retained.get(&id) else {
            return false;
        };
        if e.summary == old.summary && old.summary != kept.summary {
            e.summary.clear();
        }
        if e.status == old.status && old.status != kept.status {
            e.status.clear();
        }
        true
    });
}
