//! Temporary knowledge view during device isolation. Raw section keys are local
//! to a seed, not stable device IDs. Distillation keeps just the first citation
//! of a possibly mixed inference. Neither a later writer nor higher authority
//! establishes which device supplied the other fields.
use std::collections::BTreeSet;

use tilo_actions::remote::person_device_context::ContextSource;

use super::model::KnowledgeBook;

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

pub(super) fn project(book: &KnowledgeBook, independent: &[ContextSource]) -> KnowledgeBook {
    let visible = |reference: &str, by: &str| {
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
    };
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
    let mut view = book.clone();
    view.events.retain(|e| visible(&e.source_ref, &e.by));
    view.concepts.retain(|_, c| visible(&c.source_ref, &c.by));

    // A weaker upsert may fill blanks and add aliases without changing the
    // authoritative source. A claim can also mirror its value onto status.
    let mut mixed: BTreeSet<_> = book.merged_into.values().collect();
    for c in book
        .claims
        .values()
        .filter(|c| !visible(&c.source_ref, &c.by))
    {
        mixed.insert(&c.subject_id);
        mixed.extend(c.object_entity_id.iter());
    }
    view.entities.retain(|id, e| {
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
    view.merged_into.clear();
    view.claims.retain(|_, c| {
        visible(&c.source_ref, &c.by)
            && view.entities.contains_key(&c.subject_id)
            && c.object_entity_id
                .as_ref()
                .is_none_or(|id| view.entities.contains_key(id))
    });
    let claims = view.claims.keys().cloned().collect::<BTreeSet<_>>();
    for c in view.claims.values_mut() {
        // Reassertion can fill an empty explanation without replacing by or source.
        c.explanation.clear();
        c.supersedes = c.supersedes.take().filter(|id| claims.contains(id));
        c.superseded_by = c.superseded_by.take().filter(|id| claims.contains(id));
    }
    view.contradictions.retain(|_, c| {
        // A competing report may have no claim, or quote a refused assertion.
        !c.claim_ids.is_empty()
            && c.claim_ids.iter().all(|id| claims.contains(id))
            && !c.source_refs.is_empty()
            && c.source_refs.iter().all(|r| visible(r, ""))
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
    view
}

impl super::PersonServices {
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
        let Some(sources) = self.independent_graph_sources(asking.person()) else {
            return Ok(());
        };
        let visible = project(book, &sources);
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
