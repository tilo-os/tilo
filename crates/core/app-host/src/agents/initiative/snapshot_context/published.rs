//! Resolve a *single* offered resource through its current catalogue. No app
//! enumeration, model-provided actions, or guesses about an unfamiliar schema.

use collab_types::history::VersionKind;
use tilo_actions::remote::{CatalogueQuery, RemoteActionTarget, ResourceWake};
use tilo_actions::{ActionAddress, ActionDescriptor, ActionKind, ConfirmationPolicy};
use tilo_member_types::AppId;

use super::{
    Asked, BTreeSet, Candidate, Duration, Initiative, OPTIONAL, RECORDS, ResourceReads,
    SnapshotObservation, Source, TASKS, VerifiedOwner, Wanted, address, timestamp,
};
use crate::agents::initiative::manual;

async fn offered(
    asked: &Asked<'_>,
    owner: &VerifiedOwner,
    app: &str,
    resource: &str,
    action: &str,
) -> Option<ActionDescriptor> {
    let target = ActionAddress::new(resource, action);
    let query = CatalogueQuery {
        provider: Some(app.to_owned()),
        app_id: Some(app.to_owned()),
        target: Some(target.clone()),
        max_results: 2,
        ..CatalogueQuery::default()
    };
    let page = owner.through.query(asked.caller, query).await?.ok()?;
    if page.stale_cursor
        || page.unavailable.is_some()
        || !page.next_cursor.is_empty()
        || page.rows.len() != 1
    {
        return None;
    }
    let row = page.rows.into_iter().next()?;
    let desc = row.action?;
    (row.provider == app
        && row.app_id == app
        && row.resource.id == resource
        && row.resource.kind == desc.resource_kind
        && desc.address == target
        && !desc.contract.leaves()
        && !desc.contract.requires_confirmation()
        && desc.contract.advertised_confirmation() == ConfirmationPolicy::None
        && desc.contract.effects.is_empty()
        && desc.contract.availability.is_available())
    .then_some(desc)
}

/// Name only an existing, typed, published record. Never resolve a bare title,
/// a package root or a reference outside the workspace of the current review.
pub(in crate::agents::initiative) fn record(reference: &str) -> Option<(&str, &str)> {
    let (app, id) = reference.strip_prefix("tl:")?.split_once(':')?;
    (AppId::is_valid(app)
        && id.split('/').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        }))
    .then_some((app, id))
}

pub(super) async fn exact_records(
    reads: &dyn ResourceReads,
    asked: &Asked<'_>,
    owner: &VerifiedOwner,
    wanted: Wanted<'_>,
) -> Vec<Candidate> {
    let refs: BTreeSet<_> = match wanted {
        Wanted::Resource(reference) => [reference].into(),
        Wanted::Reviewed(items) => items
            .iter()
            .filter(|item| item.kind == "resource")
            .filter_map(|item| item.reference.as_deref())
            .collect(),
        Wanted::Recent | Wanted::Words(_) => return Vec::new(),
    };
    let unknown = refs.into_iter().filter_map(|reference| {
        let (app, id) = record(reference)?;
        (!RECORDS.iter().any(|(known, _)| *known == app)).then_some((reference, app, id))
    });
    futures::future::join_all(unknown.map(|(reference, app, id)| async move {
        tokio::time::timeout(OPTIONAL, async {
            let desc = offered(asked, owner, app, reference, "read").await?;
            let contract = &desc.contract;
            if !desc.resource_kind.starts_with(&format!("tl.{app}."))
                || !contract.reads_resource()
                || contract.kind != ActionKind::Read
                || contract.tags.iter().any(|tag| {
                    matches!(
                        tag.as_str(),
                        tilo_actions::WINDOW_PAGE_TAG
                            | tilo_actions::SECRET_ANSWER_TAG
                            | tilo_actions::PERSON_ANSWERS_TAG
                    )
                })
            {
                return None;
            }
            // The common version projection is safe for an unfamiliar type.
            // Never dump arbitrary fields or private content from its store.
            let source = Source {
                reads,
                asked,
                app,
                kind: &desc.resource_kind,
            };
            let version = source.version(id).await?;
            let change = match version.kind {
                VersionKind::Made => "Created",
                VersionKind::Changed => "Changed",
                VersionKind::Removed => return None,
            };
            let stamp = version.stamp.as_ref()?;
            let origin = stamp.invoked_by();
            let who = match origin.as_ref() {
                Some(actor) if actor.person_id() == Some(&asked.owner.1) => "you",
                Some(actor) if actor.agent_id().is_some() => "an agent",
                Some(_) => "another actor",
                None => "an unknown actor",
            };
            let verb = if stamp.undoes.is_some() {
                "undo"
            } else {
                &stamp.verb
            };
            let text = format!(
                "{change} by {who} · {verb}\nLatest saved revision. Unsaved edits are not included."
            );
            let item = SnapshotObservation {
                id: String::new(),
                kind: "resource".into(),
                label: desc.resource_label,
                text,
                partial: true,
                at_ms: timestamp(&stamp.at),
                reference: Some(reference.into()),
            };
            Candidate::of(asked, item, u32::MAX, &version.change, 0)
        })
        .await
        .ok()
        .flatten()
    }))
    .await
    .into_iter()
    .flatten()
    .collect()
}

/// Only offer the existing Tasks operation. The client must still display
/// the exact material, ask the person, and invoke it under their live grants.
pub(in crate::agents::initiative) async fn assignment_offer(
    service: &Initiative,
    asked: &Asked<'_>,
    owner: &VerifiedOwner,
) -> Option<String> {
    tokio::time::timeout(OPTIONAL, async {
        let desc = offered(
            asked,
            owner,
            TASKS,
            &format!("tl:{TASKS}"),
            "submit_assignment",
        )
        .await?;
        if desc.contract.kind != ActionKind::Undoable
            || !desc.contract.can_be_undone()
            || ![
                "who",
                "submission",
                "goal",
                "source",
                "revision",
                "anchor",
                "snapshot",
                "independent",
                "seconds",
            ]
            .iter()
            .all(|name| desc.params.iter().any(|p| p.name.as_ref() == *name))
        {
            return None;
        }
        let (agent, policy) = service
            .primary_in_private_workspace(&asked.owner.0, &asked.person)
            .await?;
        let allowed = ["take_assignment", "finish_assignment"]
            .into_iter()
            .all(|action| {
                let target = RemoteActionTarget {
                    provider: TASKS.to_owned(),
                    address: ActionAddress::new(format!("tl:{TASKS}"), action),
                };
                manual::permitted(&policy, &asked.owner.0, &agent, &target)
            });
        allowed.then_some(agent.id.0)
    })
    .await
    .ok()
    .flatten()
}

/// Subscribe first, then check the selected version. Recheck after the
/// wake *or* timeout. A wake is never proof a condition has been met.
pub(in crate::agents::initiative) async fn wait_for_change(
    service: &Initiative,
    asked: &Asked<'_>,
    owner: &VerifiedOwner,
    item: &SnapshotObservation,
) -> Option<&'static str> {
    let (app, id) = record(item.reference.as_deref()?)?;
    let reads = owner.through.resource_reads()?;
    let at = address(asked, app, id);
    let (wake, waiting) = ResourceWake::new();
    tokio::time::timeout(OPTIONAL, reads.watch(asked.caller, &at, &wake))
        .await
        .ok()?
        .ok()?;
    let current = || super::validate(service, asked, owner, std::slice::from_ref(item));
    if current().await.is_err() {
        return Some("changed");
    }
    let _ = tokio::time::timeout(Duration::from_secs(30), waiting).await;
    Some(if current().await.is_ok() {
        "current"
    } else {
        "changed"
    })
}
