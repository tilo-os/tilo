//! A compound step can share a placement document without sharing a verb.
use super::{
    AmChange, Automerge, ChangeHash, CommitOptions, Patch, ReadDoc, Stamp, StoreError, read_as_of,
};
use collab_types::history::{
    authors::Unnamed,
    revert::{gesture_of, revert_changes, revert_changes_stamped},
};
use collab_types::touch::{content_of, touches};
use std::collections::BTreeSet;

pub(super) fn changed() -> StoreError {
    StoreError::History("This step no longer matches the records it changed.".to_owned())
}

fn local(stamp: &Stamp) -> bool {
    stamp
        .context
        .as_ref()
        .and_then(|c| c.invoker.as_ref())
        .is_none_or(|invoker| {
            Some(&invoker.acting.by) == stamp.invoked_by().as_ref()
                && invoker.acting.acted_for.is_empty()
        })
        && stamp.signed.is_none()
        && stamp.call.is_none()
        && stamp.parts.is_none()
        && stamp.acted_for.is_none()
}

pub(super) type Edits = Vec<(ChangeHash, Stamp)>;

/// Match the gesture and invocation the ordinary revert selects.
pub(super) fn select(doc: &Automerge, invocation: &str, gesture: Option<(&str, &str)>) -> Edits {
    doc.get_changes_meta(&[])
        .into_iter()
        .filter_map(|meta| {
            let s = Stamp::of_message(meta.message.as_deref()?)?;
            (s.invocation == invocation
                || gesture.is_some_and(|(g, who)| {
                    s.invoker == who && gesture_of(&s).as_deref() == Some(g)
                }))
            .then_some((meta.hash, s))
        })
        .collect()
}

pub(super) fn multiple(edits: &[(ChangeHash, Stamp)]) -> bool {
    edits
        .windows(2)
        .any(|pair| matches!(pair, [a,b] if a.1.verb!=b.1.verb))
}

/// Once any document needs separate verbs, establish the entire step's
/// provenance. Even a different document with a single verb is part of it.
pub(super) fn verify(
    store: &super::Store,
    selected: &mut [(&str, Edits)],
    called: &Stamp,
) -> Result<(), StoreError> {
    let actor = called.invoked_by().ok_or_else(changed)?;
    let mut seen = BTreeSet::new();
    let prior: BTreeSet<_> = selected
        .iter()
        .flat_map(|(_, edits)| edits.iter().map(|(_, s)| s.undoes.as_deref()))
        .collect();
    let grouped = prior.len() > 1;
    if grouped && prior.contains(&None) {
        return Err(changed());
    }
    let mut fields = BTreeSet::new();
    if !local(called)
        || called
            .context
            .as_ref()
            .is_some_and(|c| c.resource.is_some())
    {
        return Err(changed());
    }
    for (id, edits) in selected {
        if content_of(id).is_some() || (edits.len() > 1 && !multiple(edits)) {
            return Err(changed());
        }
        let doc = store.document(id).ok_or_else(changed)?;
        let single = edits.len() == 1;
        let mut links = BTreeSet::new();
        let mut previous = None;
        for (hash, source) in edits {
            if !local(source)
                || source.invoked_by().as_ref() != Some(&actor)
                || source.verb.is_empty()
                || source.verb.starts_with('$')
            {
                return Err(changed());
            }

            let original = doc.get_change_by_hash(hash).ok_or_else(changed)?;
            if grouped {
                let link = source.undoes.clone().ok_or_else(changed)?;
                if !links.insert(link) || previous.is_some_and(|prev| original.deps() != [prev]) {
                    return Err(changed());
                }
                previous = Some(*hash);
                group_target(doc, id, &original, source, &mut fields)?;
            }
            let target = source
                .context
                .as_ref()
                .and_then(|c| c.resource.as_ref())
                .ok_or_else(changed)?;
            if !grouped && !seen.insert(target.id.clone()) {
                return Err(changed());
            }
            verify_target(doc, id, &original, target, single)?;
        }
    }
    Ok(())
}

/// `UndoMany` writes a series of inverses with one invocation, each linked to
/// a different original. Legacy stamps need not carry a resource. Recover it
/// only from a proved field inverse, never from the action's arguments.
fn group_target(
    doc: &Automerge,
    id: &str,
    undo: &AmChange,
    source: &mut Stamp,
    fields: &mut BTreeSet<(String, String)>,
) -> Result<(), StoreError> {
    let link = source
        .undoes
        .as_deref()
        .filter(|v| !v.is_empty() && *v != source.invocation)
        .ok_or_else(changed)?;
    let mut before = doc.fork_at(undo.deps())?;
    let originals = select(&before, link, None);
    let [(hash, original)] = originals.as_slice() else {
        return Err(changed());
    };
    if !local(original)
        || original.undoes.is_some()
        || original.verb != source.verb
        || original.invoked_by() != source.invoked_by()
        || gesture_of(original).is_some()
    {
        return Err(changed());
    }
    let change = before.get_change_by_hash(hash).ok_or_else(changed)?;
    let written = touches(&before, id, &change).ok_or_else(changed)?;
    let reversed = touches(doc, id, undo).ok_or_else(changed)?;
    if written != reversed || written.readers.is_some() || written.resources.len() != 1 {
        return Err(changed());
    }
    let (item, part) = written.resources.into_iter().next().ok_or_else(changed)?;
    if part.made
        || part.removed
        || part.placed
        || part.retyped_from.is_some()
        || part.fields.is_empty()
        || !part
            .fields
            .iter()
            .all(|field| fields.insert((item.clone(), field.clone())))
    {
        return Err(changed());
    }
    let kind = part.kind.ok_or_else(changed)?;
    for stamp in [original, &*source] {
        if stamp
            .context
            .as_ref()
            .and_then(|c| c.resource.as_ref())
            .is_some_and(|r| r.id != item || r.kind != kind)
        {
            return Err(changed());
        }
    }
    let target = tilo_actions::ActionResource {
        id: item,
        kind,
        label: String::new(),
    };
    verify_target(&before, id, &change, &target, true)?;
    let expected =
        revert_changes_stamped(&before, link, None, source, &|_| true)?.ok_or_else(changed)?;
    before.apply_changes([expected])?;
    if before.hydrate(None) != doc.hydrate(Some(&[undo.hash()])) {
        return Err(changed());
    }
    source.context.get_or_insert_with(Default::default).resource = Some(target);
    Ok(())
}

fn attributed(step: &Stamp, source: &Stamp) -> Result<Stamp, StoreError> {
    let target = source
        .context
        .as_ref()
        .and_then(|c| c.resource.as_ref())
        .ok_or_else(changed)?;
    let mut context = step.context.as_deref().cloned().unwrap_or_default();
    context.resource = Some(tilo_actions::ActionResource {
        id: target.id.clone(),
        kind: target.kind.clone(),
        label: String::new(),
    });
    Ok(Stamp {
        context: Some(Box::new(context)),
        verb: source.verb.clone(),
        ..step.clone()
    })
}

/// Keep one verb for an ordinary step. For a split step even a document
/// with just one change needs its typed target preserved for Redo.
pub(super) fn by_action(
    doc: &Automerge,
    id: &str,
    invocation: &str,
    gesture: Option<(&str, &str)>,
    called: &Stamp,
    keep: &dyn Fn(&Patch) -> bool,
    split: Option<Edits>,
) -> Result<Vec<AmChange>, StoreError> {
    let Some(edits) = split else {
        return Ok(
            revert_changes_stamped(doc, invocation, gesture, called, keep)?
                .into_iter()
                .collect(),
        );
    };
    if let [(_, source)] = edits.as_slice() {
        let stamp = attributed(called, source)?;
        let change =
            revert_changes_stamped(doc, invocation, gesture, &stamp, keep)?.ok_or_else(changed)?;
        return Ok(vec![change]);
    }
    let whole =
        revert_changes_stamped(doc, invocation, gesture, called, keep)?.ok_or_else(changed)?;
    let step = Stamp::of(&whole).ok_or_else(changed)?;
    let mut working = automerge::AutoCommit::from(doc.clone());
    let mut result = Vec::new();
    for (hash, source) in edits.into_iter().rev() {
        let original = doc.get_change_by_hash(&hash).ok_or_else(changed)?;
        let stamp = attributed(&step, &source)?;
        let target = stamp
            .context
            .as_ref()
            .and_then(|c| c.resource.as_ref())
            .ok_or_else(changed)?;
        let inverse = reverse_one(&mut working, &original, &stamp)?;
        let applied = touches(working.committed_document(), id, &inverse).ok_or_else(changed)?;
        if applied.readers.is_some()
            || applied.resources.len() != 1
            || !applied.resources.contains_key(&target.id)
        {
            return Err(changed());
        }
        result.push(inverse);
    }
    // A retired field or a later write can make the ordinary inverse smaller.
    // Refuse rather than restoring anything the ordinary inverse left alone.
    let mut expected = doc.clone();
    expected.apply_changes([whole])?;
    if expected.hydrate(None) != working.committed_document().hydrate(None) {
        return Err(changed());
    }
    Ok(result)
}

fn reverse_one(
    working: &mut automerge::AutoCommit,
    original: &AmChange,
    stamp: &Stamp,
) -> Result<AmChange, StoreError> {
    let outcomes = revert_changes(
        working,
        &[(original.hash(), original.actor_id().to_hex_string())],
        &Unnamed,
    )
    .map_err(|_| changed())?;
    let [outcome] = outcomes.as_slice() else {
        return Err(changed());
    };
    if !outcome.wrote || !outcome.kept.is_empty() {
        return Err(changed());
    }
    working
        .commit_with(CommitOptions::default().with_message(stamp.message()))
        .ok_or_else(changed)?;
    working.get_last_local_change().ok_or_else(changed)
}

/// For a removal use the row at the original dependencies. For a creation use
/// the row it inserted. Neither the action label nor its arguments prove ownership.
fn verify_target(
    doc: &Automerge,
    id: &str,
    original: &AmChange,
    target: &tilo_actions::ActionResource,
    single: bool,
) -> Result<(), StoreError> {
    let touched = touches(doc, id, original).ok_or_else(changed)?;
    let part = touched.resources.get(&target.id).ok_or_else(changed)?;
    // Only the ordinary stamped inverse filters a founding write of readers.
    if (touched.readers.is_some() && !(single && part.made && original.deps().is_empty()))
        || touched.resources.len() != 1
        || part.retyped_from.is_some()
        || (part.placed && !part.made)
        || (part.made && part.removed)
    {
        return Err(changed());
    }
    let hash = original.hash();
    let (kinds, unplaced) = collab_types::claim::store_record_kinds_placed(
        id,
        Some(doc),
        std::slice::from_ref(original),
    );
    if !unplaced.is_empty()
        || !kinds
            .get(&hash.0)
            .is_some_and(|set| set.len() == 1 && set.contains(&target.kind))
    {
        return Err(changed());
    }
    let owner = collab_types::placed_owner(id).ok_or_else(changed)?;
    let current = doc.get_heads();
    let check = |at: Option<&[ChangeHash]>, present: bool| {
        let Ok(rows) = doc.get_all_at(
            automerge::ROOT,
            super::held_key(&target.id),
            at.unwrap_or(&current),
        ) else {
            return false;
        };
        if rows.len() != usize::from(present) {
            return false;
        }
        let row = read_as_of(doc, at, &target.id);
        match row {
            Some((kind, row)) => {
                present && kind == target.kind && row.parent.as_deref().unwrap_or(&kind) == owner
            }
            None => !present,
        }
    };
    if !check(Some(original.deps()), !part.made)
        || !check(Some(&[hash]), !part.removed)
        || !check(None, !part.removed)
    {
        return Err(changed());
    }
    for later in doc.get_changes(&[hash]) {
        let other = touches(doc, id, &later).ok_or_else(changed)?;
        if let Some(edit) = other.resources.get(&target.id)
            && (part.made
                || part.removed
                || edit.placed
                || edit.removed
                || edit.made
                || edit.retyped_from.is_some()
                || !edit.fields.is_disjoint(&part.fields))
        {
            return Err(changed());
        }
    }
    Ok(())
}
