//! Prepare a whole History move before publishing any of its documents.
use super::{
    AmChange, Arc, Automerge, BTreeSet, ChangeHash, FIELDS, HashMap, Kept, ObjId, Patch,
    PatchAction, PatchLog, Prop, ROOT, ReadDoc, Stamp, Store, StoreError, Written, held_key,
    inverse, latest_steps, names_no_content, retired_in,
};
use collab_types::touch::{content_of, content_resource};
use std::cell::Cell;

/// Field names belong to one map in one document. Siblings can share a
/// placement document and use the very same name for a live field.
type Retired = HashMap<ObjId, BTreeSet<String>>;

fn retired_patch(fields: &Retired, patch: &Patch) -> bool {
    let retired = |obj: &ObjId, key: &str| fields.get(obj).is_some_and(|names| names.contains(key));
    // A splice, set member or nested map entry belongs to the field above it.
    if patch
        .path
        .iter()
        .any(|(obj, prop)| matches!(prop, Prop::Map(key) if retired(obj, key)))
    {
        return true;
    }
    match &patch.action {
        PatchAction::PutMap { key, .. }
        | PatchAction::DeleteMap { key }
        | PatchAction::Increment {
            prop: Prop::Map(key),
            ..
        } => retired(&patch.obj, key),
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    None,
    RetiredOnly,
    Live,
}

#[derive(Clone, Copy)]
enum Empty {
    Allowed,
    RequireRetiredStep,
}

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
    /// A single named command must account for its own result, even inside a batch.
    pub(crate) fn undo_named(
        &mut self,
        step: &str,
        stamp: &Stamp,
    ) -> Result<Vec<Written>, StoreError> {
        self.apply_steps(&[step], stamp, Empty::RequireRetiredStep)
    }

    pub(crate) fn undo_many(
        &mut self,
        steps: &[&str],
        stamp: &Stamp,
    ) -> Result<Vec<Written>, StoreError> {
        self.apply_steps(steps, stamp, Empty::Allowed)
    }

    fn apply_steps(
        &mut self,
        steps: &[&str],
        stamp: &Stamp,
        empty: Empty,
    ) -> Result<Vec<Written>, StoreError> {
        let scope = crate::wire::DraftScope {
            undo: true,
            ..Default::default()
        };
        let called = self.called.clone();
        let prepared = self.stage(&scope, |stage| {
            stage.called = called;
            stage.prepare_steps(steps, stamp, empty)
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

    /// Load the whole step before deciding anything about an empty result.
    /// A retirement belongs to the record's current content and field maps.
    fn load_for_undo(&mut self, docs: &[String]) -> Result<HashMap<String, Retired>, StoreError> {
        let mut retired = HashMap::<String, Retired>::new();
        for id in docs {
            let heads = self.index.heads(id).ok_or_else(inverse::changed)?.to_vec();
            let doc = self.existing(id)?.ok_or_else(inverse::changed)?;
            // A valid but older source snapshot cannot establish the complete step.
            if doc.get_heads() != heads {
                return Err(inverse::changed());
            }
            let Some((kind, item)) = content_resource(id) else {
                continue;
            };
            let names = retired_in(doc);
            if names.is_empty() || self.content_doc(&kind, &item).as_ref() != Some(id) {
                continue;
            }
            let row = self.index.get(&kind, &item).ok_or_else(inverse::changed)?;
            let placed = self.document(&row.doc).ok_or_else(inverse::changed)?;
            let (_, record) = placed
                .get(ROOT, held_key(&item))?
                .ok_or_else(inverse::changed)?;
            if let Some((_, fields)) = placed.get(&record, FIELDS)? {
                retired
                    .entry(row.doc.clone())
                    .or_default()
                    .insert(fields, names.clone());
            }
            retired.entry(id.clone()).or_default().insert(ROOT, names);
        }
        Ok(retired)
    }

    /// Only the selected original calls can establish a retired step. Include
    /// inverse links from every writer: another member may have taken it back.
    fn still_stands(
        &self,
        docs: &[String],
        originals: &BTreeSet<String>,
    ) -> Result<bool, StoreError> {
        let mut history = Vec::new();
        for id in docs {
            let doc = self.document(id).ok_or_else(inverse::changed)?;
            let mut touches = self
                .touches
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let read = touches.entry(id.clone()).or_default();
            history.extend(
                read.read_invoked(doc)
                    .iter()
                    .filter(|step| step.undoes.is_some() || originals.contains(&step.invocation))
                    .cloned(),
            );
            drop(touches);
        }
        Ok(!latest_steps(history, 1).0.is_empty())
    }

    fn prepare_steps(
        &mut self,
        steps: &[&str],
        stamp: &Stamp,
        empty: Empty,
    ) -> Result<Vec<Prepared>, StoreError> {
        let mut docs: Vec<_> = self.index.documents().map(str::to_owned).collect();
        // Resources precede contents even when the index enumerates them in another order.
        docs.sort_by_key(|id| content_of(id).is_some());
        let retired = self.load_for_undo(&docs)?;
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
            let mut retired_only = !selected.is_empty();
            let mut originals = BTreeSet::new();
            for (id, edits) in selected {
                let fields = retired.get(id);
                let effect = Cell::new(Effect::None);
                let keep = |patch: &Patch| {
                    if fields.is_some_and(|fields| retired_patch(fields, patch)) {
                        if effect.get() == Effect::None {
                            effect.set(Effect::RetiredOnly);
                        }
                        false
                    } else {
                        effect.set(Effect::Live);
                        true
                    }
                };
                if fields.is_some() && matches!(empty, Empty::RequireRetiredStep) {
                    for (_, original) in &edits {
                        retired_only &=
                            original.undoes.is_none() && original.invoker == stamp.invoker;
                        originals.insert(original.invocation.clone());
                    }
                }
                if let Some(part) =
                    self.prepare_document(id, step, gesture, stamp, &keep, split.then_some(edits))?
                {
                    // Only a subsequent step needs an intermediate index. No replay of a
                    // fallible change or load is needed on the live store.
                    if i < steps.len().saturating_sub(1) {
                        part.install(self);
                    }
                    result.push(part);
                }
                retired_only &= effect.get() == Effect::RetiredOnly;
            }
            // An active step made inert by retirement needs no change or Redo.
            if result.is_empty()
                && matches!(empty, Empty::RequireRetiredStep)
                && !(retired_only && self.still_stands(&docs, &originals)?)
            {
                return Err(StoreError::History("nothing to undo".to_owned()));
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
        keep: &dyn Fn(&Patch) -> bool,
        split: Option<inverse::Edits>,
    ) -> Result<Option<Prepared>, StoreError> {
        let doc = self.document(id).ok_or_else(inverse::changed)?;
        let called = self.stamp_for(id, stamp, &Kept::mark());
        let changes = inverse::by_action(doc, id, step, gesture, &called, keep, split)?;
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
