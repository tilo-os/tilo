//! Bring a document to the state an ingested file describes by diffing and splicing
//! it, instead of replacing it. Writing a freshly parsed document over the stored
//! one puts a new object under every key: a peer's concurrent edit lands in an
//! object nothing reaches, block ids restart, and every save re-adds the whole
//! document to the history. This module writes the save as edits instead — a block
//! in both keeps its id, its text object and its marks, a changed paragraph is one
//! splice — and checks what was written against the ingested state before the
//! caller publishes it.

use crate::document::{DocError, MarkSpan, MarkValue};
use crate::model::{DocMut, Region};
use crate::schema::{ATTR_BLOB_BYTES, ATTR_BLOB_H, ATTR_BLOB_MIME, ATTR_BLOB_W, MARK_AUTHOR};
use crate::snapshot::{AttrVal, BlockView, DocSnapshot};
use automerge::transaction::Transactable;
use automerge::{AutoCommit, ScalarValue};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use tilo_resource::diff::{RunOp, text_runs};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReconcileStats {
    pub blocks_changed: usize,
    pub blocks_inserted: usize,
    pub blocks_removed: usize,
    pub blocks_unchanged: usize,
}

impl ReconcileStats {
    /// Whether the save left the document exactly as it was: nothing a peer could have seen
    /// changed, so there is nothing to publish.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blocks_changed == 0 && self.blocks_inserted == 0 && self.blocks_removed == 0
    }
}

/// Reconcile the document's root in `doc` into the state `source` describes. The caller commits and
/// publishes; nothing here reads the clock or an author, so a replica that writes nothing adds
/// nothing to the history.
///
/// # Errors
///
/// [`DocError::Invalid`] when the written state does not read back as `source`, an id-exhaustion
/// error when an id has to be minted, [`DocError::Automerge`] when a write fails. Either way the
/// open transaction holds partial work the caller must roll back.
pub fn reconcile_document(
    doc: &mut AutoCommit,
    source: &DocSnapshot,
) -> Result<Option<ReconcileStats>, DocError> {
    reconcile_under(doc, &automerge::ROOT, source)
}

/// [`reconcile_document`] for a document stored under `root` rather than at the automerge root —
/// the field of a larger record.
pub fn reconcile_under(
    doc: &mut AutoCommit,
    root: &automerge::ObjId,
    source: &DocSnapshot,
) -> Result<Option<ReconcileStats>, DocError> {
    let Ok(c) = crate::model::open(doc, root) else {
        return Ok(None);
    };
    let ids = &mut crate::model::try_seeded_id_gen(doc, &c)?;
    let stats = reconcile_into(&mut DocMut { doc, c: &c, ids }, source)?;
    if doc.pending_ops() == 0 {
        return Ok(Some(stats));
    }
    Ok(Some(stats))
}

/// Bring only the body of the rich text under `root` to read as `blocks`, as the fewest edits: a
/// paragraph that reads the same stays, a changed one is spliced and re-marked in place (keeping
/// its id and text object), the rest are inserted or removed. Styles, notes and page settings are
/// left alone, which is how a value assigned to a rich-text field merges with a concurrent edit of
/// it.
pub fn reconcile_body_under(
    doc: &mut AutoCommit,
    root: &automerge::ObjId,
    blocks: &[BlockView],
) -> Result<ReconcileStats, DocError> {
    let c = crate::model::open(doc, root)?;
    let ids = &mut crate::model::try_seeded_id_gen(doc, &c)?;
    Ok(reconcile_body(&mut DocMut { doc, c: &c, ids }, blocks))
}

/// [`reconcile_body_under`] through an editing view whose ids the caller mints (an action's
/// deterministic ids, so a replay writes the same blocks).
pub fn reconcile_body(d: &mut DocMut<'_>, blocks: &[BlockView]) -> ReconcileStats {
    let live = crate::model::materialize_region(d.doc, d.c, Region::Body);
    reconcile_body_from(d, &live, &blocks.iter().collect::<Vec<_>>())
}

pub fn reconcile_body_from(
    d: &mut DocMut<'_>,
    live: &[BlockView],
    wanted: &[&BlockView],
) -> ReconcileStats {
    let mut w = Writer {
        d,
        stats: ReconcileStats::default(),
    };
    w.blocks_from(&Place::Region(Region::Body), live, wanted);
    w.stats
}

/// Reconcile every region, note, style, property and page setting of the document `d` drives into
/// the state `source` describes. Notes are reconciled by position: the third footnote of a file is
/// the third footnote of the document, whatever ids either gave them. A note's id is the document's
/// name for it and what `note-ref` marks point at, so it never comes from the file.
pub fn reconcile_into(
    d: &mut DocMut<'_>,
    source: &DocSnapshot,
) -> Result<ReconcileStats, DocError> {
    let mut w = Writer {
        d,
        stats: ReconcileStats::default(),
    };
    w.notes(source);
    w.blocks(&Place::Region(Region::Body), &source.blocks);
    w.blocks(&Place::Region(Region::Header), &source.header);
    w.blocks(&Place::Region(Region::Footer), &source.footer);
    let stats = w.stats;
    let d = w.d;
    styles(d, &source.styles);
    for (name, value) in &source.properties {
        if crate::model::doc_prop(d.doc, d.c, name).as_deref() != Some(value.as_str()) {
            d.set_doc_prop(name, value);
        }
    }
    let (columns, gap) = crate::model::columns(d.doc, d.c);
    if columns != source.columns || gap != source.column_gap.map(f64::from) {
        d.set_columns(source.columns, source.column_gap.map(f64::from));
    }
    if crate::model::language(d.doc, d.c) != source.language {
        d.set_language(source.language.as_deref().unwrap_or_default());
    }
    Ok(stats)
}

/// Whether `doc`'s root reads as `source` does: every block by position, kind, text, marks and
/// attributes, and the settings beside them. Ids are not compared — they belong to the document,
/// not to the state it is in.
#[must_use]
pub fn reads_as(doc: &AutoCommit, root: &automerge::ObjId, source: &DocSnapshot) -> bool {
    let Ok(c) = crate::model::open(doc, root) else {
        return false;
    };
    let written = crate::model::DocRef { doc, c: &c }.materialize();
    same_state(&written, source)
}

/// Bring the named styles of the rich text under `root` to read as `wanted`, leaving its body,
/// notes and page settings alone: a style whose look changed is written, a new one added and one
/// `wanted` lacks removed. How a value carrying a document's style table is written back to it.
///
/// # Errors
/// When `root` holds no rich text.
pub fn reconcile_styles_under(
    doc: &mut AutoCommit,
    root: &automerge::ObjId,
    wanted: &BTreeMap<String, BTreeMap<String, AttrVal>>,
) -> Result<(), DocError> {
    let c = crate::model::open(doc, root)?;
    let ids = &mut crate::model::try_seeded_id_gen(doc, &c)?;
    styles(&mut DocMut { doc, c: &c, ids }, wanted);
    Ok(())
}

/// Write every named style the file has and drop the ones it does not.
fn styles(d: &mut DocMut<'_>, wanted: &BTreeMap<String, BTreeMap<String, AttrVal>>) {
    let have = crate::model::all_styles(d.doc, d.c);
    for (id, props) in wanted {
        if have.get(id) != Some(props) {
            d.set_style(id, props);
        }
    }
    for id in have.keys() {
        if !wanted.contains_key(id) {
            d.remove_style(id);
        }
    }
}

/// Whether two documents read the same: the same block sequences in every region and note, and the
/// same settings beside them.
fn same_state(written: &DocSnapshot, source: &DocSnapshot) -> bool {
    same_blocks(&written.blocks, &source.blocks)
        && same_blocks(&written.header, &source.header)
        && same_blocks(&written.footer, &source.footer)
        && written.styles == source.styles
        && written.properties == source.properties
        && written.columns == source.columns
        && written.column_gap == source.column_gap
        && written.language == source.language
        && written.notes.len() == source.notes.len()
        && written
            .notes
            .iter()
            .zip(&source.notes)
            .all(|(a, b)| a.kind == b.kind && same_blocks(&a.blocks, &b.blocks))
}

fn same_blocks(written: &[BlockView], source: &[BlockView]) -> bool {
    written.len() == source.len() && written.iter().zip(source).all(|(a, b)| same_block(a, b))
}

fn same_block(have: &BlockView, wanted: &BlockView) -> bool {
    have.kind == wanted.kind
        && have.text == wanted.text
        && have
            .attrs
            .iter()
            .filter(|(k, _)| !HIDDEN_ATTRS.contains(&k.as_str()))
            .eq(wanted
                .attrs
                .iter()
                .filter(|(k, _)| !HIDDEN_ATTRS.contains(&k.as_str())))
        && same_marks(&have.marks, &wanted.marks)
        && same_blocks(&have.children, &wanted.children)
}

const HIDDEN_ATTRS: [&str; 4] = [ATTR_BLOB_BYTES, ATTR_BLOB_W, ATTR_BLOB_H, ATTR_BLOB_MIME];
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ValKey<'a> {
    Bool(bool),
    Int(i64),
    Str(&'a str),
    Float(u64),
}
type MarkKey<'a> = (usize, usize, &'a str, ValKey<'a>);
fn shown_marks(spans: &[MarkSpan]) -> Vec<MarkKey<'_>> {
    let mut out: Vec<_> = spans
        .iter()
        .filter(|s| s.name != MARK_AUTHOR && s.start < s.end)
        .map(|s| {
            let v = match &s.value {
                MarkValue::Bool(b) => ValKey::Bool(*b),
                MarkValue::Int(n) => ValKey::Int(*n),
                MarkValue::Str(t) => ValKey::Str(t.as_str()),
            };
            (s.start, s.end, s.name.as_str(), v)
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The spans a document shows, in a comparable form. Authorship is left out: who typed a run is a
/// fact about this document's people, and no file carries one.
fn same_marks(written: &[MarkSpan], source: &[MarkSpan]) -> bool {
    (written.is_empty() && source.is_empty()) || shown_marks(written) == shown_marks(source)
}

/// The attributes a state carries, without the content descriptors the document projects onto image
/// blocks: the blobs map owns those.
fn visible_attrs(attrs: &BTreeMap<String, AttrVal>) -> BTreeMap<String, AttrVal> {
    attrs
        .iter()
        .filter(|(key, _)| !HIDDEN_ATTRS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

#[derive(PartialEq, Eq, Hash)]
struct BlockKey<'a>(
    &'a str,
    &'a str,
    Vec<(&'a str, ValKey<'a>)>,
    Vec<MarkKey<'a>>,
    Vec<Self>,
);
fn block_key(block: &BlockView) -> Option<BlockKey<'_>> {
    let attrs = block
        .attrs
        .iter()
        .filter(|(k, _)| !HIDDEN_ATTRS.contains(&k.as_str()))
        .map(|(k, v)| {
            let vk = match v {
                AttrVal::Int(n) => ValKey::Int(*n),
                AttrVal::Bool(b) => ValKey::Bool(*b),
                AttrVal::Str(s) => ValKey::Str(s.as_str()),
                AttrVal::Float(f) if f.is_nan() => return None,
                AttrVal::Float(f) => ValKey::Float(if *f == 0.0 { 0 } else { f.to_bits() }),
            };
            Some((k.as_str(), vk))
        })
        .collect::<Option<Vec<_>>>()?;
    let children = block
        .children
        .iter()
        .map(block_key)
        .collect::<Option<Vec<_>>>()?;
    Some(BlockKey(
        &block.kind,
        &block.text,
        attrs,
        shown_marks(&block.marks),
        children,
    ))
}

fn span_value(value: &MarkValue) -> (u8, i64, String) {
    match value {
        MarkValue::Bool(b) => (0, i64::from(*b), String::new()),
        MarkValue::Int(n) => (1, *n, String::new()),
        MarkValue::Str(s) => (2, 0, s.clone()),
    }
}

fn scalar_of(value: &MarkValue) -> ScalarValue {
    match value {
        MarkValue::Bool(b) => ScalarValue::Boolean(*b),
        MarkValue::Int(n) => ScalarValue::Int(*n),
        MarkValue::Str(s) => ScalarValue::Str(s.as_str().into()),
    }
}

fn attr_value(value: &AttrVal) -> ScalarValue {
    match value {
        AttrVal::Int(n) => ScalarValue::Int(*n),
        AttrVal::Bool(b) => ScalarValue::Boolean(*b),
        AttrVal::Str(s) => ScalarValue::Str(s.as_str().into()),
        AttrVal::Float(f) => ScalarValue::F64(*f),
    }
}

/// The blocks a document holds aligned against the ones a file shows, as `(document index, file
/// index)` pairs of blocks that are the same block. A save carries no ids (parsing mints fresh
/// ones), so matching by id would rewrite everything. Two blocks pair when they are equal, in order
/// — the anchors an edit leaves alone — and everything between two anchors is the edit. Blocks both
/// start and end with pair first, by position, so the paragraph an edit typed into pairs with the
/// one it was and is spliced in place; searched for alone, an empty paragraph would pair with a
/// later empty one and every block between them would be rewritten.
fn anchors<'a>(live: &'a [BlockView], want: &[&'a BlockView]) -> Vec<(usize, usize)> {
    let start = live
        .iter()
        .zip(want)
        .take_while(|(have, view)| same_block(have, view))
        .count();
    let end = live
        .get(start..)
        .unwrap_or_default()
        .iter()
        .rev()
        .zip(want.get(start..).unwrap_or_default().iter().rev())
        .take_while(|(have, view)| same_block(have, view))
        .count();
    let (live_end, want_end) = (
        live.len().saturating_sub(end),
        want.len().saturating_sub(end),
    );
    let mut pairs: Vec<(usize, usize)> = (0..start).map(|at| (at, at)).collect();
    let mut want_pos: HashMap<BlockKey<'a>, VecDeque<usize>> =
        HashMap::with_capacity(want_end.saturating_sub(start));
    for (offset, &view) in want
        .get(start..want_end)
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        if let Some(key) = block_key(view) {
            want_pos
                .entry(key)
                .or_default()
                .push_back(start.saturating_add(offset));
        }
    }
    let mut from = start;
    for live_index in start..live_end {
        let Some(positions) = live
            .get(live_index)
            .and_then(block_key)
            .and_then(|k| want_pos.get_mut(&k))
        else {
            continue;
        };
        while positions.front().is_some_and(|&pos| pos < from) {
            positions.pop_front();
        }
        if let Some(want_index) = positions.pop_front() {
            pairs.push((live_index, want_index));
            from = want_index.saturating_add(1);
        }
    }
    pairs.extend((0..end).map(|at| (live_end.saturating_add(at), want_end.saturating_add(at))));
    pairs
}

fn previous(live: &[BlockView], at: usize) -> Option<&str> {
    live.get(at.checked_sub(1)?).map(|view| view.id.as_str())
}

/// Where a block sequence lives: a page region, or one note's body. Reconciling either needs the
/// same diff, but a note is reached through the note rather than a region.
#[derive(Clone, PartialEq, Eq)]
enum Place {
    Region(Region),
    Note(String),
}

impl Place {
    fn blocks(&self, d: &DocMut<'_>) -> Vec<BlockView> {
        match self {
            Self::Region(region) => crate::model::materialize_region(d.doc, d.c, *region),
            Self::Note(id) => crate::model::materialize_note_blocks(d.doc, d.c, id),
        }
    }

    fn insert(
        &self,
        d: &mut DocMut<'_>,
        after: Option<&str>,
        next: Option<&str>,
        kind: &str,
    ) -> Option<String> {
        match self {
            Self::Region(region) => Some(match (after, next) {
                (Some(prev), Some(next)) => {
                    d.insert_block_before_in(*region, prev, Some(next), kind)
                }
                (after, _) => d.insert_block_in(*region, after, kind),
            }),
            Self::Note(id) => d.insert_note_block(id, after, kind),
        }
    }

    fn remove(&self, d: &mut DocMut<'_>, id: &str) {
        match self {
            Self::Region(region) => d.remove_block_in(*region, id),
            Self::Note(note) => d.remove_note_block(note, id),
        }
    }

    fn set_kind(&self, d: &mut DocMut<'_>, id: &str, kind: &str) {
        match self {
            Self::Region(region) => d.set_kind_in(*region, id, kind),
            Self::Note(note) => d.set_note_kind(note, id, kind),
        }
    }

    fn splice(&self, d: &mut DocMut<'_>, id: &str, idx: usize, del: isize, ins: &str) {
        match self {
            Self::Region(region) => d.splice_text_in(*region, id, idx, del, ins),
            Self::Note(note) => d.splice_note_text(note, id, idx, del, ins),
        }
    }

    fn set_attr(&self, d: &mut DocMut<'_>, id: &str, key: &str, value: ScalarValue) {
        match self {
            Self::Region(region) => d.set_attr_in(*region, id, key, value),
            Self::Note(note) => d.set_note_attr(note, id, key, value),
        }
    }

    fn remove_attr(&self, d: &mut DocMut<'_>, id: &str, key: &str) {
        match self {
            Self::Region(region) => d.remove_attr_in(*region, id, key),
            Self::Note(note) => d.remove_note_attr(note, id, key),
        }
    }

    fn add_mark(
        &self,
        d: &mut DocMut<'_>,
        id: &str,
        start: usize,
        end: usize,
        name: &str,
        value: ScalarValue,
    ) {
        match self {
            Self::Region(region) => d.add_mark_in(*region, id, start, end, name, value),
            Self::Note(note) => d.add_note_mark(note, id, start, end, name, value),
        }
    }

    fn remove_mark(&self, d: &mut DocMut<'_>, id: &str, start: usize, end: usize, name: &str) {
        match self {
            Self::Region(region) => d.remove_mark_in(*region, id, start, end, name),
            Self::Note(note) => d.remove_note_mark(note, id, start, end, name),
        }
    }
}

/// What a mark reads as on both sides: its range, its name and its value, which is all a write
/// compares.
fn span_key(span: &MarkSpan) -> (usize, usize, String, (u8, i64, String)) {
    (
        span.start,
        span.end,
        span.name.clone(),
        span_value(&span.value),
    )
}

struct Writer<'a, 'b> {
    d: &'a mut DocMut<'b>,
    stats: ReconcileStats,
}

impl Writer<'_, '_> {
    /// Write one block sequence. Blocks the document and the file hold unchanged keep their ids;
    /// what differs between two of them is an edit of that gap, not a rewrite. A file says nothing
    /// about ids, so none are paired here (see [`anchors`]).
    fn blocks(&mut self, place: &Place, wanted: &[BlockView]) {
        let live = place.blocks(self.d);
        self.blocks_from(place, &live, &wanted.iter().collect::<Vec<_>>());
    }

    fn blocks_from(&mut self, place: &Place, live: &[BlockView], want: &[&BlockView]) {
        let anchors = anchors(live, want);
        let (mut live_at, mut want_at) = (0usize, 0usize);
        for &(live_index, want_index) in &anchors {
            let gap = (live_at..live_index).collect::<Vec<_>>();
            let added = (want_at..want_index).collect::<Vec<_>>();
            self.gap(
                place,
                (live, want),
                (&gap, &added),
                (previous(live, live_index), Some(live_index)),
            );
            let Some(have) = live.get(live_index) else {
                continue;
            };
            if let Some(view) = want.get(want_index) {
                self.block(place, have, view);
            }
            live_at = live_index.saturating_add(1);
            want_at = want_index.saturating_add(1);
        }
        let gap = (live_at..live.len()).collect::<Vec<_>>();
        let added = (want_at..want.len()).collect::<Vec<_>>();
        self.gap(
            place,
            (live, want),
            (&gap, &added),
            (live.last().map(|view| view.id.as_str()), None),
        );
    }

    /// Write what sits between two anchoring blocks: the document's blocks the file does not have
    /// are removed, the file's are inserted, and a removal beside an insertion is one block edited
    /// in place, keeping its id and text object.
    fn gap(
        &mut self,
        place: &Place,
        blocks: (&[BlockView], &[&BlockView]),
        removed_and_added: (&[usize], &[usize]),
        around: (Option<&str>, Option<usize>),
    ) {
        let (live, want) = blocks;
        let (removed, added) = removed_and_added;
        let paired = removed.len().min(added.len());
        for (have, view) in removed.iter().zip(added) {
            let (Some(have), Some(view)) = (live.get(*have), want.get(*view)) else {
                continue;
            };
            self.block(place, have, view);
        }
        for index in removed.get(paired..).unwrap_or(&[]) {
            if let Some(have) = live.get(*index) {
                place.remove(self.d, &have.id);
                self.stats.blocks_removed = self.stats.blocks_removed.saturating_add(1);
            }
        }
        // An inserted block starts empty, so its text is one splice of the whole run and its
        // attributes one write each; reading it back would walk the sequence it was just added to.
        let next = around
            .1
            .and_then(|index| live.get(index))
            .map(|view| view.id.clone());
        let mut at: Option<String> = around.0.map(str::to_string);
        for index in added.get(paired..).unwrap_or(&[]) {
            let Some(view) = want.get(*index) else {
                continue;
            };
            let Some(id) = place.insert(self.d, at.as_deref(), next.as_deref(), &view.kind) else {
                continue;
            };
            self.stats.blocks_inserted = self.stats.blocks_inserted.saturating_add(1);
            self.write(place, &id, view);
            at = Some(id);
        }
    }

    /// Reconcile the live block that reads as `current` onto the one the file describes. A block
    /// that already reads like the file costs one comparison and writes nothing.
    fn block(&mut self, place: &Place, current: &BlockView, view: &BlockView) {
        if same_block(current, view) {
            self.stats.blocks_unchanged = self.stats.blocks_unchanged.saturating_add(1);
            return;
        }
        self.fill(place, current, view);
        self.stats.blocks_changed = self.stats.blocks_changed.saturating_add(1);
    }

    /// Write `view`'s content onto an empty block, reading nothing back.
    fn write(&mut self, place: &Place, id: &str, view: &BlockView) {
        if !view.text.is_empty() {
            place.splice(self.d, id, 0, 0, &view.text);
        }
        for (key, value) in &visible_attrs(&view.attrs) {
            place.set_attr(self.d, id, key, attr_value(value));
        }
        for span in &view.marks {
            if span.name == MARK_AUTHOR || span.start >= span.end {
                continue;
            }
            place.add_mark(
                self.d,
                id,
                span.start,
                span.end,
                &span.name,
                scalar_of(&span.value),
            );
        }
        debug_assert!(view.children.is_empty(), "a codec import nests no blocks");
    }

    fn fill(&mut self, place: &Place, current: &BlockView, view: &BlockView) {
        let id = current.id.as_str();
        if current.kind != view.kind {
            place.set_kind(self.d, id, &view.kind);
        }
        // The marks it no longer carries go while their spans still stand where they read: a
        // mark is unmarked by its range, and a splice moves every mark after it.
        self.marks_removed(place, id, &current.marks, &view.marks);
        self.text(place, id, &current.text, &view.text);
        self.attrs(place, id, &current.attrs, &view.attrs);
        self.marks_added(place, id, &current.marks, &view.marks);
        // A codec import produces no nesting today — a table cell is a flat block carrying
        // `row`/`col` — so children are compared, never written.
        debug_assert!(view.children.is_empty(), "a codec import nests no blocks");
    }

    /// Splice the block's text from what it holds to what the file says: one operation per run that
    /// differs, so a peer's concurrent edit beside it stays.
    fn text(&mut self, place: &Place, id: &str, have: &str, wanted: &str) {
        if have == wanted {
            return;
        }
        let mut index = 0usize;
        for run in text_runs(have, wanted) {
            let chars = run.text.chars().count();
            match run.op {
                RunOp::Equal => index = index.saturating_add(chars),
                RunOp::Delete => {
                    let removed = isize::try_from(chars).unwrap_or(isize::MAX);
                    place.splice(self.d, id, index, removed, "");
                }
                RunOp::Insert => {
                    place.splice(self.d, id, index, 0, &run.text);
                    index = index.saturating_add(chars);
                }
            }
        }
    }

    /// Set the attributes the file has and drop the ones it does not: an absent attribute is its
    /// default, so a removed one is deleted rather than left as a stale value.
    fn attrs(
        &mut self,
        place: &Place,
        id: &str,
        have: &BTreeMap<String, AttrVal>,
        wanted: &BTreeMap<String, AttrVal>,
    ) {
        let have = visible_attrs(have);
        let wanted = visible_attrs(wanted);
        for (key, value) in &wanted {
            if have.get(key) != Some(value) {
                place.set_attr(self.d, id, key, attr_value(value));
            }
        }
        for key in have.keys() {
            if !wanted.contains_key(key) {
                place.remove_attr(self.d, id, key);
            }
        }
    }

    /// Take off every span the file no longer marks, read where the spans stand before the text
    /// is spliced. An author run is this document's record of who typed what: it stays on text
    /// that is still there, and no file can assert one.
    fn marks_removed(&mut self, place: &Place, id: &str, have: &[MarkSpan], wanted: &[MarkSpan]) {
        let want_at: BTreeSet<_> = wanted
            .iter()
            .filter(|span| span.name != MARK_AUTHOR && span.start < span.end)
            .map(span_key)
            .collect();
        for span in have {
            if want_at.contains(&span_key(span)) {
                continue;
            }
            place.remove_mark(self.d, id, span.start, span.end, &span.name);
        }
    }

    /// Cover exactly the spans the file marks, once the text reads as the file's, so a span's
    /// offsets mean the same on both sides: the spans the block already had are not written
    /// again.
    fn marks_added(&mut self, place: &Place, id: &str, have: &[MarkSpan], wanted: &[MarkSpan]) {
        let have_at: BTreeSet<_> = have
            .iter()
            .filter(|span| span.name != MARK_AUTHOR && span.start < span.end)
            .map(span_key)
            .collect();
        for span in wanted {
            if span.start >= span.end
                || span.name == MARK_AUTHOR
                || have_at.contains(&span_key(span))
            {
                continue;
            }
            place.add_mark(
                self.d,
                id,
                span.start,
                span.end,
                &span.name,
                scalar_of(&span.value),
            );
        }
    }

    /// Bring each note's blocks to what the file shows, by position, which is what keeps a
    /// `note-ref` mark pointing at its note.
    fn notes(&mut self, source: &DocSnapshot) {
        let live = crate::model::note_ids(self.d.doc, self.d.c);
        for (position, note) in source.notes.iter().enumerate() {
            let Some(id) = live.get(position) else {
                continue;
            };
            let place = Place::Note(id.clone());
            if same_blocks(&place.blocks(self.d), &note.blocks) {
                continue;
            }
            self.blocks(&place, &note.blocks);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;

    fn document(text: &[&str]) -> (Document, DocSnapshot) {
        let mut doc = Document::new();
        for line in text {
            let id = doc.insert_block(last(&doc).as_deref(), "paragraph");
            doc.splice_text(&id, 0, 0, line);
        }
        let snapshot = doc.as_ref().materialize();
        (doc, snapshot)
    }

    fn last(doc: &Document) -> Option<String> {
        ids(doc).pop()
    }

    fn ids(doc: &Document) -> Vec<String> {
        doc.as_ref()
            .materialize()
            .blocks
            .into_iter()
            .map(|block| block.id)
            .collect()
    }

    #[test]
    fn a_save_writes_only_what_differs_and_every_paragraph_keeps_its_id() {
        // An unchanged save writes nothing.
        {
            let (mut doc, snapshot) = document(&["one", "two"]);
            let before = ids(&doc);
            let stats = reconcile_document(&mut doc.doc, &snapshot)
                .expect("reconcile")
                .expect("a document to reconcile into");
            doc.doc.commit();
            assert!(stats.is_empty(), "an unchanged save wrote {stats:?}");
            assert_eq!(before, ids(&doc), "an unchanged save re-minted block ids");
            assert!(
                reads_as(&doc.doc, &automerge::ROOT, &snapshot),
                "an unchanged save reads as it did"
            );
        }
        // A changed paragraph keeps its block id.
        {
            let (mut doc, snapshot) = document(&["one", "two"]);
            let before = ids(&doc);
            let (_other, wanted) = document(&["one", "two and a half"]);
            let stats = reconcile_document(&mut doc.doc, &wanted)
                .expect("reconcile")
                .expect("a document to reconcile into");
            doc.doc.commit();
            assert_eq!(before, ids(&doc), "an edit must not re-mint block ids");
            assert!(stats.blocks_changed > 0, "the edit was not written");
            assert!(
                reads_as(&doc.doc, &automerge::ROOT, &wanted),
                "a changed paragraph reads as what was saved"
            );
            assert!(
                !reads_as(&doc.doc, &automerge::ROOT, &snapshot),
                "a changed paragraph no longer reads as it did"
            );
        }
        // Typing into a paragraph that reads as a later one splices it in
        // place: a note with empty lines between its paragraphs, the first
        // empty one typed into.
        {
            let (mut doc, _) = document(&["", "one", "", "two", ""]);
            let before = ids(&doc);
            let (_other, wanted) = document(&["a", "one", "", "two", ""]);
            let stats = reconcile_document(&mut doc.doc, &wanted)
                .expect("reconcile")
                .expect("a document to reconcile into");
            doc.doc.commit();
            assert_eq!(before, ids(&doc), "every paragraph keeps its id");
            assert_eq!(
                (
                    stats.blocks_changed,
                    stats.blocks_inserted,
                    stats.blocks_removed
                ),
                (1, 0, 0),
                "one paragraph spliced, none written anew: {stats:?}"
            );
            assert!(
                reads_as(&doc.doc, &automerge::ROOT, &wanted),
                "typing into an empty paragraph reads as what was saved"
            );
        }
    }

    #[test]
    fn a_save_merges_a_peer_edit_to_another_paragraph() {
        // Two replicas of one document; the peer edits the second paragraph
        // while this one is about to save a file that only touches the first.
        let (mut mine, _) = document(&["first", "second"]);
        let mut theirs = Document::load(&mine.doc.save()).expect("load");
        let peer_block = ids(&theirs).get(1).expect("a second paragraph").clone();
        theirs.splice_text(&peer_block, 6, 0, " paragraph");

        let (_file, wanted) = document(&["first, edited", "second"]);
        reconcile_document(&mut mine.doc, &wanted)
            .expect("reconcile")
            .expect("a document to reconcile into");
        mine.doc.commit();
        mine.merge(&mut theirs);

        let text = |doc: &Document, id: &str| {
            doc.as_ref()
                .materialize()
                .blocks
                .into_iter()
                .find(|block| block.id == id)
                .map(|block| block.text)
                .unwrap_or_default()
        };
        assert_eq!(text(&mine, &peer_block).as_str(), "second paragraph");
        let first = ids(&mine).first().expect("a first paragraph").clone();
        assert_eq!(text(&mine, &first).as_str(), "first, edited");
    }
}
