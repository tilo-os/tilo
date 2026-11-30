//! Format-neutral, borrowed views used while exporting rich text. [`InlinePlan`]
//! turns the canonical mark spans for one block into deterministic semantic
//! boundaries and runs, knowing nothing about XML, packages or a format's nesting
//! rules.

use crate::document::MarkSpan;
use crate::snapshot::{AttrVal, BlockView, ChangeKind};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};
use tilo_sort::CompactSort as _;

/// Canonical block semantics shared by format exporters. Aliases are normalized here, and unknown
/// text-bearing kinds stay paragraphs, matching the exporters' forward-compatible fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Heading,
    Quote,
    ListItem,
    Table,
    Image,
    Code,
}

#[derive(Clone, Copy, Debug)]
pub struct ExportBlock<'a> {
    block: &'a BlockView,
}

impl<'a> ExportBlock<'a> {
    pub fn new(block: &'a BlockView) -> Self {
        Self { block }
    }

    pub fn kind(self) -> BlockKind {
        match self.block.kind.as_str() {
            "heading" => BlockKind::Heading,
            "quote" | "blockquote" => BlockKind::Quote,
            "list_item" => BlockKind::ListItem,
            "table" => BlockKind::Table,
            "image" => BlockKind::Image,
            "code" | "code_block" => BlockKind::Code,
            _ => BlockKind::Paragraph,
        }
    }

    pub fn heading_level(self) -> u8 {
        self.block
            .int_attr("level")
            .map_or(1, |level| u8::try_from(level.clamp(1, 6)).unwrap_or(1))
    }

    /// A list item's 0-based nesting depth; negative values read as 0.
    pub fn list_level(self) -> i64 {
        self.block.int_attr("level").map_or(0, |level| level.max(0))
    }

    pub fn ordered(self) -> bool {
        self.block.flag("ordered")
    }

    /// A numbered item's canonical format (`decimal`, `lower-roman`, ...).
    pub fn num_format(self) -> &'a str {
        self.block.str_attr("num_format").unwrap_or("decimal")
    }

    pub fn num_start(self) -> i64 {
        self.block.int_attr("num_start").unwrap_or(1)
    }

    pub fn num_restart(self) -> bool {
        self.block.flag("num_restart")
    }

    pub fn image_anchor(self) -> &'a str {
        self.block.str_attr("anchor").unwrap_or("inline")
    }

    pub fn image_wrap(self) -> &'a str {
        self.block.str_attr("wrap").unwrap_or("none")
    }

    pub fn cell_table(self) -> Option<&'a str> {
        self.block.str_attr("table")
    }

    pub fn cell_position(self) -> (usize, usize) {
        self.block.cell_position()
    }

    /// How many grid columns a cell spans, at least 1 and at most 1024.
    pub fn col_span(self) -> usize {
        self.block.cell_span("colspan")
    }

    /// How many grid rows a cell spans, at least 1 and at most 1024.
    pub fn row_span(self) -> usize {
        self.block.cell_span("rowspan")
    }
}

/// One table stored as a contiguous run of flat `cell` blocks, laid out by grid position: office
/// imports keep cells flat with their `table` id, position and spans, and every writer needs the
/// same grid back.
#[derive(Clone, Debug)]
pub struct CellGrid<'a> {
    cells: &'a [BlockView],
    origins: BTreeMap<(usize, usize), &'a BlockView>,
    covered: BTreeMap<(usize, usize), &'a BlockView>,
    rows: usize,
    cols: usize,
}

impl<'a> CellGrid<'a> {
    /// The cells from `blocks[start]` on that are `cell` blocks of the same table; empty when that
    /// block is not a cell.
    pub fn run(blocks: &'a [BlockView], start: usize) -> Self {
        let rest = blocks.get(start..).unwrap_or_default();
        let table = rest
            .first()
            .and_then(|cell| ExportBlock::new(cell).cell_table());
        let len = rest
            .iter()
            .take_while(|block| {
                block.kind == "cell" && ExportBlock::new(block).cell_table() == table
            })
            .count();
        Self::new(rest.get(..len).unwrap_or_default())
    }

    fn new(cells: &'a [BlockView]) -> Self {
        let mut grid = Self {
            cells,
            origins: BTreeMap::new(),
            covered: BTreeMap::new(),
            rows: 0,
            cols: 0,
        };
        for cell in cells {
            let view = ExportBlock::new(cell);
            let (row, col) = view.cell_position();
            let (rows, cols) = (view.row_span(), view.col_span());
            grid.origins.entry((row, col)).or_insert(cell);
            for dr in 0..rows {
                for dc in 0..cols {
                    if dr > 0 || dc > 0 {
                        grid.covered
                            .entry((row.saturating_add(dr), col.saturating_add(dc)))
                            .or_insert(cell);
                    }
                }
            }
            grid.rows = grid.rows.max(row.saturating_add(rows));
            grid.cols = grid.cols.max(col.saturating_add(cols));
        }
        grid
    }

    pub fn cells(&self) -> &'a [BlockView] {
        self.cells
    }

    pub fn table(&self) -> &'a str {
        self.cells
            .first()
            .and_then(|cell| ExportBlock::new(cell).cell_table())
            .unwrap_or_default()
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn origin(&self, row: usize, col: usize) -> Option<&'a BlockView> {
        self.origins.get(&(row, col)).copied()
    }

    pub fn covering(&self, row: usize, col: usize) -> Option<&'a BlockView> {
        self.covered.get(&(row, col)).copied()
    }
}

/// Canonical row/cell view of a table: imports may produce nested row blocks or a flat cell list
/// with a `cols` attribute, and exporters should not each rediscover which.
#[derive(Clone, Debug, Default)]
pub struct TablePlan<'a> {
    rows: Vec<Vec<&'a BlockView>>,
}

impl<'a> TablePlan<'a> {
    pub fn new(table: &'a BlockView) -> Self {
        let rows = if table
            .children
            .iter()
            .any(|child| !child.children.is_empty())
        {
            table
                .children
                .iter()
                .map(|row| row.children.iter().collect())
                .collect()
        } else if table.children.is_empty() {
            Vec::new()
        } else {
            let requested = match table.attrs.get("cols") {
                Some(AttrVal::Int(cols)) => usize::try_from((*cols).max(1)).unwrap_or(usize::MAX),
                _ => table.children.len(),
            };
            let cols = requested.min(table.children.len()).max(1);
            table
                .children
                .chunks(cols)
                .map(|row| row.iter().collect())
                .collect()
        };
        Self { rows }
    }

    pub fn rows(&self) -> &[Vec<&'a BlockView>] {
        &self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

pub struct BlockWalk<'a> {
    stack: Vec<std::slice::Iter<'a, BlockView>>,
}

pub fn walk_blocks(blocks: &[BlockView]) -> BlockWalk<'_> {
    BlockWalk {
        stack: vec![blocks.iter()],
    }
}

impl<'a> Iterator for BlockWalk<'a> {
    type Item = &'a BlockView;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let iter = self.stack.last_mut()?;
            if let Some(block) = iter.next() {
                if !block.children.is_empty() {
                    self.stack.push(block.children.iter());
                }
                return Some(block);
            }
            self.stack.pop();
        }
    }
}

/// The values whose ranges end and start at one character offset. Ends and starts stay separate
/// because office formats require adjacent ranges to close before the next opens, and values are
/// sorted but not deduplicated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RangeBoundary<'a> {
    pub ends: Vec<&'a str>,
    pub starts: Vec<&'a str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InlineBoundary<'a> {
    pub comments: RangeBoundary<'a>,
    pub bookmarks: RangeBoundary<'a>,
    pub changes: RangeBoundary<'a>,
}

impl InlineBoundary<'_> {
    pub fn is_empty(&self) -> bool {
        self.comments.ends.is_empty()
            && self.comments.starts.is_empty()
            && self.bookmarks.ends.is_empty()
            && self.bookmarks.starts.is_empty()
            && self.changes.ends.is_empty()
            && self.changes.starts.is_empty()
    }
}

/// The tracked change covering a run. Insertion takes precedence when malformed input has
/// overlapping insertion and deletion marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveChange<'a> {
    pub kind: ChangeKind,
    pub id: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineRun<'a> {
    /// Half-open range in Unicode scalar-value (character) offsets.
    pub char_range: std::ops::Range<usize>,
    pub text: &'a str,
    /// Every mark active over the run, sorted stably by mark name.
    pub marks: Vec<&'a MarkSpan>,
    pub link: Option<&'a str>,
    pub change: Option<ActiveChange<'a>>,
    pub note_reference: Option<&'a str>,
}

impl<'a> InlineRun<'a> {
    pub fn cross_reference(&self) -> Option<&'a str> {
        self.link
            .and_then(|href| href.strip_prefix(crate::schema::CROSS_REF_PREFIX))
    }
}

/// Boundaries followed by the run beginning at the same character offset; `run` is `None` for the
/// terminal point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlinePoint<'a> {
    pub offset: usize,
    pub boundary: InlineBoundary<'a>,
    pub run: Option<InlineRun<'a>>,
}

pub struct InlineSegmentRef<'b, 'a> {
    pub char_range: std::ops::Range<usize>,
    pub text: &'a str,
    pub marks: &'b ActiveMarks<'a>,
    pub link: Option<&'a str>,
    pub change: Option<ActiveChange<'a>>,
    pub note_reference: Option<&'a str>,
}

impl<'a> InlineSegmentRef<'_, 'a> {
    pub fn cross_reference(&self) -> Option<&'a str> {
        self.link
            .and_then(|h| h.strip_prefix(crate::schema::CROSS_REF_PREFIX))
    }
}

pub struct InlinePointRef<'b, 'a> {
    pub offset: usize,
    pub boundary: InlineBoundary<'a>,
    pub segment: Option<InlineSegmentRef<'b, 'a>>,
}

#[derive(Clone, Debug)]
pub struct InlinePlan<'a> {
    text: &'a str,
    byte_offsets: Vec<usize>,
    sweep: SweepEvents<'a>,
    points_cache: OnceLock<Vec<InlinePoint<'a>>>,
}

impl PartialEq for InlinePlan<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
            && self.byte_offsets == other.byte_offsets
            && (self.sweep == other.sweep || self.points() == other.points())
    }
}

impl Eq for InlinePlan<'_> {}

impl<'a> InlinePlan<'a> {
    pub fn new(text: &'a str, marks: &'a [MarkSpan]) -> Self {
        let mut byte_offsets: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        byte_offsets.push(text.len());
        let len = byte_offsets.len().saturating_sub(1);
        Self {
            text,
            byte_offsets,
            sweep: collect_sweep_events(len, marks),
            points_cache: OnceLock::new(),
        }
    }

    pub fn for_each_point(&self, mut visit: impl FnMut(InlinePointRef<'_, 'a>)) {
        let mut active = ActiveMarks::default();
        let (mut b_cur, mut a_cur) = (0usize, 0usize);
        for (index, &offset) in self.sweep.offsets.iter().enumerate() {
            let mut boundary = InlineBoundary::default();
            while let Some(&(ev_off, kind, is_start, value)) = self.sweep.boundary_events.get(b_cur)
                && ev_off == offset
            {
                let target = match kind {
                    0 => &mut boundary.comments,
                    1 => &mut boundary.bookmarks,
                    _ => &mut boundary.changes,
                };
                (if is_start {
                    &mut target.starts
                } else {
                    &mut target.ends
                })
                .push(value);
                b_cur = b_cur.saturating_add(1);
            }
            while let Some(&(ev_off, is_start, mark_idx, mark)) =
                self.sweep.active_events.get(a_cur)
                && ev_off == offset
            {
                if is_start {
                    active.insert(mark_idx, mark);
                } else {
                    active.remove(mark_idx, mark);
                }
                a_cur = a_cur.saturating_add(1);
            }
            let segment = self.sweep.offsets.get(index.saturating_add(1)).map(|&end| {
                let link = active
                    .first(crate::schema::MARK_LINK)
                    .and_then(|m| m.value.as_str());
                let find_change = |name: &str, kind| {
                    active
                        .first(name)
                        .and_then(|m| m.value.as_str())
                        .map(|id| ActiveChange { kind, id })
                };
                let change = find_change(crate::schema::MARK_INS, ChangeKind::Ins)
                    .or_else(|| find_change(crate::schema::MARK_DEL, ChangeKind::Del));
                let segment_text = self
                    .byte_offsets
                    .get(offset)
                    .zip(self.byte_offsets.get(end))
                    .and_then(|(&s, &e)| self.text.get(s..e))
                    .unwrap_or_default();
                let note_reference = (end == offset.saturating_add(1)
                    && segment_text.starts_with(crate::schema::FIELD_PLACEHOLDER))
                .then(|| self.sweep.note_refs.get(&offset).copied().flatten())
                .flatten();
                InlineSegmentRef {
                    char_range: offset..end,
                    text: segment_text,
                    marks: &active,
                    link,
                    change,
                    note_reference,
                }
            });
            visit(InlinePointRef {
                offset,
                boundary,
                segment,
            });
        }
    }

    pub fn points(&self) -> &[InlinePoint<'a>] {
        self.points_cache.get_or_init(|| {
            let mut points = Vec::with_capacity(self.sweep.offsets.len());
            self.for_each_point(|point| {
                points.push(InlinePoint {
                    offset: point.offset,
                    boundary: point.boundary,
                    run: point.segment.map(|seg| InlineRun {
                        char_range: seg.char_range,
                        text: seg.text,
                        marks: seg.marks.iter().collect(),
                        link: seg.link,
                        change: seg.change,
                        note_reference: seg.note_reference,
                    }),
                });
            });
            points
        })
    }
}

#[derive(Default)]
pub struct ActiveMarks<'a> {
    spans: BTreeMap<&'a str, BTreeMap<usize, &'a MarkSpan>>,
    texts: BTreeMap<&'a str, BTreeMap<usize, &'a str>>,
    values: BTreeMap<&'a str, BTreeMap<&'a crate::document::MarkValue, usize>>,
    generations: BTreeMap<&'a str, u64>,
    derived_cache: std::cell::RefCell<HashMap<(usize, bool), Arc<str>>>,
}

fn remove_nested<K: Ord, V>(map: &mut BTreeMap<&str, BTreeMap<K, V>>, name: &str, key: &K) {
    if map.get_mut(name).is_some_and(|m| {
        m.remove(key);
        m.is_empty()
    }) {
        map.remove(name);
    }
}

impl<'a> ActiveMarks<'a> {
    fn bump(&mut self, name: &'a str) {
        let g = self.generations.entry(name).or_insert(0);
        *g = g.saturating_add(1);
    }
    fn insert(&mut self, idx: usize, mark: &'a MarkSpan) {
        let name = mark.name.as_str();
        self.spans.entry(name).or_default().insert(idx, mark);
        if let Some(val) = mark.value.as_str() {
            self.texts.entry(name).or_default().insert(idx, val);
        }
        let c = self
            .values
            .entry(name)
            .or_default()
            .entry(&mark.value)
            .or_insert(0);
        *c = c.saturating_add(1);
        self.bump(name);
    }
    fn remove(&mut self, idx: usize, mark: &'a MarkSpan) {
        let name = mark.name.as_str();
        remove_nested(&mut self.spans, name, &idx);
        remove_nested(&mut self.texts, name, &idx);
        if self.values.get_mut(name).is_some_and(|m| {
            if let Some(c) = m.get_mut(&mark.value) {
                *c = c.saturating_sub(1);
                if *c == 0 {
                    m.remove(&mark.value);
                }
            }
            m.is_empty()
        }) {
            self.values.remove(name);
        }
        self.bump(name);
    }
    pub fn generation(&self, name: &str) -> u64 {
        self.generations.get(name).copied().unwrap_or(0)
    }
    pub fn has(&self, name: &str) -> bool {
        self.spans.contains_key(name)
    }
    pub fn has_str(&self, name: &str, val: &str) -> bool {
        self.values
            .get(name)
            .is_some_and(|m| m.contains_key(&crate::document::MarkValue::Str(val.to_owned())))
    }
    pub fn first(&self, name: &str) -> Option<&'a MarkSpan> {
        self.spans.get(name)?.values().next().copied()
    }
    pub fn first_indexed(&self, name: &str) -> Option<(usize, &'a MarkSpan)> {
        self.spans.get(name)?.iter().next().map(|(&i, &m)| (i, m))
    }
    pub fn cached_str(
        &self,
        mark_idx: usize,
        tag: bool,
        compute: impl FnOnce() -> String,
    ) -> Arc<str> {
        Arc::clone(
            self.derived_cache
                .borrow_mut()
                .entry((mark_idx, tag))
                .or_insert_with(|| Arc::from(compute())),
        )
    }
    pub fn last(&self, name: &str) -> Option<&'a MarkSpan> {
        self.spans.get(name)?.values().next_back().copied()
    }
    pub fn first_str(&self, name: &str) -> Option<&'a str> {
        self.texts.get(name)?.values().next().copied()
    }
    pub fn unique_values(
        &self,
        name: &str,
    ) -> impl Iterator<Item = &'a crate::document::MarkValue> + '_ {
        self.values
            .get(name)
            .into_iter()
            .flat_map(|e| e.keys().copied())
    }
    pub fn iter(&self) -> impl Iterator<Item = &'a MarkSpan> + '_ {
        self.spans.values().flat_map(|e| e.values().copied())
    }
}

pub fn for_each_inline_run<'a>(
    text: &'a str,
    marks: &'a [MarkSpan],
    mut visit: impl FnMut(&'a str, &ActiveMarks<'a>),
) {
    InlinePlan::new(text, marks).for_each_point(|p| {
        if let Some(seg) = p.segment {
            visit(seg.text, seg.marks);
        }
    });
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SweepEvents<'a> {
    offsets: Vec<usize>,
    boundary_events: Vec<(usize, u8, bool, &'a str)>,
    active_events: Vec<(usize, bool, usize, &'a MarkSpan)>,
    note_refs: HashMap<usize, Option<&'a str>>,
}

fn collect_sweep_events(len: usize, marks: &[MarkSpan]) -> SweepEvents<'_> {
    let mut offsets = Vec::with_capacity(marks.len().saturating_mul(2).saturating_add(2));
    offsets.extend([0, len]);
    let (mut boundary_events, mut active_events, mut note_refs) =
        (Vec::new(), Vec::new(), HashMap::new());
    for (idx, mark) in marks.iter().enumerate() {
        offsets.extend([mark.start, mark.end].into_iter().filter(|&p| p <= len));
        if mark.start < mark.end && mark.start < len {
            active_events.push((mark.start, true, idx, mark));
            if mark.end < len {
                active_events.push((mark.end, false, idx, mark));
            }
        }
        let bkind = match mark.name.as_str() {
            crate::schema::MARK_COMMENT => Some(0u8),
            crate::schema::MARK_BOOKMARK => Some(1u8),
            crate::schema::MARK_INS | crate::schema::MARK_DEL => Some(2u8),
            _ => None,
        };
        if let (Some(kind), Some(value)) = (bkind, mark.value.as_str()) {
            if mark.end <= len {
                boundary_events.push((mark.end, kind, false, value));
            }
            if mark.start <= len {
                boundary_events.push((mark.start, kind, true, value));
            }
        }
        if mark.name == crate::schema::MARK_NOTE_REF
            && mark.start < len
            && mark.end == mark.start.saturating_add(1)
        {
            note_refs
                .entry(mark.start)
                .or_insert_with(|| mark.value.as_str());
        }
    }
    offsets.compact_sort();
    offsets.dedup();
    boundary_events.compact_sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.3.cmp(b.3)));
    active_events.compact_sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    SweepEvents {
        offsets,
        boundary_events,
        active_events,
        note_refs,
    }
}

/// `snap` as a writer that cannot reproduce kept inline elements shows it: the placeholder of each
/// one without visible text (see [`crate::schema::KEPT_INLINE_MARKS`]) is left out, the marks
/// moving with the text, and kept elements with visible text stay as their text. Borrows `snap`
/// unchanged when it holds no such placeholder.
pub fn without_kept_placeholders(
    snap: &crate::snapshot::DocSnapshot,
) -> std::borrow::Cow<'_, crate::snapshot::DocSnapshot> {
    use std::borrow::Cow;
    match without_kept_placeholders_in(&snap.blocks) {
        Cow::Borrowed(_) => Cow::Borrowed(snap),
        Cow::Owned(blocks) => {
            let mut out = snap.clone();
            out.blocks = blocks;
            Cow::Owned(out)
        }
    }
}

pub fn without_kept_placeholders_in(blocks: &[BlockView]) -> std::borrow::Cow<'_, [BlockView]> {
    use std::borrow::Cow;
    if !blocks.iter().any(|b| !kept_placeholders(b).is_empty()) {
        return Cow::Borrowed(blocks);
    }
    let mut out = blocks.to_vec();
    for b in &mut out {
        let removed = kept_placeholders(b);
        if removed.is_empty() {
            continue;
        }
        let shift = |p: usize| p.saturating_sub(removed.partition_point(|&r| r < p));
        b.text = b
            .text
            .chars()
            .enumerate()
            .filter(|(i, _)| removed.binary_search(i).is_err())
            .map(|(_, c)| c)
            .collect();
        b.marks = std::mem::take(&mut b.marks)
            .into_iter()
            .map(|m| MarkSpan {
                start: shift(m.start),
                end: shift(m.end),
                ..m
            })
            .filter(|m| m.end > m.start)
            .collect();
    }
    Cow::Owned(out)
}

/// The character offsets of `b`'s placeholders that stand for kept inline elements, ascending.
fn kept_placeholders(b: &BlockView) -> Vec<usize> {
    if !b.text.contains(crate::schema::FIELD_PLACEHOLDER) {
        return Vec::new();
    }
    let mut intervals: Vec<(usize, usize)> = b
        .marks
        .iter()
        .filter(|m| m.start < m.end && crate::schema::KEPT_INLINE_MARKS.contains(&m.name.as_str()))
        .map(|m| (m.start, m.end))
        .collect();
    intervals.sort_unstable();
    let (mut out, mut cursor, mut max_end) = (Vec::new(), 0_usize, 0_usize);
    for (i, c) in b.text.chars().enumerate() {
        if c != crate::schema::FIELD_PLACEHOLDER {
            continue;
        }
        while let Some(&(start, end)) = intervals.get(cursor)
            && start <= i
        {
            max_end = max_end.max(end);
            cursor = cursor.saturating_add(1);
        }
        if i < max_end {
            out.push(i);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::MarkValue;
    use std::collections::BTreeMap;

    #[test]
    fn kept_placeholders_are_left_out_and_marks_move() {
        let p = crate::schema::FIELD_PLACEHOLDER;
        let mut b = block("paragraph", &format!("a{p}b{p}c"));
        let mark = |name: &str, start, end| MarkSpan {
            start,
            end,
            name: name.into(),
            value: MarkValue::Str("x".into()),
        };
        // A kept drawing, a note reference (which stays), and bold over "b…c".
        b.marks = vec![
            mark(crate::schema::MARK_DOCX_XML, 1, 2),
            mark(crate::schema::MARK_NOTE_REF, 3, 4),
            mark("strong", 2, 5),
        ];
        let blocks = [b];
        let out = without_kept_placeholders_in(&blocks);
        assert_eq!(out[0].text, format!("ab{p}c"));
        assert_eq!(out[0].marks.len(), 2);
        assert_eq!((out[0].marks[0].start, out[0].marks[0].end), (2, 3));
        assert_eq!((out[0].marks[1].start, out[0].marks[1].end), (1, 4));
        let plain = [block("paragraph", "plain")];
        assert!(matches!(
            without_kept_placeholders_in(&plain),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    fn block(kind: &str, text: &str) -> BlockView {
        BlockView {
            id: text.into(),
            kind: kind.into(),
            text: text.into(),
            marks: Vec::new(),
            attrs: BTreeMap::new(),
            children: Vec::new(),
        }
    }

    #[test]
    fn block_plans_normalize_kinds_tables_images_and_walk_order() {
        let mut heading = block("heading", "title");
        heading.attrs.insert("level".into(), AttrVal::Int(99));
        assert_eq!(ExportBlock::new(&heading).kind(), BlockKind::Heading);
        assert_eq!(ExportBlock::new(&heading).heading_level(), 6);
        for (kind, want) in [
            ("blockquote", BlockKind::Quote),
            ("code_block", BlockKind::Code),
            ("future-kind", BlockKind::Paragraph),
        ] {
            assert_eq!(
                ExportBlock::new(&block(kind, "x")).kind(),
                want,
                "case {kind}"
            );
        }

        // Tables: nested and flat shapes, without huge allocations.
        let mut nested = block("table", "nested");
        let mut row = block("table_row", "row");
        row.children = vec![block("cell", "a"), block("cell", "b")];
        nested.children.push(row);
        assert_eq!(TablePlan::new(&nested).rows()[0].len(), 2);
        let mut flat = block("table", "flat");
        flat.children = vec![block("cell", "a"), block("cell", "b"), block("cell", "c")];
        flat.attrs.insert("cols".into(), AttrVal::Int(2));
        assert_eq!(
            TablePlan::new(&flat)
                .rows()
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            [2, 1]
        );
        flat.attrs.insert("cols".into(), AttrVal::Int(i64::MAX));
        assert_eq!(TablePlan::new(&flat).rows().len(), 1);

        // The canonical depth-first walk.
        let mut root = block("paragraph", "root");
        let mut child = block("paragraph", "child");
        child.children.push(block("paragraph", "grandchild"));
        root.children.push(child);
        let sibling = block("paragraph", "sibling");
        assert_eq!(
            walk_blocks(&[root, sibling])
                .map(|block| block.text.as_str())
                .collect::<Vec<_>>(),
            ["root", "child", "grandchild", "sibling"]
        );
    }

    #[test]
    fn export_accessors_use_canonical_defaults_and_cell_bounds() {
        let mut b = block("list_item", "item");
        let view = ExportBlock::new(&b);
        assert_eq!(view.list_level(), 0);
        assert!(!view.ordered());
        assert_eq!(view.num_format(), "decimal");
        assert_eq!(view.num_start(), 1);
        assert!(!view.num_restart());
        assert_eq!(view.image_anchor(), "inline");
        assert_eq!(view.image_wrap(), "none");
        assert_eq!(view.cell_table(), None);
        assert_eq!(view.cell_position(), (0, 0));
        assert_eq!((view.row_span(), view.col_span()), (1, 1));

        b.attrs.extend([
            ("level".into(), AttrVal::Int(-1)),
            ("ordered".into(), AttrVal::Bool(true)),
            ("num_format".into(), AttrVal::Str("lower-roman".into())),
            ("num_start".into(), AttrVal::Int(3)),
            ("num_restart".into(), AttrVal::Bool(true)),
            ("row".into(), AttrVal::Int(-1)),
            ("col".into(), AttrVal::Int(2)),
            ("rowspan".into(), AttrVal::Int(0)),
            ("colspan".into(), AttrVal::Int(i64::MAX)),
        ]);
        let view = ExportBlock::new(&b);
        assert_eq!(view.list_level(), 0);
        assert!(view.ordered());
        assert_eq!(view.num_format(), "lower-roman");
        assert_eq!(view.num_start(), 3);
        assert!(view.num_restart());
        assert_eq!(view.cell_position(), (0, 2));
        assert_eq!((view.row_span(), view.col_span()), (1, 1024));
    }

    #[test]
    fn cell_grid_groups_runs_and_includes_merged_extents() {
        let mut merged = block("cell", "merged");
        merged.attrs.extend([
            ("table".into(), AttrVal::Str("a".into())),
            ("rowspan".into(), AttrVal::Int(2)),
            ("colspan".into(), AttrVal::Int(3)),
        ]);
        let mut next_table = block("cell", "next");
        next_table
            .attrs
            .insert("table".into(), AttrVal::Str("b".into()));
        let blocks = [merged, next_table, block("paragraph", "after")];
        let grid = CellGrid::run(&blocks, 0);
        assert_eq!(grid.cells().len(), 1);
        assert_eq!(grid.table(), "a");
        assert_eq!((grid.rows(), grid.cols()), (2, 3));
        assert_eq!(grid.origin(0, 0).unwrap().text, "merged");
        assert!(grid.origin(1, 2).is_none());
        assert_eq!(grid.covering(1, 2).unwrap().text, "merged");
        assert!(grid.covering(0, 0).is_none());
        assert!(grid.covering(2, 0).is_none());
        assert_eq!(CellGrid::run(&blocks, 1).table(), "b");
        assert!(CellGrid::run(&blocks, 2).cells().is_empty());
        assert!(CellGrid::run(&blocks, usize::MAX).cells().is_empty());
        let untagged = [block("cell", "a"), block("cell", "b")];
        assert_eq!(CellGrid::run(&untagged, 0).cells().len(), 2);
    }

    fn mark(start: usize, end: usize, name: &str, value: MarkValue) -> MarkSpan {
        MarkSpan {
            start,
            end,
            name: name.into(),
            value,
        }
    }

    fn str_mark(start: usize, end: usize, name: &str, value: &str) -> MarkSpan {
        mark(start, end, name, MarkValue::Str(value.into()))
    }

    fn runs<'p, 'a>(plan: &'p InlinePlan<'a>) -> Vec<&'p InlineRun<'a>> {
        plan.points()
            .iter()
            .filter_map(|point| point.run.as_ref())
            .collect()
    }

    #[test]
    fn inline_plans_split_maximal_runs_and_order_boundaries() {
        use crate::schema::{
            MARK_BOOKMARK, MARK_COMMENT, MARK_DEL, MARK_INS, MARK_LINK, MARK_NOTE_REF,
        };

        // Unicode is planned by character and runs borrow the UTF-8 text.
        let marks = vec![mark(1, 3, "strong", MarkValue::Bool(true))];
        let plan = InlinePlan::new("aé🦀z", &marks);
        let r = runs(&plan);
        assert_eq!(r.len(), 3);
        assert_eq!((r[0].char_range.clone(), r[0].text), (0..1, "a"));
        assert_eq!((r[1].char_range.clone(), r[1].text), (1..3, "é🦀"));
        assert_eq!((r[2].char_range.clone(), r[2].text), (3..4, "z"));
        assert!(std::ptr::eq(r[1].marks[0], std::ptr::from_ref(&marks[0])));

        // Adjacent and overlapping semantic boundaries order deterministically.
        let marks = vec![
            str_mark(0, 2, MARK_COMMENT, "z"),
            str_mark(0, 2, MARK_COMMENT, "a"),
            str_mark(2, 4, MARK_COMMENT, "next"),
            str_mark(1, 2, MARK_BOOKMARK, "bm"),
            str_mark(2, 3, MARK_INS, "change"),
        ];
        let plan = InlinePlan::new("test", &marks);
        let at_two = plan
            .points()
            .iter()
            .find(|point| point.offset == 2)
            .unwrap();
        assert_eq!(at_two.boundary.comments.ends, ["a", "z"]);
        assert_eq!(at_two.boundary.comments.starts, ["next"]);
        assert_eq!(at_two.boundary.bookmarks.ends, ["bm"]);
        assert_eq!(at_two.boundary.changes.starts, ["change"]);

        // Links, changes, marks and internal targets per maximal run.
        let marks = vec![
            str_mark(0, 4, MARK_LINK, "#target"),
            str_mark(1, 3, MARK_DEL, "deleted"),
            mark(1, 3, "em", MarkValue::Bool(true)),
            str_mark(1, 3, MARK_INS, "inserted"),
        ];
        let plan = InlinePlan::new("abcd", &marks);
        let r = runs(&plan);
        assert_eq!(
            r.iter().map(|r| r.text).collect::<Vec<_>>(),
            ["a", "bc", "d"]
        );
        assert_eq!(r[1].cross_reference(), Some("target"));
        assert_eq!(
            r[1].change,
            Some(ActiveChange {
                kind: ChangeKind::Ins,
                id: "inserted"
            })
        );
        assert_eq!(
            r[1].marks
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["del", "em", "ins", "link"]
        );

        // Only exact note placeholders are note references, and the terminal
        // boundary is kept.
        let p = crate::schema::FIELD_PLACEHOLDER;
        let text = format!("x{p}y{p}");
        let marks = vec![
            str_mark(1, 2, MARK_NOTE_REF, "note"),
            str_mark(3, 5, MARK_NOTE_REF, "missing-shape"),
            str_mark(0, 4, MARK_BOOKMARK, "all"),
        ];
        let plan = InlinePlan::new(&text, &marks);
        let notes: Vec<_> = runs(&plan).iter().map(|r| r.note_reference).collect();
        assert_eq!(notes, [None, Some("note"), None, None]);
        let terminal = plan.points().last().unwrap();
        assert_eq!(terminal.offset, 4);
        assert!(terminal.run.is_none());
        assert_eq!(terminal.boundary.bookmarks.ends, ["all"]);

        // Out-of-range boundaries are ignored, not clamped into the output.
        let marks = vec![str_mark(8, 9, MARK_COMMENT, "bad")];
        let plan = InlinePlan::new("hi", &marks);
        assert_eq!(plan.points().len(), 2);
        assert!(plan.points().iter().all(|p| p.boundary.is_empty()));
    }
}
