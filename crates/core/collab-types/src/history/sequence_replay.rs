//! Where a diff's sequence patches land in the live document.
//!
//! A diff indexes each list or text patch against the sequence as the patches
//! before it in the same diff left it, starting from the state being reverted.
//! Replaying several patches into one object therefore has to follow that
//! running sequence: a delete after an insert of the same diff names the
//! position the insert moved things to, not the one the reverted state had.
//!
//! When the live object still reads exactly as the reverted state did — the
//! usual case, including after later actions were undone, which rewrites
//! equal content under new identities — the patches apply to it as they are.
//! Otherwise the live document holds edits merged in since, which the replay
//! must neither lose nor mistake for the elements a patch names; the replay
//! then keeps both sides as indexed balanced trees paired by element identity:
//! the running sequence and the live sequence as the replay writes it. A patch
//! index resolves through the first in `O(log N)`, mapping elements to live
//! positions — or finding them gone when a member removed them since.

use std::collections::{HashMap, HashSet};

use automerge::{AutoCommit, ChangeHash, ObjId, ObjType, ReadDoc, TextEncoding, Value};

/// One element of a sequence: its identity, and how many index units it
/// spans (one in a list; its width in the document's text encoding in text).
#[derive(Clone, Debug)]
struct Element {
    /// `None` for an element the diff counts but the live document never
    /// received, because the replay skipped the patch that inserts it.
    key: Option<ObjId>,
    width: usize,
}

fn text_width(encoding: TextEncoding, value: &Value<'_>) -> usize {
    let text = value.as_str().unwrap_or("\u{fffc}");
    match encoding {
        TextEncoding::Utf8CodeUnit => text.len(),
        TextEncoding::Utf16CodeUnit => text.encode_utf16().count(),
        TextEncoding::UnicodeCodePoint | TextEncoding::GraphemeCluster => text.chars().count(),
    }
}

fn elements_by_get(
    doc: &AutoCommit,
    obj: &ObjId,
    from: usize,
    units: usize,
    heads: Option<&[ChangeHash]>,
) -> Vec<Element> {
    let mut out: Vec<Element> = Vec::new();
    for unit in from..from.saturating_add(units) {
        let key = heads
            .map_or_else(|| doc.get(obj, unit), |h| doc.get_at(obj, unit, h))
            .ok()
            .flatten()
            .map(|(_, id)| id);
        // A character wider than one unit answers every unit it covers.
        match out.last_mut() {
            Some(last) if key.is_some() && last.key == key => {
                last.width = last.width.saturating_add(1);
            }
            _ => out.push(Element { key, width: 1 }),
        }
    }
    out
}

pub(crate) fn text_elements(
    doc: &AutoCommit,
    obj: &ObjId,
    heads: Option<&[ChangeHash]>,
) -> Vec<(ObjId, usize, usize)> {
    let expected = heads.map_or_else(|| doc.length(obj), |h| doc.length_at(obj, h));
    if expected == 0 {
        return Vec::new();
    }
    let full = heads.map_or_else(|| doc.text(obj), |h| doc.text_at(obj, h));
    if let Ok(full) = full {
        let enc = doc.text_encoding();
        let is_g = enc == TextEncoding::GraphemeCluster;
        let (mut out, mut bsum, mut pos, mut non_empty) =
            (Vec::with_capacity(expected), 0usize, 0usize, true);
        let mut visit = |value: &Value<'_>, id: ObjId| {
            if matches!(value.as_str(), Some("markBegin" | "markEnd")) {
                return;
            }
            let bytes = value.as_str().map_or("\u{fffc}".len(), str::len);
            non_empty &= bytes > 0;
            bsum = bsum.saturating_add(bytes);
            let width = if is_g {
                usize::from(bytes > 0)
            } else {
                text_width(enc, value)
            };
            if width > 0 {
                out.push((id, pos, pos.saturating_add(width)));
                pos = pos.saturating_add(width);
            }
        };
        match heads {
            Some(h) => doc.values_at(obj, h).for_each(|(v, id)| visit(&v, id)),
            None => doc.values(obj).for_each(|(v, id)| visit(&v, id)),
        }
        if (!is_g || non_empty) && bsum == full.len() && pos == expected {
            return out;
        }
    }
    let mut pos = 0usize;
    elements_by_get(doc, obj, 0, expected, heads)
        .into_iter()
        .filter_map(|e| {
            let start = pos;
            pos = pos.saturating_add(e.width);
            e.key.map(|id| (id, start, pos))
        })
        .collect()
}

fn elements_all(doc: &AutoCommit, obj: &ObjId, heads: Option<&[ChangeHash]>) -> Vec<Element> {
    let expected = heads.map_or_else(|| doc.length(obj), |h| doc.length_at(obj, h));
    if expected == 0 {
        return Vec::new();
    }
    match doc.object_type(obj) {
        Ok(ObjType::List) => {
            let mut out = Vec::with_capacity(expected);
            let push = |(_, id)| {
                out.push(Element {
                    key: Some(id),
                    width: 1,
                });
            };
            match heads {
                Some(h) => doc.values_at(obj, h).for_each(push),
                None => doc.values(obj).for_each(push),
            }
            if out.len() == expected {
                return out;
            }
        }
        Ok(ObjType::Text) => {
            return text_elements(doc, obj, heads)
                .into_iter()
                .map(|(id, s, e)| Element {
                    key: Some(id),
                    width: e.saturating_sub(s),
                })
                .collect();
        }
        _ => {}
    }
    elements_by_get(doc, obj, 0, expected, heads)
}

fn written_widths(doc: &AutoCommit, obj: &ObjId, from: usize, units: usize) -> Vec<(bool, usize)> {
    if units == 0 {
        return Vec::new();
    }
    let live_len = doc.length(obj);
    match doc.object_type(obj) {
        Ok(ObjType::List) => (0..units)
            .map(|i| (from.saturating_add(i) < live_len, 1))
            .collect(),
        Ok(ObjType::Text) if units.saturating_mul(4) >= live_len => {
            let (end, mut pos, mut out) = (from.saturating_add(units), 0usize, Vec::new());
            for elem in elements_all(doc, obj, None) {
                let elem_end = pos.saturating_add(elem.width);
                let covered = elem_end.min(end).saturating_sub(pos.max(from));
                if covered > 0 {
                    out.push((elem.key.is_some(), covered));
                }
                pos = elem_end;
                if pos >= end {
                    break;
                }
            }
            out.extend(std::iter::repeat_n(
                (false, 1),
                end.saturating_sub(pos.max(from)),
            ));
            out
        }
        _ => elements_by_get(doc, obj, from, units, None)
            .into_iter()
            .map(|e| (e.key.is_some(), e.width))
            .collect(),
    }
}

/// Whether `obj` reads live exactly as it did at `anchor`: the same text, or
/// the same values (objects by type) at the same positions.
fn reads_as_at(doc: &AutoCommit, obj: &ObjId, anchor: &[ChangeHash]) -> bool {
    match doc.object_type(obj) {
        Ok(ObjType::Text) => match (doc.text(obj), doc.text_at(obj, anchor)) {
            (Ok(live), Ok(then)) => live == then,
            _ => false,
        },
        Ok(ObjType::List) => {
            let same = |a: &Value<'_>, b: &Value<'_>| match (a, b) {
                (Value::Object(a), Value::Object(b)) => a == b,
                (Value::Scalar(a), Value::Scalar(b)) => a == b,
                _ => false,
            };
            doc.length(obj) == doc.length_at(obj, anchor)
                && doc
                    .values(obj)
                    .zip(doc.values_at(obj, anchor))
                    .all(|((live, _), (then, _))| same(&live, &then))
        }
        _ => false,
    }
}

fn treap_priority(seed: usize) -> u64 {
    let mut x = (seed as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[derive(Clone, Debug, Default)]
struct SeqNode {
    left: Option<usize>,
    right: Option<usize>,
    parent: Option<usize>,
    priority: u64,
    width: usize,
    size: usize,
    units: usize,
    live_node: Option<usize>,
    live_count: usize,
}

#[derive(Debug, Default)]
pub(super) struct SeqTree {
    nodes: Vec<SeqNode>,
    root: Option<usize>,
}

impl SeqTree {
    fn stats(&self, node: Option<usize>) -> (usize, usize, usize) {
        node.and_then(|id| self.nodes.get(id))
            .map_or((0, 0, 0), |n| (n.size, n.units, n.live_count))
    }
    fn push_leaf(&mut self, width: usize, live_node: Option<usize>) -> usize {
        let id = self.nodes.len();
        self.nodes.push(SeqNode {
            priority: treap_priority(id),
            width,
            size: 1,
            units: width,
            live_node,
            live_count: usize::from(live_node.is_some()),
            ..SeqNode::default()
        });
        id
    }
    fn build_chain(
        &mut self,
        items: impl IntoIterator<Item = (usize, Option<usize>)>,
    ) -> Option<usize> {
        items.into_iter().fold(None, |acc, (w, live)| {
            let id = self.push_leaf(w, live);
            self.merge(acc, Some(id))
        })
    }
    fn refresh(&mut self, id: usize) {
        let Some((l, r, w, has_live)) = self
            .nodes
            .get(id)
            .map(|n| (n.left, n.right, n.width, n.live_node.is_some()))
        else {
            return;
        };
        let ((ls, lu, ll), (rs, ru, rl)) = (self.stats(l), self.stats(r));
        for child in [l, r].into_iter().flatten() {
            if let Some(n) = self.nodes.get_mut(child) {
                n.parent = Some(id);
            }
        }
        if let Some(n) = self.nodes.get_mut(id) {
            n.size = ls.saturating_add(1).saturating_add(rs);
            n.units = lu.saturating_add(w).saturating_add(ru);
            n.live_count = ll.saturating_add(usize::from(has_live)).saturating_add(rl);
        }
    }
    fn split(&mut self, node: Option<usize>, count: usize) -> (Option<usize>, Option<usize>) {
        let Some((id, left, right)) =
            node.and_then(|id| self.nodes.get(id).map(|n| (id, n.left, n.right)))
        else {
            return (None, None);
        };
        let ls = self.stats(left).0;
        let (out, detached) = if count <= ls {
            let (ll, lr) = self.split(left, count);
            if let Some(c) = self.nodes.get_mut(id) {
                (c.left, c.parent) = (lr, None);
            }
            ((ll, Some(id)), ll)
        } else {
            let (rl, rr) = self.split(right, count.saturating_sub(ls.saturating_add(1)));
            if let Some(c) = self.nodes.get_mut(id) {
                (c.right, c.parent) = (rl, None);
            }
            ((Some(id), rr), rr)
        };
        self.refresh(id);
        if let Some(n) = detached.and_then(|d| self.nodes.get_mut(d)) {
            n.parent = None;
        }
        out
    }
    fn merge(&mut self, left: Option<usize>, right: Option<usize>) -> Option<usize> {
        let (Some(l), Some(r)) = (left, right) else {
            let root = left.or(right);
            if let Some(n) = root.and_then(|d| self.nodes.get_mut(d)) {
                n.parent = None;
            }
            return root;
        };
        let root = if self.nodes.get(l).map_or(0, |n| n.priority)
            >= self.nodes.get(r).map_or(0, |n| n.priority)
        {
            let merged = self.merge(self.nodes.get(l).and_then(|n| n.right), Some(r));
            if let Some(n) = self.nodes.get_mut(l) {
                (n.right, n.parent) = (merged, None);
            }
            l
        } else {
            let merged = self.merge(Some(l), self.nodes.get(r).and_then(|n| n.left));
            if let Some(n) = self.nodes.get_mut(r) {
                (n.left, n.parent) = (merged, None);
            }
            r
        };
        self.refresh(root);
        Some(root)
    }
    fn insert_subtree(&mut self, pos: usize, subtree: Option<usize>) {
        if subtree.is_some() {
            let (l, r) = self.split(self.root, pos.min(self.stats(self.root).0));
            let m = self.merge(l, subtree);
            self.root = self.merge(m, r);
        }
    }
    fn remove_range(&mut self, start: usize, end: usize) -> Option<usize> {
        let len = self.stats(self.root).0;
        let (s, e) = (start.min(len), end.min(len));
        if s >= e {
            return None;
        }
        let (l, rest) = self.split(self.root, s);
        let (mid, r) = self.split(rest, e.saturating_sub(s));
        self.root = self.merge(l, r);
        mid
    }
    fn at(&self, index: usize) -> usize {
        let (total, units, _) = self.stats(self.root);
        if index == 0 || units < index {
            return if index == 0 { 0 } else { total };
        }
        let (mut rem, mut acc, mut cur) = (index, 0usize, self.root);
        while let Some(node) = cur.and_then(|id| self.nodes.get(id)) {
            let (ls, lu, _) = self.stats(node.left);
            if lu >= rem {
                cur = node.left;
            } else if lu.saturating_add(node.width) >= rem {
                return acc.saturating_add(ls).saturating_add(1);
            } else {
                rem = rem.saturating_sub(lu.saturating_add(node.width));
                acc = acc.saturating_add(ls).saturating_add(1);
                cur = node.right;
            }
        }
        total
    }
    fn node_at_pos(&self, mut pos: usize) -> Option<usize> {
        let mut cur = self.root;
        while let Some(id) = cur {
            let node = self.nodes.get(id)?;
            let ls = self.stats(node.left).0;
            match pos.cmp(&ls) {
                std::cmp::Ordering::Less => cur = node.left,
                std::cmp::Ordering::Equal => return Some(id),
                std::cmp::Ordering::Greater => {
                    pos = pos.saturating_sub(ls.saturating_add(1));
                    cur = node.right;
                }
            }
        }
        None
    }
    fn place_of(&self, mut cur: usize) -> Live {
        let Some(start) = self.nodes.get(cur) else {
            return Live::default();
        };
        let (mut element, mut unit, _) = self.stats(start.left);
        while let Some(pid) = self.nodes.get(cur).and_then(|n| n.parent)
            && let Some(parent) = self.nodes.get(pid)
        {
            if parent.right == Some(cur) {
                let (ls, lu, _) = self.stats(parent.left);
                element = element.saturating_add(ls).saturating_add(1);
                unit = unit.saturating_add(lu).saturating_add(parent.width);
            }
            cur = pid;
        }
        Live { element, unit }
    }
    fn edge_live_in(&self, node: Option<usize>, lo: usize, hi: usize, last: bool) -> Option<usize> {
        let e = self
            .nodes
            .get(node?)
            .filter(|e| lo < hi && e.live_count > 0)?;
        let ls = self.stats(e.left).0;
        let ls_next = ls.saturating_add(1);
        let (rlo, rhi) = (lo.saturating_sub(ls_next), hi.saturating_sub(ls_next));
        let go = |n, a, b| (a < b).then(|| self.edge_live_in(n, a, b, last)).flatten();
        let mid = || (lo <= ls && ls < hi).then_some(e.live_node).flatten();
        if last {
            go(e.right, rlo, rhi)
                .or_else(mid)
                .or_else(|| go(e.left, lo, hi.min(ls)))
        } else {
            go(e.left, lo, hi.min(ls))
                .or_else(mid)
                .or_else(|| go(e.right, rlo, rhi))
        }
    }
    fn collect_live(&self, node: Option<usize>, out: &mut Vec<usize>) {
        if let Some(e) = node.and_then(|id| self.nodes.get(id))
            && e.live_count > 0
        {
            self.collect_live(e.left, out);
            out.extend(e.live_node);
            self.collect_live(e.right, out);
        }
    }
    fn set_live_node(&mut self, id: usize, live_node: Option<usize>) {
        if let Some(n) = self.nodes.get_mut(id) {
            n.live_node = live_node;
        }
        let mut cur = Some(id);
        while let Some(node_id) = cur {
            self.refresh(node_id);
            cur = self.nodes.get(node_id).and_then(|n| n.parent);
        }
    }
}

/// A place in the live sequence: an element index, and its first unit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Live {
    pub(super) element: usize,
    pub(super) unit: usize,
}

/// One sequence object's replay state. See the module docs.
#[derive(Debug, Default)]
pub(super) enum SequenceReplay {
    /// The live object is the running sequence: patch indices are live
    /// positions.
    #[default]
    Positional,
    /// The live object holds edits the diff does not know about (`order`, `live`).
    Identity(Box<(SeqTree, SeqTree)>),
}

impl SequenceReplay {
    /// The replay of `obj`, whose patches are indexed from `anchor`. Reads
    /// only. A replay that skips some of the object's patches follows
    /// identities even over equal content, since the live object will not
    /// take the skipped steps.
    fn new(doc: &AutoCommit, obj: &ObjId, anchor: &[ChangeHash], skips: bool) -> Self {
        if !skips && reads_as_at(doc, obj, anchor) {
            return Self::Positional;
        }
        let (order_elems, live_elems) = (
            elements_all(doc, obj, Some(anchor)),
            elements_all(doc, obj, None),
        );
        let (mut order, mut live) = (SeqTree::default(), SeqTree::default());
        live.nodes.reserve(live_elems.len());
        let mut live_by_key = HashMap::with_capacity(live_elems.len());
        live.root = live_elems.into_iter().fold(None, |acc, elem| {
            let id = live.push_leaf(elem.width, None);
            if let Some(key) = elem.key {
                live_by_key.insert(key, id);
            }
            live.merge(acc, Some(id))
        });
        order.nodes.reserve(order_elems.len());
        order.root = order.build_chain(
            order_elems
                .into_iter()
                .map(|e| (e.width, e.key.and_then(|k| live_by_key.get(&k).copied()))),
        );
        Self::Identity(Box::new((order, live)))
    }

    /// The replay of an object the replay itself creates: it starts empty
    /// and takes every patch as written.
    pub(super) fn fresh() -> Self {
        Self::Positional
    }

    /// The live place of an insertion at unit `index` of the running
    /// sequence: right after the nearest element before it that is still
    /// live, or the start.
    pub(super) fn insertion(&self, index: usize) -> Live {
        match self {
            Self::Positional => Live {
                element: index,
                unit: index,
            },
            Self::Identity(pair) => {
                let (order, live) = pair.as_ref();
                let Some(live_id) = order.edge_live_in(order.root, 0, order.at(index), true) else {
                    return Live::default();
                };
                let place = live.place_of(live_id);
                let w = live.nodes.get(live_id).map_or(0, |n| n.width);
                Live {
                    element: place.element.saturating_add(1),
                    unit: place.unit.saturating_add(w),
                }
            }
        }
    }

    /// Record `units` units the diff inserts at unit `index`, which the
    /// replay wrote live at `at`, reading their identities back from `obj`.
    pub(super) fn inserted(
        &mut self,
        doc: &AutoCommit,
        obj: &ObjId,
        index: usize,
        at: Live,
        units: usize,
    ) {
        let Self::Identity(pair) = self else {
            return;
        };
        let written = written_widths(doc, obj, at.unit, units);
        if written.is_empty() {
            return;
        }
        let (order, live) = pair.as_mut();
        let (mut live_sub, mut order_sub) = (None, None);
        for (is_live, width) in written {
            let live_id = live.push_leaf(width, None);
            let order_id = order.push_leaf(width, is_live.then_some(live_id));
            live_sub = live.merge(live_sub, Some(live_id));
            order_sub = order.merge(order_sub, Some(order_id));
        }
        let element = order.at(index);
        order.insert_subtree(element, order_sub);
        live.insert_subtree(at.element.min(live.stats(live.root).0), live_sub);
    }

    /// Record `count` list elements the diff inserts at `index` that the
    /// replay does not write.
    pub(super) fn skipped_insert(&mut self, index: usize, count: usize) {
        let Self::Identity(pair) = self else {
            return;
        };
        let order = &mut pair.0;
        let element = order.at(index);
        let sub = order.build_chain(std::iter::repeat_n((1, None), count));
        order.insert_subtree(element, sub);
    }

    /// Record `length` units the diff deletes at unit `index` that the
    /// replay keeps live.
    pub(super) fn skipped_delete(&mut self, index: usize, length: usize) {
        let Self::Identity(pair) = self else {
            return;
        };
        let order = &mut pair.0;
        let start = order.at(index);
        order.remove_range(start, order.at(index.saturating_add(length)).max(start));
    }

    /// Take `length` units at unit `index` out of the running sequence,
    /// returning the live runs they covered — each as its first live place
    /// and its width in units — last first, so deleting them in turn keeps
    /// the places still to come valid. Elements already gone from the live
    /// document are simply dropped. The caller deletes the runs; they are
    /// already gone from the replay's view of the live sequence.
    pub(super) fn delete(&mut self, index: usize, length: usize) -> Vec<(Live, usize)> {
        let Self::Identity(pair) = self else {
            return vec![(
                Live {
                    element: index,
                    unit: index,
                },
                length,
            )];
        };
        let (order, live) = pair.as_mut();
        let start = order.at(index);
        let removed = order.remove_range(start, order.at(index.saturating_add(length)).max(start));
        let mut live_ids = Vec::new();
        order.collect_live(removed, &mut live_ids);
        // Contiguous live elements delete as one run.
        let mut runs: Vec<(Live, usize, usize)> = Vec::new();
        for live_id in live_ids {
            let place = live.place_of(live_id);
            let width = live.nodes.get(live_id).map_or(0, |n| n.width);
            match runs.last_mut() {
                Some((first, count, units))
                    if first.element.saturating_add(*count) == place.element =>
                {
                    *count = count.saturating_add(1);
                    *units = units.saturating_add(width);
                }
                _ => runs.push((place, 1, width)),
            }
        }
        runs.into_iter()
            .rev()
            .map(|(first, count, units)| {
                let end = first
                    .element
                    .saturating_add(count)
                    .min(live.stats(live.root).0);
                live.remove_range(first.element, end);
                (first, units)
            })
            .collect()
    }

    /// Where the element at unit `index` of the running sequence is live,
    /// if it still is.
    pub(super) fn element(&self, index: usize) -> Option<Live> {
        match self {
            Self::Positional => Some(Live {
                element: index,
                unit: index,
            }),
            Self::Identity(pair) => {
                let (order, live) = pair.as_ref();
                let live_id = order
                    .nodes
                    .get(order.node_at_pos(order.at(index))?)?
                    .live_node?;
                Some(live.place_of(live_id))
            }
        }
    }

    /// The element at unit `index` of the running sequence was overwritten
    /// live at `at`: follow it to its new identity.
    pub(super) fn replaced(&mut self, doc: &AutoCommit, obj: &ObjId, index: usize, at: Live) {
        let Self::Identity(pair) = self else {
            return;
        };
        let (order, live) = pair.as_mut();
        if let Some(order_id) = order.node_at_pos(order.at(index)) {
            let paired = doc
                .get(obj, at.unit)
                .ok()
                .flatten()
                .and_then(|_| live.node_at_pos(at.element));
            order.set_live_node(order_id, paired);
        }
    }

    /// The live unit range the running sequence's units `[start, end)`
    /// cover: from the first of their elements still live to the end of
    /// the last. `None` when none is.
    pub(super) fn span(&self, start: usize, end: usize) -> Option<(usize, usize)> {
        let Self::Identity(pair) = self else {
            return Some((start, end));
        };
        let (order, live) = pair.as_ref();
        let (from, to) = (order.at(start), order.at(end));
        if from >= to {
            return None;
        }
        let first = order.edge_live_in(order.root, from, to, false)?;
        let last = order.edge_live_in(order.root, from, to, true)?;
        let w = live.nodes.get(last).map_or(0, |n| n.width);
        Some((
            live.place_of(first).unit,
            live.place_of(last).unit.saturating_add(w),
        ))
    }
}

/// The sequence objects a patch stream edits in place — lists and text it
/// does not itself recreate — each with its replay state, read before the
/// replay writes anything.
pub(super) fn prepare(
    doc: &AutoCommit,
    patches: &[(automerge::Patch, bool)],
    anchor: &[ChangeHash],
) -> HashMap<ObjId, SequenceReplay> {
    use automerge::PatchAction;
    let mut recreated: HashSet<&ObjId> = HashSet::new();
    // Each edited object, and whether any of its patches is skipped.
    let mut edited: HashMap<&ObjId, bool> = HashMap::new();
    for (patch, apply) in patches {
        match &patch.action {
            PatchAction::PutMap { value, .. } | PatchAction::PutSeq { value, .. } => {
                if matches!(value.0, Value::Object(_)) {
                    recreated.insert(&value.1);
                }
            }
            PatchAction::Insert { values, .. } => {
                recreated.extend(
                    values
                        .iter()
                        .filter(|(value, _, _)| matches!(value, Value::Object(_)))
                        .map(|(_, id, _)| id),
                );
            }
            _ => {}
        }
        *edited.entry(&patch.obj).or_default() |= !apply;
    }
    edited
        .into_iter()
        .filter(|(obj, _)| !recreated.contains(obj))
        .filter(|(obj, _)| matches!(doc.object_type(obj), Ok(ObjType::List | ObjType::Text)))
        .map(|(obj, skips)| (obj.clone(), SequenceReplay::new(doc, obj, anchor, skips)))
        .collect()
}
