//! Prepare a whole History move before publishing any of its documents.
use super::{
    AmChange, Arc, Automerge, BTreeSet, ChangeHash, HashMap, Kept, Patch, PatchAction, PatchLog,
    Prop, Stamp, Store, StoreError, Written, inverse, names_no_content, retired_in,
};
use collab_types::touch::content_of;

struct Prepared {
    id: String,
    readers: String,
    called: Stamp,
    changes: Vec<AmChange>,
    before: Vec<ChangeHash>,
    patches: Vec<Patch>,
    after: Arc<Automerge>,
}

impl Prepared {
    fn install(&self, store: &mut Store) {
        store.kept_call(&self.id, &self.called);
        for change in &self.changes {
            store.note_applied(&self.id, change);
        }
        store.docs.insert(self.id.clone(), Arc::clone(&self.after));
        store.written(&self.id);
        let rows = Store::touched_rows(&self.patches);
        store.index_loaded(
            &self.id,
            &self.readers,
            &self.after,
            Some((rows, &self.patches, &self.before)),
        );
    }
}

impl Store {
    pub(crate) fn undo_many(
        &mut self,
        steps: &[&str],
        stamp: &Stamp,
    ) -> Result<Vec<Written>, StoreError> {
        let scope = crate::wire::DraftScope {
            undo: true,
            ..Default::default()
        };
        let called = self.called.clone();
        let prepared = self.stage(&scope, |stage| {
            stage.called = called;
            stage.prepare_steps(steps, stamp)
        })?;
        let mut written = Vec::new();
        for part in prepared {
            part.install(self);
            written.extend(part.changes.into_iter().map(|change| Written {
                doc: part.id.clone(),
                readers: part.readers.clone(),
                change,
            }));
        }
        Ok(written)
    }

    fn prepare_steps(
        &mut self,
        steps: &[&str],
        stamp: &Stamp,
    ) -> Result<Vec<Prepared>, StoreError> {
        let mut docs: Vec<_> = self.index.documents().map(str::to_owned).collect();
        // Resources precede contents even when the index enumerates them in another order.
        docs.sort_by_key(|id| content_of(id).is_some());
        let mut retired = HashMap::new();
        for id in &docs {
            let heads = self.index.heads(id).ok_or_else(inverse::changed)?.to_vec();
            let doc = self.existing(id)?.ok_or_else(inverse::changed)?;
            // A valid but older source snapshot cannot establish the complete step.
            if doc.get_heads() != heads {
                return Err(inverse::changed());
            }
            if let Some((_, item)) = content_of(id) {
                retired
                    .entry(item)
                    .or_insert_with(BTreeSet::new)
                    .extend(retired_in(doc));
            }
        }
        let mut result = Vec::new();
        let mut seen = BTreeSet::new();
        for (i, &step) in steps.iter().enumerate() {
            if step.is_empty() || !seen.insert(step) {
                return Err(inverse::changed());
            }
            let gesture = self.gesture_of(&docs, step);
            let gesture = gesture.as_ref().map(|(g, a)| (g.as_str(), a.as_str()));
            let mut selected = Vec::new();
            for id in &docs {
                let doc = self.document(id).ok_or_else(inverse::changed)?;
                let edits = inverse::select(doc, step, gesture);
                if !edits.is_empty() {
                    selected.push((id.as_str(), edits));
                }
            }
            let split = selected.iter().any(|(_, edits)| inverse::multiple(edits));
            if split {
                if gesture.is_some() {
                    return Err(inverse::changed());
                }
                inverse::verify(self, &mut selected, stamp)?;
            }
            for (id, edits) in selected {
                let mut gone = BTreeSet::new();
                if let Some((_, item)) = content_of(id) {
                    gone.extend(retired.get(&item).into_iter().flatten().cloned());
                } else {
                    for (_, item) in self.index.held(id) {
                        gone.extend(retired.get(item).into_iter().flatten().cloned());
                    }
                }
                if let Some(part) =
                    self.prepare_document(id, step, gesture, stamp, &gone, split.then_some(edits))?
                {
                    // Only a subsequent step needs an intermediate index. No replay of a
                    // fallible change or load is needed on the live store.
                    if i < steps.len().saturating_sub(1) {
                        part.install(self);
                    }
                    result.push(part);
                }
            }
        }
        Ok(result)
    }

    fn prepare_document(
        &self,
        id: &str,
        step: &str,
        gesture: Option<(&str, &str)>,
        stamp: &Stamp,
        gone: &BTreeSet<String>,
        split: Option<inverse::Edits>,
    ) -> Result<Option<Prepared>, StoreError> {
        let doc = self.document(id).ok_or_else(inverse::changed)?;
        let called = self.stamp_for(id, stamp, &Kept::mark());
        let keep = |patch: &Patch| {
            let key = match &patch.action {
                PatchAction::PutMap { key, .. } | PatchAction::DeleteMap { key } => Some(key),
                _ => match patch.path.last() {
                    Some((_, Prop::Map(key))) => Some(key),
                    _ => None,
                },
            };
            !key.is_some_and(|key| gone.contains(key))
        };
        let changes = inverse::by_action(doc, id, step, gesture, &called, &keep, split)?;
        if changes.is_empty() {
            return Ok(None);
        }
        let mut after = doc.clone();
        let patches = if names_no_content(id) {
            after.apply_changes(changes.iter().cloned())?;
            Vec::new()
        } else {
            let mut log = PatchLog::active();
            after.apply_changes_log_patches(changes.iter().cloned(), &mut log)?;
            after.make_patches(&mut log)
        };
        Ok(Some(Prepared {
            id: id.to_owned(),
            readers: self
                .index
                .readers(id)
                .ok_or_else(inverse::changed)?
                .to_owned(),
            before: doc.get_heads(),
            after: Arc::new(after),
            called,
            changes,
            patches,
        }))
    }
}
