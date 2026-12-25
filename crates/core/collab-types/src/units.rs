//! Which storage units a change writes, read without the app's code.
//!
//! A record with storage units beside itself (`#[model(unit)]` fields and
//! the items of unit collections) is mapped by the storage patterns its kind
//! declares (`comments/*`, `body`), as `tilo_resource::footprint` indexes
//! them. A receiver applies a change to the record as it was, lists the
//! operations the change made, and maps each to the unit whose pattern it
//! falls under: the record itself (the empty path) when it falls under none.
//! The patterns are the ones the kind declares, never the index the record
//! keeps or the one a change brings, so a change cannot retarget the judge;
//! a kind that declares no units has only the record unit. The author lists
//! the same units in the change's claim; a receiver refuses a change that
//! wrote a unit its claim leaves out.

use automerge::{AutoCommit, Change, Prop};
use tilo_actions::PathStep;
use tilo_automerge::ApplyIncoming;

use crate::claim::UnitPath;

/// The document key of a record's unit index.
pub const UNIT_INDEX: &str = "_units";

/// The key a collection item keeps its value under, inside its entry.
const ITEM_VALUE: &str = "v";

/// The unit the storage keys `keys` fall under, by `patterns`, and how far
/// below the unit's own key they lie: 0 at it (the unit made), 1 for an
/// entry directly in it (an item put into an outbox), more for what is
/// inside such an entry (its settlement).
///
/// A write whose keys are a prefix of a pattern writes the unit beneath it:
/// making, replacing or deleting the container an item unit's entries live
/// in writes every entry in it, so it is judged as a write of the unit. The
/// closest such unit is the one it writes: a container clears every entry
/// beneath it, never the units of one entry alone.
fn unit_of(patterns: &[Vec<String>], keys: &[String]) -> (UnitPath, usize) {
    if keys.is_empty() {
        return (Vec::new(), 0);
    }
    let matches = |pattern: &&Vec<String>| {
        pattern
            .iter()
            .zip(keys)
            .all(|(want, key)| want == "*" || want == key)
    };
    let under = patterns
        .iter()
        .filter(|pattern| pattern.len() <= keys.len())
        .filter(matches)
        .max_by_key(|pattern| pattern.len());
    let above = patterns
        .iter()
        .filter(|pattern| pattern.len() > keys.len())
        .filter(matches)
        .min_by_key(|pattern| pattern.len());
    let Some(pattern) = under.or(above) else {
        return (Vec::new(), 0);
    };
    let mut unit = Vec::new();
    let mut after_item = false;
    let shared = pattern.len().min(keys.len());
    for (want, key) in pattern.iter().zip(keys) {
        if want == "*" {
            unit.push(PathStep::Item(key.clone()));
            after_item = true;
        } else if after_item && want == ITEM_VALUE {
            after_item = false;
        } else {
            unit.push(PathStep::Field(key.clone()));
            after_item = false;
        }
    }
    // The rest of a pattern the write sits above: the container of every
    // entry beneath it.
    for want in pattern.iter().skip(shared) {
        if want == "*" {
            unit.push(PathStep::Item(crate::surface::ANY_ITEM.to_owned()));
            after_item = true;
        } else if after_item && want == ITEM_VALUE {
            after_item = false;
        } else {
            unit.push(PathStep::Field(want.clone()));
            after_item = false;
        }
    }
    (unit, keys.len().saturating_sub(pattern.len()))
}

fn key_of(prop: &Prop) -> String {
    match prop {
        Prop::Map(key) => key.clone(),
        Prop::Seq(index) => index.to_string(),
    }
}

/// What one change writes: the units its operations fall under, of those the units it put an
/// entry into (what it queued in an outbox), and the record's own fields it wrote. An outbox
/// made empty, an entry settled or taken out, queues nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Written {
    pub units: Vec<UnitPath>,
    pub added: Vec<UnitPath>,
    /// The fields of the record unit the change wrote, from the root, each step as the key the
    /// change wrote under. A receiver that read the change judges these as the direct-edit verb
    /// judges a write of them; one that could not judges the record unit whole.
    pub fields: Vec<Vec<PathStep>>,
    /// Present only when the receiver saw a single new record inserted in the store.
    pub inserted: Option<InsertedRecord>,
}

/// Local evidence from the change and the receiver's own document. Never taken from a claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InsertedRecord {
    pub(crate) parent: Option<String>,
    pub(crate) kind: String,
}

/// A visible insertion alone says nothing about writes hidden by conflicts. Check every
/// operation: a single new map at the stamped key, then only objects this change made.
fn insertion(
    doc: &AutoCommit,
    before: &[automerge::ChangeHash],
    change: &Change,
) -> Option<InsertedRecord> {
    use crate::claim::{STORE_RECORD, STORE_RECORD_KIND};
    use automerge::legacy::{Key, ObjectId, OpId, OpType};
    use automerge::{ObjType, ROOT, ReadDoc, ScalarValue};

    let (tilo_actions::stamp::Label::Stamp, stamp) = crate::Stamp::read(change.message()?)? else {
        return None;
    };
    let target = stamp.context?.resource?;
    let owner = match target.id.rsplit_once('/') {
        Some((root, item)) if !root.is_empty() && !item.is_empty() => Some(root),
        None if target.kind == crate::surface::HOST_NOTICE_KIND && !target.id.is_empty() => None,
        _ => return None,
    };
    let key = format!("{STORE_RECORD}{}", target.id);
    if !doc.get_all_at(ROOT, key.as_str(), before).ok()?.is_empty()
        || doc.get_all(ROOT, key.as_str()).ok()?.len() != 1
    {
        return None;
    }

    let expanded = change.decode();
    let mut made = std::collections::HashSet::new();
    let mut parent = None;
    let mut kind = None;
    let record = OpId(expanded.start_op.get(), expanded.actor_id.clone());
    for (op, counter) in expanded.operations.iter().zip(expanded.start_op.get()..) {
        if !op.pred.is_empty() {
            return None;
        }
        match &op.obj {
            ObjectId::Root
                if made.is_empty()
                    && matches!(&op.key, Key::Map(name) if name == key.as_str())
                    && matches!(op.action, OpType::Make(ObjType::Map)) => {}
            ObjectId::Id(id) if made.contains(id) => {
                if id == &record {
                    let Key::Map(name) = &op.key else { return None };
                    if name == STORE_RECORD_KIND || name == "p" {
                        let OpType::Put(ScalarValue::Str(value)) = &op.action else {
                            return None;
                        };
                        let slot = if name == STORE_RECORD_KIND {
                            &mut kind
                        } else {
                            &mut parent
                        };
                        if slot.replace(value.to_string()).is_some() {
                            return None;
                        }
                    }
                }
            }
            _ => return None,
        }
        if matches!(op.action, OpType::Make(_)) {
            made.insert(OpId(counter, expanded.actor_id.clone()));
        }
    }
    let kind = kind?;
    if owner.is_none() && parent.is_none() && kind == target.kind {
        return Some(InsertedRecord { parent, kind });
    }
    let root = owner?;
    let parent = parent?;
    // Sibling items share a document prefix. The parent is stored explicitly.
    if kind != target.kind
        || parent == target.id
        || !(parent == root
            || parent
                .rsplit_once('/')
                .is_some_and(|(doc, id)| doc == root && !id.is_empty()))
    {
        return None;
    }
    Some(InsertedRecord {
        parent: Some(parent),
        kind,
    })
}

/// What `change` writes when applied to `before`, the record at the
/// change's dependencies (or later, as long as it holds them), mapped by `patterns`, the
/// kind's declared unit patterns. A kind that declares none has only the record unit.
///
/// # Errors
/// A change that does not apply to `before`.
pub fn written(
    before: AutoCommit,
    change: &Change,
    patterns: &[Vec<String>],
) -> Result<Written, automerge::AutomergeError> {
    let mut before = before;
    applying(&mut before, change, patterns)
}

/// Apply `change` to `doc` and return what it wrote: the diff of `doc`
/// between its heads before and after, read in place. The units are the
/// patterns the record's kind declares, never the index the record keeps or
/// the one the change brings.
fn applying(
    doc: &mut AutoCommit,
    change: &Change,
    patterns: &[Vec<String>],
) -> Result<Written, automerge::AutomergeError> {
    let before = doc.get_heads();
    doc.apply_incoming([change.clone()])?;
    let mut written = Written::default();
    let after = doc.get_heads();
    for patch in doc.diff(&before, &after) {
        use automerge::PatchAction;
        let mut keys: Vec<String> = patch.path.iter().map(|(_, prop)| key_of(prop)).collect();
        let put = matches!(&patch.action, PatchAction::PutMap { .. });
        match &patch.action {
            PatchAction::PutMap { key, .. } | PatchAction::DeleteMap { key } => {
                keys.push(key.clone());
            }
            PatchAction::Increment { prop, .. } | PatchAction::Conflict { prop } => {
                keys.push(key_of(prop));
            }
            _ => {}
        }
        let (unit, depth) = unit_of(patterns, &keys);
        if put && depth == 1 && !unit.is_empty() && !written.added.contains(&unit) {
            written.added.push(unit.clone());
        }
        if unit.is_empty() && keys.first().is_some_and(|field| field != UNIT_INDEX) {
            // The record's own unit: the field path the write falls under, which the record's
            // direct-edit verb offers an edit of or refuses, a read-only field at any depth
            // included. The steps are the keys the change wrote under.
            written.fields.push(
                keys.iter()
                    .map(|key| PathStep::Field(key.clone()))
                    .collect(),
            );
        }
        if !written.units.contains(&unit) {
            written.units.push(unit);
        }
    }
    if written.fields.iter().any(|path| matches!(path.as_slice(), [PathStep::Field(key)] if key.starts_with(crate::claim::STORE_RECORD))) {
        written.inserted = insertion(doc, &before, change);
    }
    Ok(written)
}

/// What each of `changes` writes, applied in order to `held`, the
/// receiver's own copy of the record (empty for a record it does not hold
/// yet). A change that does not apply is left out: it is refused for that
/// before its units matter. The writes are mapped by `patterns`, the kind's
/// declared unit patterns; a kind that declares none has only the record unit.
#[must_use]
pub fn units_by_change(
    held: AutoCommit,
    changes: &[Change],
    patterns: &[Vec<String>],
) -> std::collections::BTreeMap<[u8; 32], Written> {
    let mut current = held;
    let mut written = std::collections::BTreeMap::new();
    for change in changes {
        // Start the diff at the current heads so Automerge records the patches as it
        // applies this change. Otherwise every diff in the batch scans the whole record.
        current.update_diff_cursor();
        if let Ok(wrote) = applying(&mut current, change, patterns) {
            written.insert(change.hash().0, wrote);
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use automerge::transaction::Transactable;
    use automerge::{ObjType, ROOT, ReadDoc};

    tilo_test_env::scenario! {
        /// The units of a record a change writes, read from its operations.
        fn changes_write_the_units_their_operations_fall_under;

        phase a_change_writes_the_units_its_operations_fall_under;
        // A record whose kind declares its comments as units: a change to one comment writes
        // that comment's unit, a change elsewhere the record.
        {
            let declared = vec![vec!["comments".to_owned(), "*".to_owned()]];
            let mut doc = automerge::AutoCommit::new();
            let index = doc.put_object(ROOT, UNIT_INDEX, ObjType::List).unwrap();
            doc.insert(&index, 0, "comments/*").unwrap();
            let comments = doc.put_object(ROOT, "comments", ObjType::Map).unwrap();
            let entry = doc.put_object(&comments, "c1", ObjType::Map).unwrap();
            let value = doc.put_object(&entry, ITEM_VALUE, ObjType::Map).unwrap();
            doc.put(&value, "text", "first").unwrap();
            doc.put(ROOT, "body", "hello").unwrap();
            doc.commit();
            let before = doc.clone();

            doc.put(&value, "text", "edited").unwrap();
            let comment = doc.commit().unwrap();
            doc.put(ROOT, "body", "changed").unwrap();
            let body = doc.commit().unwrap();

            let after = doc.document().clone();
            let change = |hash| after.get_change_by_hash(&hash).unwrap();
            assert_eq!(
                written(before.clone(), &change(comment), &declared).unwrap().units,
                vec![vec![
                    PathStep::Field("comments".into()),
                    PathStep::Item("c1".into())
                ]]
            );
            let mut at_comment = before;
            at_comment.apply_incoming([change(comment)]).unwrap();
            assert_eq!(
                written(at_comment.clone(), &change(body), &declared).unwrap().units,
                vec![Vec::<PathStep>::new()]
            );
        }

        phase a_change_is_read_by_its_kinds_units_never_the_index_it_brings;
        // A record a receiver does not hold yet is read by the patterns its kind declares: one
        // whose first change brings an index naming another unit is still mapped by its kind,
        // and a kind that declares none has only the record unit.
        {
            let declared = vec![vec!["uploads".to_owned()]];
            let mut doc = automerge::AutoCommit::new();
            let index = doc.put_object(ROOT, UNIT_INDEX, ObjType::List).unwrap();
            doc.insert(&index, 0, "elsewhere").unwrap();
            doc.put(ROOT, "uploads", "a file").unwrap();
            let first = doc.commit().unwrap();
            let after = doc.document().clone();
            let changes = vec![after.get_change_by_hash(&first).unwrap()];
            let units = units_by_change(AutoCommit::new(), &changes, &declared);
            assert!(
                units[&first.0]
                    .units
                    .contains(&vec![PathStep::Field("uploads".into())]),
                "the kind's unit, not the index the change brings"
            );

            let plain = units_by_change(AutoCommit::new(), &changes, &[]);
            assert_eq!(
                plain[&first.0].units,
                vec![Vec::<PathStep>::new()],
                "a kind declaring no units has only the record unit"
            );
        }

        phase an_item_stored_as_its_order_key_writes_its_own_unit;
        // An item kept as its order key alone is the scalar under its id; it
        // falls under its item's unit like an entry map does.
        {
            let declared = vec![vec!["rows".to_owned(), "*".to_owned()]];
            let mut doc = automerge::AutoCommit::new();
            let index = doc.put_object(ROOT, UNIT_INDEX, ObjType::List).unwrap();
            doc.insert(&index, 0, "rows/*").unwrap();
            let rows = doc.put_object(ROOT, "rows", ObjType::Map).unwrap();
            doc.commit();
            let before = doc.clone();
            doc.put(&rows, "r1", "a0").unwrap();
            let inserted = doc.commit().unwrap();
            let change = doc.document().get_change_by_hash(&inserted).unwrap();
            assert_eq!(
                written(before, &change, &declared).unwrap().units,
                vec![vec![
                    PathStep::Field("rows".into()),
                    PathStep::Item("r1".into())
                ]]
            );
        }

        phase an_outbox_is_indexed_by_the_entries_it_holds;
        // An outbox is a collection of entries, so its unit names any entry.
        // A change settling an entry writes inside it, not a new one: what it
        // wrote is told apart from a push, and a device reading it knows the
        // index names the outbox rather than taking every change as one that
        // queues.
        {
            let declared = vec![vec!["outbox".to_owned(), "*".to_owned()]];
            let mut doc = automerge::AutoCommit::new();
            let index = doc.put_object(ROOT, UNIT_INDEX, ObjType::List).unwrap();
            doc.insert(&index, 0, "outbox/*").unwrap();
            let outbox = doc.put_object(ROOT, "outbox", ObjType::Map).unwrap();
            let entry = doc.put_object(&outbox, "m1", ObjType::Map).unwrap();
            let value = doc.put_object(&entry, ITEM_VALUE, ObjType::Map).unwrap();
            doc.put(&value, "to", "ada@example.test").unwrap();
            doc.commit();
            let before = doc.clone();
            doc.put(&value, "settled", "done").unwrap();
            let settled = doc.commit().unwrap();
            let after = doc.document().clone();
            let change = after.get_change_by_hash(&settled).unwrap();
            let units = units_by_change(before, &[change], &declared);
            let written = &units[&settled.0];
            assert_eq!(
                written.added,
                Vec::<UnitPath>::new(),
                "settling an entry queues nothing"
            );
            assert_eq!(
                written.units,
                vec![vec![
                    PathStep::Field("outbox".into()),
                    PathStep::Item("m1".into())
                ]]
            );
        }

        phase a_push_puts_an_entry_into_the_outbox;
        // Only the push queues work, even if a single batch also settles the entry and
        // edits the record, and the receiver was tracking earlier edits of its own.
        {
            let declared = vec![vec!["outbox".to_owned(), "*".to_owned()]];
            let mut doc = automerge::AutoCommit::new();
            let index = doc.put_object(ROOT, UNIT_INDEX, ObjType::List).unwrap();
            doc.insert(&index, 0, "outbox/*").unwrap();
            let outbox = doc.put_object(ROOT, "outbox", ObjType::Map).unwrap();
            doc.commit();
            doc.update_diff_cursor();
            doc.put(ROOT, "title", "Drafts").unwrap();
            let heads = doc.get_heads();
            let before = doc.clone();
            let entry = doc.put_object(&outbox, "m2", ObjType::Map).unwrap();
            doc.put(&entry, "k", "a0").unwrap();
            let value = doc.put_object(&entry, ITEM_VALUE, ObjType::Map).unwrap();
            doc.put(&value, "to", "bob@example.test").unwrap();
            let queued = doc.commit().unwrap();
            doc.put(&value, "settled", "done").unwrap();
            let settled = doc.commit().unwrap();
            doc.put(ROOT, "title", "Sent").unwrap();
            let renamed = doc.commit().unwrap();
            let writes = units_by_change(before, &doc.get_changes(&heads), &declared);
            let written = &writes[&queued.0];
            assert_eq!(
                written.added,
                vec![vec![
                    PathStep::Field("outbox".into()),
                    PathStep::Item("m2".into())
                ]],
                "the entry put into the outbox is what it queued"
            );
            assert_eq!(written.units, written.added);
            assert_eq!(writes[&settled.0].units, written.units);
            assert!(writes[&settled.0].added.is_empty());
            assert_eq!(writes[&renamed.0].units, vec![UnitPath::new()]);
            assert_eq!(writes[&renamed.0].fields, vec![vec![PathStep::Field("title".into())]]);
        }

        phase a_write_of_a_units_container_writes_the_unit_beneath_it;
        // Deleting or replacing the container an item unit's entries live in
        // takes every entry: it writes the unit those entries are.
        {
            let declared = vec![vec!["notices".to_owned(), "*".to_owned()]];
            let container = vec![
                PathStep::Field("notices".into()),
                PathStep::Item(crate::surface::ANY_ITEM.into()),
            ];
            for replace in [false, true] {
                let mut doc = automerge::AutoCommit::new();
                let index = doc.put_object(ROOT, UNIT_INDEX, ObjType::List).unwrap();
                doc.insert(&index, 0, "notices/*").unwrap();
                let notices = doc.put_object(ROOT, "notices", ObjType::Map).unwrap();
                let notice = doc.put_object(&notices, "n1", ObjType::Map).unwrap();
                doc.put(&notice, "title", "a notice").unwrap();
                doc.commit();
                let before = doc.clone();
                if replace {
                    doc.put_object(ROOT, "notices", ObjType::Map).unwrap();
                } else {
                    doc.delete(ROOT, "notices").unwrap();
                }
                let change = doc.commit().unwrap();
                let after = doc.document().clone();
                let change = after.get_change_by_hash(&change).unwrap();
                assert_eq!(
                    written(before.clone(), &change, &declared).unwrap().units,
                    vec![container.clone()],
                    "the write at the container's own key writes every notice"
                );
            }
            // A unit inside an entry is not what a write at the container's
            // key writes: it clears every entry, not one entry's own unit.
            let declared = vec![
                vec!["notices".to_owned(), "*".to_owned()],
                vec![
                    "notices".to_owned(),
                    "*".to_owned(),
                    ITEM_VALUE.to_owned(),
                    "chosen".to_owned(),
                ],
            ];
            let mut doc = automerge::AutoCommit::new();
            let index = doc.put_object(ROOT, UNIT_INDEX, ObjType::List).unwrap();
            doc.insert(&index, 0, "notices/*").unwrap();
            doc.insert(&index, 1, "notices/*/v/chosen").unwrap();
            let notices = doc.put_object(ROOT, "notices", ObjType::Map).unwrap();
            let notice = doc.put_object(&notices, "n1", ObjType::Map).unwrap();
            let value = doc.put_object(&notice, ITEM_VALUE, ObjType::Map).unwrap();
            doc.put(&value, "chosen", "archive").unwrap();
            doc.commit();
            let before = doc.clone();
            doc.delete(ROOT, "notices").unwrap();
            let change = doc.commit().unwrap();
            let after = doc.document().clone();
            let change = after.get_change_by_hash(&change).unwrap();
            assert_eq!(
                written(before, &change, &declared).unwrap().units,
                vec![container],
                "the container is the unit the write clears"
            );
        }

        phase declared_patterns_judge_a_change_that_brings_its_own_index;
        // A record whose kind declares its units is judged by them, not by the index a change
        // brings: a record that kept none cannot gain a forged one that hides what the change
        // wrote, and a rewrite of the index cannot retarget the judge.
        {
            let notice_unit = vec![
                PathStep::Field("notices".into()),
                PathStep::Item("n1".into()),
            ];
            let declared = vec![vec!["notices".to_owned(), crate::surface::ANY_ITEM.to_owned()]];
            let mut doc = automerge::AutoCommit::new();
            doc.put(ROOT, "body", "hello").unwrap();
            doc.commit();
            let before = doc.clone();
            let index = doc.put_object(ROOT, UNIT_INDEX, ObjType::List).unwrap();
            doc.insert(&index, 0, "elsewhere/*").unwrap();
            let kept = doc.put_object(ROOT, "notices", ObjType::Map).unwrap();
            let notice = doc.put_object(&kept, "n1", ObjType::Map).unwrap();
            doc.put(&notice, "title", "a notice").unwrap();
            let hash = doc.commit().unwrap();
            let change = doc.document().get_change_by_hash(&hash).unwrap();
            assert!(
                written(before.clone(), &change, &declared)
                    .unwrap()
                    .units
                    .contains(&notice_unit),
                "the notices are written, though the change brings an index that names none"
            );
            let units = units_by_change(before, std::slice::from_ref(&change), &declared);
            assert!(
                units[&hash.0].units.contains(&notice_unit),
                "the receiver judges the write by the kind's units"
            );
        }
    }
}
