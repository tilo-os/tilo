//! Taking back a change to text: exactly the characters it inserted go, and
//! exactly the ones it deleted come back, wherever they are now, so
//! somebody else typing in the same text keeps their words.
//!
//! The revert's patches name characters by identity
//! ([`write_selected_patches`](crate::history::write_selected_patches) replays
//! them through cursors), so the text around them may have changed in any
//! way. Only one thing makes a text's part of a change somebody else's too:
//! they rewrote it since. Then their text is the newer value, and the revert
//! leaves it in place, as it leaves a field somebody set since. Somebody
//! rewrote the change's text when, in a change made after it (with it in
//! its history; a concurrent change never saw it):
//!
//! - they deleted a character it inserted;
//! - they typed onto what it inserted, inside it or right beside it on the
//!   same line (`Trip` → `Trip to Rome`): a title being set again, or a
//!   sentence being rewritten;
//! - they typed, in the same way, right where it deleted (a title cleared
//!   and typed again).
//!
//! What they typed anywhere else, or on a line of its own beside the
//! change's text, is their own text, and taking the change back leaves it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use automerge::{AutoCommit, ChangeHash, ObjId, ObjType, Patch, PatchAction, ReadDoc};

use crate::history::sequence_replay::text_elements;

/// A character's identity: its cursor, encoded.
type Key = ObjId;

/// What changes after a run did in one text object, by whom (actor hex).
#[derive(Debug, Default)]
pub(super) struct LaterText {
    inserted: HashMap<Key, String>,
    deleted: HashMap<Key, String>,
}

fn is_text(doc: &AutoCommit, obj: &ObjId) -> bool {
    matches!(doc.object_type(obj), Ok(ObjType::Text))
}

/// How many index units `text` spans in `doc`'s text encoding.
fn units(doc: &AutoCommit, text: &str) -> usize {
    match doc.text_encoding() {
        automerge::TextEncoding::Utf8CodeUnit => text.len(),
        automerge::TextEncoding::Utf16CodeUnit => text.encode_utf16().count(),
        automerge::TextEncoding::UnicodeCodePoint | automerge::TextEncoding::GraphemeCluster => {
            text.chars().count()
        }
    }
}

fn key_at(doc: &AutoCommit, obj: &ObjId, unit: usize, at: Option<&[ChangeHash]>) -> Option<Key> {
    let got = at.map_or_else(|| doc.get(obj, unit), |h| doc.get_at(obj, unit, h));
    got.ok().flatten().map(|(_, id)| id)
}
fn keys_in_ranges(
    doc: &AutoCommit,
    obj: &ObjId,
    ranges: &[Range<usize>],
    at: Option<&[ChangeHash]>,
) -> Vec<Key> {
    let total: usize = ranges.iter().map(|r| r.end.saturating_sub(r.start)).sum();
    if total == 0 {
        return Vec::new();
    }
    if total == 1 {
        return ranges
            .iter()
            .find_map(|r| (r.start < r.end).then_some(r.start))
            .and_then(|u| key_at(doc, obj, u, at))
            .into_iter()
            .collect();
    }
    let elems = text_elements(doc, obj, at);
    let mut out = Vec::with_capacity(total.min(elems.len()));
    for r in ranges.iter().filter(|r| r.start < r.end) {
        let idx = elems.partition_point(|e| e.2 <= r.start);
        for (k, s, _) in elems.get(idx..).unwrap_or(&[]) {
            if *s >= r.end {
                break;
            }
            out.push(k.clone());
        }
    }
    out
}
type SpliceRangePair = (Vec<Range<usize>>, Vec<Range<usize>>);

#[derive(Default)]
struct SpliceAcc {
    ins: usize,
    del: usize,
    ins_r: Vec<Range<usize>>,
    del_r: Vec<Range<usize>>,
}

fn splice_ranges<'p>(
    doc: &AutoCommit,
    patches: impl IntoIterator<Item = &'p Patch>,
) -> HashMap<ObjId, SpliceRangePair> {
    let mut map: HashMap<ObjId, SpliceAcc> = HashMap::new();
    for patch in patches {
        if !is_text(doc, &patch.obj) {
            continue;
        }
        let acc = map.entry(patch.obj.clone()).or_default();
        match &patch.action {
            PatchAction::SpliceText { index, value, .. } => {
                let w = units(doc, &value.make_string());
                acc.ins_r.push(*index..index.saturating_add(w));
                acc.ins = acc.ins.saturating_add(w);
            }
            PatchAction::DeleteSeq { index, length } => {
                let from = index.saturating_add(acc.del).saturating_sub(acc.ins);
                acc.del_r.push(from..from.saturating_add(*length));
                acc.del = acc.del.saturating_add(*length);
            }
            _ => {}
        }
    }
    map.into_iter()
        .map(|(k, acc)| (k, (acc.ins_r, acc.del_r)))
        .collect()
}

/// Note what one later change (`lo` to `hi`, its `patches`) by `actor` did
/// in each text object.
pub(super) fn record_later(
    doc: &AutoCommit,
    patches: &[Patch],
    (lo, hi): (&[ChangeHash], &[ChangeHash]),
    actor: &str,
    out: &mut HashMap<ObjId, LaterText>,
) {
    for (obj, (ins_ranges, del_ranges)) in splice_ranges(doc, patches) {
        let later = out.entry(obj.clone()).or_default();
        for key in keys_in_ranges(doc, &obj, &ins_ranges, Some(hi)) {
            later
                .inserted
                .entry(key)
                .or_insert_with(|| actor.to_owned());
        }
        for key in keys_in_ranges(doc, &obj, &del_ranges, Some(lo)) {
            later.deleted.entry(key).or_insert_with(|| actor.to_owned());
        }
    }
}

/// What the run did in one text object: the characters it inserted, and
/// where it deleted, by the nearest character before the place that it did
/// not insert itself (`None`: the start).
#[derive(Default)]
struct Own {
    inserted: HashSet<Key>,
    deleted_after: HashSet<Option<Key>>,
}

/// The text objects whose part of the run (`forward`, the diff from
/// `before` to `after`) somebody else rewrote since, each with who did.
pub(super) fn rewritten(
    doc: &AutoCommit,
    forward: &[Patch],
    (_before, after): (&[ChangeHash], &[ChangeHash]),
    later: &HashMap<ObjId, LaterText>,
) -> HashMap<ObjId, String> {
    let mut own: HashMap<ObjId, Own> = HashMap::new();
    let forward: Vec<&Patch> = forward
        .iter()
        .filter(|patch| later.contains_key(&patch.obj))
        .collect();
    let mut deletions: HashMap<ObjId, Vec<usize>> = HashMap::new();
    for patch in &forward {
        if is_text(doc, &patch.obj)
            && let PatchAction::DeleteSeq { index, .. } = &patch.action
        {
            deletions.entry(patch.obj.clone()).or_default().push(*index);
        }
    }
    for (obj, (ins_ranges, _)) in splice_ranges(doc, forward) {
        own.entry(obj.clone())
            .or_default()
            .inserted
            .extend(keys_in_ranges(doc, &obj, &ins_ranges, Some(after)));
    }
    for (obj, indices) in deletions {
        let entry = own.entry(obj.clone()).or_default();
        let elems = text_elements(doc, &obj, Some(after));
        for index in indices {
            let pos = elems.partition_point(|e| e.2 <= index);
            let anchor = elems
                .get(..pos)
                .unwrap_or(&[])
                .iter()
                .rev()
                .find(|(k, _, _)| !entry.inserted.contains(k))
                .map(|(k, _, _)| k.clone());
            entry.deleted_after.insert(anchor);
        }
    }
    own.into_iter()
        .filter_map(|(obj, own)| {
            let later = later.get(&obj)?;
            rewriter(doc, &obj, &own, later).map(|actor| (obj, actor))
        })
        .collect()
}

/// Who rewrote the run's part (`own`) of the text `obj` since, if anybody.
fn rewriter(doc: &AutoCommit, obj: &ObjId, own: &Own, later: &LaterText) -> Option<String> {
    if let Some(actor) = own.inserted.iter().find_map(|key| later.deleted.get(key)) {
        return Some(actor.clone());
    }
    let elems = text_elements(doc, obj, None);
    let mut spans: Vec<(usize, usize, &String)> = Vec::new();
    for (k, s, e) in &elems {
        if let Some(actor) = later.inserted.get(k) {
            match spans.last_mut() {
                Some((_, end, _)) if *end >= *s => *end = (*e).max(*end),
                _ => spans.push((*s, *e, actor)),
            }
        }
    }
    if spans.is_empty() {
        return None;
    }
    let live: Vec<char> = doc
        .text(obj)
        .ok()?
        .chars()
        .flat_map(|c| std::iter::repeat_n(c, units(doc, c.encode_utf8(&mut [0; 4]))))
        .collect();
    let one_line = |left: Option<usize>, right: Option<usize>| {
        let breaks = |unit: Option<usize>| {
            unit.and_then(|unit| live.get(unit))
                .is_some_and(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
        };
        !breaks(left) && !breaks(right)
    };
    let elem_at = |unit: usize| {
        elems
            .get(elems.partition_point(|e| e.2 <= unit))
            .filter(|e| e.1 <= unit && unit < e.2)
    };
    let mine = |unit: usize| elem_at(unit).is_some_and(|(k, _, _)| own.inserted.contains(k));
    spans.into_iter().find_map(|(start, end, actor)| {
        let left = start.checked_sub(1);
        let right = (end < live.len()).then_some(end);
        let last = end.checked_sub(1);
        let onto = (left.is_some_and(mine) && one_line(left, Some(start)))
            || (right.is_some_and(mine) && one_line(last, right));
        let left_key = match left {
            Some(unit) => elem_at(unit).map(|(k, _, _)| Some(k.clone())),
            None => Some(None),
        };
        let where_deleted = left_key.is_some_and(|left_key| {
            own.deleted_after.contains(&left_key) && one_line(left, Some(start))
        });
        (onto || where_deleted).then(|| actor.clone())
    })
}
