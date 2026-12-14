//! A workspace's shared desktop as one Automerge record, entry by entry.
//! Every workspace, strip and window is its own map under its id, holding who
//! made it, so concurrent changes to different entries merge and a page that
//! reconnects with an old desktop writes only the entries it changed itself. A
//! strip holds its window groups, and a group the order of its windows: putting
//! a window into a strip writes inside that strip, so taking back the change that
//! made the strip leaves it in place while it holds what another person put in
//! it: an undo keeps a map somebody wrote inside since. Who may change which
//! entry is [`crate::ownership`]'s rule.
//! ```text
//! workspaces: { <id>: { order: f64, workspace: <map, no strips>, layout? } }
//! strips:     { <id>: { workspace: <id>, order: f64, name, author?,
//!                       groups: { <id>: { order: f64, place?, float?, windows: { <id>: f64 } } } } }
//! windows:    { <id>: { tab: <map>, author?, record?, item?, opened_by?, state? } }
//! ```
//! A workspace, a window and a place are maps of their own fields, not one blob of
//! text each, so two people editing different fields of the same one keep both
//! changes. What only one device decides (focus, widths, maximization) is never
//! written, and [`read`] tolerates what concurrency leaves behind, so nothing
//! anyone opened vanishes.

use std::collections::{BTreeMap, HashMap, HashSet};
use tilo_automerge::json;
use tilo_sort::CompactSort as _;

use automerge::transaction::Transactable;
use automerge::{AutoCommit, ChangeHash, ObjId, ObjType, ROOT, ReadDoc, ScalarValue, Value};

use crate::ids::{GroupId, StripId, TabId, WorkspaceId};
use crate::layout::{CanvasPlace, FloatPlace, LayoutKind, WorkspaceLayout};
use crate::layout::{Strip, Tab, WindowGroup};
use crate::ownership::SharedDesktop;
use crate::tree::Layout;
use crate::tree::Workspace;
use crate::width::WindowWidth;

const WORKSPACES: &str = "workspaces";
const STRIPS: &str = "strips";
const GROUPS: &str = "groups";
const WINDOWS: &str = "windows";
const ORDER: &str = "order";
const WORKSPACE: &str = "workspace";
const STRIP: &str = "strip";
const GROUP: &str = "group";
const NAME: &str = "name";
const AUTHOR: &str = "author";
const TAB: &str = "tab";
const RECORD: &str = "record";
/// The item the window was opened on (a conversation a send landed in), which is
/// not the view its tab shows: a place's view is what the canvas draws.
const ITEM: &str = "item";
const KIND: &str = "kind";
const PLACE: &str = "place";
const FLOAT: &str = "float";
/// The agent run that opened a window ([`crate::ownership::OpenedBy`]). No
/// writer deletes it: it goes with its window's entry.
const OPENED_BY: &str = "opened_by";
/// A window's own state, sealed to its readers ([`crate::window_state`]). No writer of the
/// layout knows it: only [`put_window_state`] writes it, and it goes with its window's entry.
const STATE: &str = "state";

/// A document read now or as of some heads.
struct At<'a, D: ReadDoc> {
    doc: &'a D,
    heads: Option<&'a [ChangeHash]>,
}

impl<D: ReadDoc> At<'_, D> {
    fn get(&self, obj: &ObjId, key: impl Into<automerge::Prop>) -> Option<(Value<'_>, ObjId)> {
        match self.heads {
            Some(heads) => self.doc.get_at(obj, key, heads),
            None => self.doc.get(obj, key),
        }
        .ok()
        .flatten()
    }

    /// Every map at `ROOT[key]`: the winner first, then concurrent losers.
    fn containers(&self, key: &str) -> Vec<ObjId> {
        match self.heads {
            Some(heads) => self.doc.get_all_at(ROOT, key, heads),
            None => self.doc.get_all(ROOT, key),
        }
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(value, id)| matches!(value, Value::Object(ObjType::Map)).then_some(id))
        .collect()
    }

    fn keys(&self, obj: &ObjId) -> Vec<String> {
        match self.heads {
            Some(heads) => self.doc.keys_at(obj, heads).collect(),
            None => self.doc.keys(obj).collect(),
        }
    }

    fn text(&self, obj: &ObjId, key: &str) -> Option<String> {
        match self.get(obj, key)? {
            (Value::Scalar(scalar), _) => match scalar.as_ref() {
                ScalarValue::Str(text) => Some(text.to_string()),
                _ => None,
            },
            _ => None,
        }
    }

    /// The JSON value at `key`, whole: a field that is a map of its own.
    fn json(&self, obj: &ObjId, key: &str) -> Option<serde_json::Value> {
        let (value, id) = self.get(obj, key)?;
        match (&value, self.heads) {
            (Value::Object(_), Some(heads)) => json::read_at(self.doc, &id, heads, None).ok(),
            (Value::Object(_), None) => json::read_value(self.doc, &value, &id).ok(),
            (Value::Scalar(scalar), _) => json::scalar_json(scalar).ok(),
        }
    }

    fn number(&self, obj: &ObjId, key: &str) -> Option<f64> {
        match self.get(obj, key)? {
            (Value::Scalar(scalar), _) => match scalar.as_ref() {
                ScalarValue::F64(value) => Some(*value),
                _ => None,
            },
            _ => None,
        }
    }

    /// Every entry of the containers at `ROOT[key]`, each id once: the
    /// entry's map, in whichever container holds it first, and whether it was
    /// written blind: held by a container concurrent with the winning one. Only a document
    /// that did not hold the workspace's record yet makes a container of its
    /// own, so what such a container holds was written without seeing the
    /// workspace's desktop.
    fn placed_entries(&self, key: &str) -> BTreeMap<String, (ObjId, bool)> {
        let mut entries = BTreeMap::new();
        for (index, container) in self.containers(key).into_iter().enumerate() {
            for id in self.keys(&container) {
                if entries.contains_key(&id) {
                    continue;
                }
                if let Some((Value::Object(ObjType::Map), entry)) = self.get(&container, &id) {
                    entries.insert(id, (entry, index > 0));
                }
            }
        }
        entries
    }

    /// What each of `parents` holds in its map `key`, in turn: a group a strip holds is a map of
    /// its own, a window a group holds is its order. An id two writers placed at once is listed
    /// under each parent that holds it.
    fn placed(&self, parents: impl IntoIterator<Item = (u64, ObjId)>, key: &str) -> Vec<Placed> {
        let mut out = Vec::new();
        for (parent, obj) in parents {
            let Some((Value::Object(ObjType::Map), within)) = self.get(&obj, key) else {
                continue;
            };
            for name in self.keys(&within) {
                let Ok(id) = name.parse::<u64>() else {
                    continue;
                };
                let (order, obj) = match self.get(&within, name.as_str()) {
                    Some((Value::Object(ObjType::Map), entry)) => {
                        (self.number(&entry, ORDER), Some(entry))
                    }
                    Some((Value::Scalar(scalar), _)) => match scalar.as_ref() {
                        ScalarValue::F64(order) => (Some(*order), None),
                        _ => (None, None),
                    },
                    _ => continue,
                };
                out.push(Placed {
                    parent,
                    id,
                    within: within.clone(),
                    obj,
                    order,
                });
            }
        }
        out
    }
}

/// An entry kept inside its parent's map ([`At::placed`]).
struct Placed {
    parent: u64,
    id: u64,
    /// The map it is kept in.
    within: ObjId,
    /// Its own map, for a group.
    obj: Option<ObjId>,
    order: Option<f64>,
}

// Through `serde_json::Value`, the input `Layout::from_json` reads: one
// copy of the workspace and window deserializers serves both. Not generic, so
// every reader of the record shares these instead of instantiating its own.
fn workspace_from(value: serde_json::Value) -> Option<Workspace> {
    serde_json::from_value(value).ok()
}

fn tab_from(value: serde_json::Value) -> Option<Tab> {
    serde_json::from_value(value).ok()
}

fn sorted<K: Ord, T>(mut items: Vec<(f64, K, T)>) -> Vec<T> {
    items.compact_sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    items.into_iter().map(|(_, _, item)| item).collect()
}

/// What a record holds, read entry by entry and not yet put together.
#[derive(Default)]
struct Parts {
    authors: BTreeMap<u64, String>,
    opened_by: BTreeMap<TabId, crate::ownership::OpenedBy>,
    records: Vec<(TabId, String)>,
    /// The item each window was opened on, by tab.
    items: Vec<(TabId, String)>,
    workspaces: Vec<Workspace>,
    strips: HashMap<Option<WorkspaceId>, Vec<(f64, u64, Strip)>>,
    /// Groups by the strip that holds them.
    groups: HashMap<u64, Vec<(f64, u64, GroupId)>>,
    /// Windows by the group that holds them.
    windows: HashMap<u64, Vec<(f64, u64, Tab)>>,
    /// Windows no group holds: one moved into a group that was closed at the same time.
    loose: Vec<(u64, Tab)>,
    /// Where groups stand on their workspace's canvas.
    places: HashMap<GroupId, CanvasPlace>,
    /// Which of those groups float, and where.
    floats: HashMap<GroupId, FloatPlace>,
    /// Strips written blind ([`At::placed_entries`]).
    blind: HashSet<u64>,
}

/// `items` with every blind one that shares its name with another folded
/// into that one: the first not blind of that name, else the first of it.
/// Returns what is kept, and where each folded id went.
fn fold<T>(
    items: Vec<T>,
    blind: &HashSet<u64>,
    key: impl Fn(&T) -> (u64, &str),
) -> (Vec<T>, HashMap<u64, u64>) {
    let into = |name: &str| {
        let named = || items.iter().map(&key).filter(move |(_, n)| *n == name);
        named()
            .find(|(id, _)| !blind.contains(id))
            .or_else(|| named().next())
            .map(|(id, _)| id)
    };
    let mut folded = HashMap::new();
    let mut keep = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let (id, name) = key(item);
        match into(name) {
            Some(target) if target != id && blind.contains(&id) => {
                folded.insert(id, target);
            }
            _ => keep.push(index),
        }
    }
    let kept = items
        .into_iter()
        .enumerate()
        .filter(|(index, _)| keep.contains(index))
        .map(|(_, item)| item)
        .collect();
    (kept, folded)
}

impl Parts {
    fn of(held: Levels<HeldEntry>) -> Self {
        let mut parts = Self::default();
        let mut workspaces = Vec::new();
        for (id, held) in held.workspaces {
            let entry = held.entry;
            let Some(mut workspace) = entry.json(WORKSPACE).and_then(workspace_from) else {
                continue;
            };
            workspace.strips.clear();
            workspace.layout = WorkspaceLayout {
                kind: entry
                    .text(KIND)
                    .map_or(LayoutKind::Strips, LayoutKind::parse),
                places: BTreeMap::new(),
                floats: BTreeMap::new(),
            };
            workspaces.push((entry.order(), id, workspace));
        }
        parts.workspaces = sorted(workspaces);
        for (id, held) in held.strips {
            if held.blind {
                parts.blind.insert(id);
            }
            let entry = held.entry;
            if let Some(author) = entry.text(AUTHOR) {
                parts.authors.insert(id, author.to_owned());
            }
            let strip = Strip::new(StripId(id), entry.text(NAME).unwrap_or_default());
            let workspace = entry.text(WORKSPACE).and_then(WorkspaceId::parse);
            let strips = parts.strips.entry(workspace).or_default();
            strips.push((entry.order(), id, strip));
        }
        for (id, held) in held.groups {
            let entry = held.entry;
            let place = entry
                .json(PLACE)
                .and_then(|value| serde_json::from_value(value).ok());
            if let Some(place) = place.map(|place: CanvasPlace| place.window()) {
                // A window's place is a window's size, whoever wrote a smaller one.
                parts.places.insert(id, place);
            }
            let float = entry
                .json(FLOAT)
                .and_then(|value| serde_json::from_value(value).ok());
            if let Some(float) = float {
                parts.floats.insert(id, float);
            }
            if let Some((_, strip)) = entry.parent {
                parts
                    .groups
                    .entry(strip)
                    .or_default()
                    .push((entry.order(), id, id));
            }
        }
        for (id, held) in held.windows {
            let entry = held.entry;
            let Some(mut tab) = entry.json(TAB).and_then(tab_from) else {
                continue;
            };
            tab.id = id;
            if let Some(author) = entry.text(AUTHOR) {
                parts.authors.insert(id, author.to_owned());
            }
            if let Some(record) = entry.text(RECORD) {
                parts.records.push((id, record.to_owned()));
            }
            if let Some(item) = entry.text(ITEM) {
                parts.items.push((id, item.to_owned()));
            }
            let opened = entry
                .json(OPENED_BY)
                .and_then(|value| serde_json::from_value(value).ok());
            if let Some(opened) = opened {
                parts.opened_by.insert(id, opened);
            }
            match entry.parent {
                Some((_, group)) => {
                    let windows = parts.windows.entry(group).or_default();
                    windows.push((entry.order(), id, tab));
                }
                None => parts.loose.push((id, tab)),
            }
        }
        parts
    }

    /// Put the parts together, adopting what lost its parent meanwhile
    /// into the first workspace or strip.
    ///
    /// A page that publishes before the workspace's desktop reached it writes
    /// its own fresh "Main" strip into a map of its own, concurrent with the
    /// workspace's. A strip written blind like that folds into the one of its
    /// name the workspace has, and what it held moves there.
    fn assemble(mut self) -> Option<SharedDesktop> {
        let first_workspace = self.workspaces.first()?.id();
        let held: Vec<WorkspaceId> = self.workspaces.iter().map(Workspace::id).collect();
        let mut strips: HashMap<WorkspaceId, Vec<(f64, u64, Strip)>> = HashMap::new();
        for (parent, list) in self.strips.drain() {
            let parent = parent
                .filter(|id| held.contains(id))
                .unwrap_or(first_workspace);
            strips.entry(parent).or_default().extend(list);
        }
        let mut folded_strips = HashMap::new();
        for workspace in &mut self.workspaces {
            let list = sorted(strips.remove(&workspace.id()).unwrap_or_default());
            let (list, folded) = fold(list, &self.blind, |s| (s.id.0, s.name.as_str()));
            workspace.strips = list;
            folded_strips.extend(folded);
        }
        let mut groups: HashMap<u64, Vec<(f64, u64, GroupId)>> = HashMap::new();
        for (parent, list) in self.groups.drain() {
            let parent = folded_strips.get(&parent).copied().unwrap_or(parent);
            groups.entry(parent).or_default().extend(list);
        }
        let first_strip = self
            .workspaces
            .iter()
            .find_map(|w| w.strips.first())
            .map(|s| s.id.0);
        if let Some(first_strip) = first_strip {
            for (id, tab) in std::mem::take(&mut self.loose) {
                // A window no group holds stays, in a group of its own.
                groups
                    .entry(first_strip)
                    .or_default()
                    .push((f64::MAX, id, id));
                self.windows.entry(id).or_default().push((0.0, id, tab));
            }
            for strip in self.workspaces.iter_mut().flat_map(|w| w.strips.iter_mut()) {
                let list = sorted(groups.remove(&strip.id.0).unwrap_or_default());
                strip.window_groups = list
                    .into_iter()
                    .filter_map(|group| {
                        let tabs = sorted(self.windows.remove(&group).unwrap_or_default());
                        let first = tabs.first()?.id;
                        Some(WindowGroup {
                            id: group,
                            tabs,
                            active_tab: first,
                            width: WindowWidth::Normal,
                            maximized: false,
                            focus_history: Vec::new(),
                        })
                    })
                    .collect();
            }
        }
        for workspace in &mut self.workspaces {
            let groups: Vec<GroupId> = workspace
                .strips
                .iter()
                .flat_map(|strip| &strip.window_groups)
                .map(|group| group.id)
                .collect();
            for group in groups {
                if let Some(place) = self.places.get(&group) {
                    workspace.layout.places.insert(group, *place);
                }
                if let Some(float) = self.floats.get(&group) {
                    workspace.layout.floats.insert(group, *float);
                }
            }
        }
        self.records.compact_sort();
        self.items.compact_sort();
        Some(SharedDesktop {
            tree: Layout {
                workspaces: self.workspaces,
                active: first_workspace,
                ..Layout::default()
            },
            records: self.records,
            items: self.items,
            authors: self.authors,
            opened_by: self.opened_by,
        })
    }
}

/// The shared desktop `doc` holds, now (`None`) or as of `heads`; `None`
/// when it holds no workspace there.
#[must_use]
pub fn read(doc: &AutoCommit, heads: Option<&[ChangeHash]>) -> Option<SharedDesktop> {
    let mut desktop = read_as_kept(doc, heads)?;
    leave_out_private(&mut desktop);
    Some(desktop)
}

/// A person's own windows never appear here. A page has a place on the layout, but
/// its title, record and opening target belong to the window on its own device. Do
/// this on a read too, so older sessions' layouts cannot reveal a site to a viewer.
fn leave_out_private(desktop: &mut SharedDesktop) -> HashSet<TabId> {
    crate::personal::leave_out(desktop);
    let pages: HashSet<_> = desktop
        .tree
        .workspaces
        .iter_mut()
        .flat_map(device::page_placeholders)
        .collect();
    if !pages.is_empty() {
        desktop.records.retain(|(tab, _)| !pages.contains(tab));
        desktop.items.retain(|(tab, _)| !pages.contains(tab));
    }
    pages
}

/// The layout `doc` holds, every window as kept, a person's own windows included: for the copy of a
/// layout no workspace shares, which is that person's alone. A workspace's layout is read with
/// [`read`].
#[must_use]
pub fn read_as_kept(doc: &AutoCommit, heads: Option<&[ChangeHash]>) -> Option<SharedDesktop> {
    // The shape is the one the record had then: a desktop read as the change that made the
    // record the layout's document found it is still the record written entry by entry.
    let layout = match heads {
        Some(heads) => crate::desktop_doc::held_at(doc, heads),
        None => crate::desktop_doc::holds(doc),
    };
    let desktop = if layout {
        layout_of(doc, heads)?
    } else {
        Parts::of(held(doc, heads)).assemble()?
    };
    Some(desktop)
}

/// The layout the layout's own document ([`crate::desktop_doc`]) holds at
/// `heads`, as [`read`] gives a record: read with the document's own reader,
/// so a record that became the layout's document loses nothing of the layout.
///
/// A workspace's record is the record this module writes until a layout kept as one
/// document is published over it, and every change after that builds on the
/// document.
fn layout_of(doc: &AutoCommit, heads: Option<&[ChangeHash]>) -> Option<SharedDesktop> {
    let layout_doc = match heads {
        Some(heads) => as_of(doc, heads),
        None => doc.clone(),
    };
    let mut tree = Layout::default();
    crate::desktop_doc::rebuild(&layout_doc, &mut tree);
    if tree.workspaces.is_empty() {
        return None;
    }
    Some(SharedDesktop {
        tree,
        records: crate::desktop_doc::records(&layout_doc),
        items: crate::desktop_doc::items(&layout_doc),
        authors: crate::desktop_doc::window_authors(&layout_doc),
        opened_by: crate::desktop_doc::opened_by(&layout_doc),
    })
}

/// The sealed state ([`crate::window_state`]) each window's entry holds, now (`None`) or as of
/// `heads`, as its text.
pub(crate) fn window_states(
    doc: &AutoCommit,
    heads: Option<&[ChangeHash]>,
) -> BTreeMap<TabId, String> {
    let at = At { doc, heads };
    at.placed_entries(WINDOWS)
        .into_iter()
        .filter_map(|(id, (entry, _))| Some((id.parse().ok()?, at.text(&entry, STATE)?)))
        .collect()
}

/// Write `state` as the sealed state of window `tab`'s entry, or take it out (`None`). Whether
/// it changed the entry; `None` when the record holds no entry for the window.
///
/// # Errors
/// The document refused a write.
pub(crate) fn put_window_state(
    doc: &mut AutoCommit,
    tab: TabId,
    state: Option<&str>,
) -> Result<Option<bool>, automerge::AutomergeError> {
    let at = At {
        doc: &*doc,
        heads: None,
    };
    let Some((entry, _)) = at.placed_entries(WINDOWS).remove(&tab.to_string()) else {
        return Ok(None);
    };
    if at.text(&entry, STATE).as_deref() == state {
        return Ok(Some(false));
    }
    match state {
        Some(state) => doc.put(&entry, STATE, state)?,
        None => doc.delete(&entry, STATE)?,
    }
    Ok(Some(true))
}

/// `doc`'s changes up to `heads` as a document of their own, so that the
/// layout's own reader can read the layout as it was then.
fn as_of(doc: &AutoCommit, heads: &[ChangeHash]) -> AutoCommit {
    let mut wanted: Vec<automerge::Change> = Vec::new();
    let mut pending: Vec<ChangeHash> = heads.to_vec();
    let mut seen: HashSet<ChangeHash> = HashSet::new();
    while let Some(hash) = pending.pop() {
        if !seen.insert(hash) {
            continue;
        }
        let Some(change) = doc.get_change_by_hash(&hash) else {
            continue;
        };
        pending.extend(change.deps().iter().copied());
        wanted.push(change);
    }
    let mut out = AutoCommit::new();
    let _ = tilo_automerge::ApplyIncoming::apply_incoming(&mut out, wanted);
    out
}

/// What a field of an entry holds: text of its own, or a value made of
/// fields of its own (a workspace, a window, a place on the canvas).
#[derive(Clone, Debug, PartialEq)]
enum Field {
    Text(String),
    Json(serde_json::Value),
}

/// One entry as written: its parent and order, and its fields.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    parent: Option<(&'static str, u64)>,
    order: f64,
    fields: Vec<(&'static str, Field)>,
}

impl Entry {
    /// Its order, where one is kept.
    fn order(&self) -> f64 {
        if self.order.is_nan() { 0.0 } else { self.order }
    }

    fn text(&self, key: &str) -> Option<&str> {
        self.fields.iter().find_map(|(field, value)| match value {
            Field::Text(text) if *field == key => Some(text.as_str()),
            _ => None,
        })
    }

    fn json(&self, key: &str) -> Option<serde_json::Value> {
        self.fields.iter().find_map(|(field, value)| match value {
            Field::Json(value) if *field == key => Some(value.clone()),
            _ => None,
        })
    }
}

/// `n` as an order step.
fn float(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// The positions of the longest strictly rising run among `values`
/// (ignoring the missing ones).
fn rising(values: &[Option<f64>]) -> Vec<usize> {
    // tails[k]: the position ending the best run of length k + 1.
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; values.len()];
    let value_at = |index: usize| values.get(index).copied().flatten().unwrap_or(f64::MIN);
    for (index, value) in values.iter().enumerate() {
        let Some(value) = value else { continue };
        let at = tails.partition_point(|&t| value_at(t) < *value);
        if let Some(entry) = previous.get_mut(index) {
            *entry = at
                .checked_sub(1)
                .and_then(|before| tails.get(before).copied());
        }
        match tails.get_mut(at) {
            Some(tail) => *tail = index,
            None => tails.push(index),
        }
    }
    let mut run = Vec::new();
    let mut cursor = tails.last().copied();
    while let Some(index) = cursor {
        run.push(index);
        cursor = previous.get(index).copied().flatten();
    }
    run.reverse();
    run
}

/// Orders for `ids`, in order, keeping each `held` order that still rises
/// (the longest run of them that does) and placing the rest between their
/// neighbours: a move writes only what moved.
fn orders<K: Eq + std::hash::Hash>(ids: &[K], held: &HashMap<K, f64>) -> Vec<f64> {
    let values: Vec<Option<f64>> = ids.iter().map(|id| held.get(id).copied()).collect();
    let kept = rising(&values);
    let mut out: Vec<Option<f64>> = values
        .iter()
        .enumerate()
        .map(|(index, value)| value.filter(|_| kept.contains(&index)))
        .collect();
    // Fill each run of gaps evenly between the kept orders around it.
    let mut start = 0;
    while start < out.len() {
        if out.get(start).copied().flatten().is_some() {
            start = start.saturating_add(1);
            continue;
        }
        let end = (start..out.len())
            .find(|&i| out.get(i).copied().flatten().is_some())
            .unwrap_or(out.len());
        let before = start
            .checked_sub(1)
            .and_then(|i| out.get(i).copied().flatten());
        let after = out.get(end).copied().flatten();
        let count = float(end.saturating_sub(start));
        let (low, high) = match (before, after) {
            (Some(low), Some(high)) => (low, high),
            (Some(low), None) => (low, low + count + 1.0),
            (None, Some(high)) => (high - count - 1.0, high),
            (None, None) => (0.0, count + 1.0),
        };
        let step = (high - low) / (count + 1.0);
        for (offset, entry) in out
            .iter_mut()
            .skip(start)
            .take(end.saturating_sub(start))
            .enumerate()
        {
            *entry = Some(low + step * (float(offset) + 1.0));
        }
        start = end;
    }
    out.into_iter().map(|order| order.unwrap_or(0.0)).collect()
}

/// The entries of each kind a desktop is written as, or a document holds.
struct Levels<T> {
    workspaces: BTreeMap<WorkspaceId, T>,
    strips: BTreeMap<u64, T>,
    groups: BTreeMap<u64, T>,
    windows: BTreeMap<u64, T>,
    /// Second copies of a group or a window placed twice at once, by the map each is in.
    twice: Vec<(ObjId, u64)>,
}

impl<T> Default for Levels<T> {
    fn default() -> Self {
        Self {
            workspaces: BTreeMap::new(),
            strips: BTreeMap::new(),
            groups: BTreeMap::new(),
            windows: BTreeMap::new(),
            twice: Vec::new(),
        }
    }
}

/// Keep the immutable bindings of page windows opened by an earlier shell. New
/// windows publish only a placeholder and never add a record binding.
fn write_layout(doc: &mut AutoCommit, shared: &mut SharedDesktop, pages: &HashSet<TabId>) -> bool {
    if !pages.is_empty() {
        shared.records.extend(
            crate::desktop_doc::records(doc)
                .into_iter()
                .filter(|(tab, _)| pages.contains(tab)),
        );
    }
    let wrote = crate::desktop_doc::write_shared(
        doc,
        &shared.tree,
        &shared.records,
        &shared.items,
        &shared.authors,
    );
    crate::desktop_doc::note_opened_by(doc, &shared.opened_by) || wrote
}

/// Write `desktop` into `doc`, changing only the entries that differ from
/// what `doc` holds: an unchanged desktop writes nothing. Returns whether it
/// changed anything.
///
/// # Errors
/// The document refused a write.
pub fn write(
    doc: &mut AutoCommit,
    desktop: &SharedDesktop,
) -> Result<bool, automerge::AutomergeError> {
    // A person's own windows stay on their layout ([`crate::personal`]), and one the record holds
    // from an older build is taken out.
    let mut shared = desktop.clone();
    let pages = leave_out_private(&mut shared);
    // A record already bound by an older session is immutable while its window
    // exists ([`crate::ownership::rebound_windows`]). Keep exactly that old binding,
    // unseen by readers, for both shapes of the layout document.
    // A record that became the layout's own document
    // ([`crate::desktop_doc`]) keeps the same layout, so a writer that knows
    // only this shape — a build from before the layout was one document —
    // writes into it rather than beside it.
    if crate::desktop_doc::holds(doc) {
        return Ok(write_layout(doc, &mut shared, &pages));
    }
    let held = held(doc, None);
    shared.records.extend(pages.into_iter().filter_map(|tab| {
        let record = held.windows.get(&tab)?.entry.text(RECORD)?;
        Some((tab, record.to_owned()))
    }));
    let want = wanted(&shared, &held);
    let ops = doc.pending_ops();
    // What leaves a group or a strip that stays is taken out first, while every map still stands.
    for (within, id) in &held.twice {
        doc.delete(within, id.to_string())?;
    }
    let stays = |held: &HeldEntry, want: &BTreeMap<u64, Entry>, id: &u64| {
        want.get(id)
            .is_some_and(|want| want.parent == held.entry.parent)
    };
    let groups_staying: HashSet<u64> = held
        .groups
        .iter()
        .filter(|(id, group)| stays(group, &want.groups, id))
        .map(|(id, _)| *id)
        .collect();
    for (id, group) in &held.groups {
        let strip_stays = group
            .entry
            .parent
            .is_some_and(|(_, strip)| want.strips.contains_key(&strip));
        if !groups_staying.contains(id) && strip_stays {
            delete_within(doc, group, *id)?;
        }
    }
    for (id, window) in &held.windows {
        let group_stays = window
            .entry
            .parent
            .is_some_and(|(_, group)| groups_staying.contains(&group));
        if group_stays && !stays(window, &want.windows, id) {
            delete_within(doc, window, *id)?;
        }
    }
    reconcile(
        doc,
        WORKSPACES,
        &held.workspaces,
        &want.workspaces,
        Keeps::Both,
    )?;
    let strips = reconcile(doc, STRIPS, &held.strips, &want.strips, Keeps::Both)?;
    let mut group_windows = HashMap::new();
    for (id, entry) in &want.groups {
        let Some(strip) = entry.parent.and_then(|(_, strip)| strips.get(&strip)) else {
            continue;
        };
        let held_here = held.groups.get(id).filter(|_| groups_staying.contains(id));
        let obj = if let Some(group) = held_here {
            group.obj.clone()
        } else {
            let within = map_at(doc, strip, GROUPS)?;
            let obj = doc.put_object(&within, id.to_string(), ObjType::Map)?;
            doc.put_object(&obj, WINDOWS, ObjType::Map)?;
            obj
        };
        update(
            doc,
            &obj,
            held_here.map(|group| &group.entry),
            entry,
            Keeps::Order,
        )?;
        group_windows.insert(*id, map_at(doc, &obj, WINDOWS)?);
    }
    reconcile(doc, WINDOWS, &held.windows, &want.windows, Keeps::Neither)?;
    for (id, entry) in &want.windows {
        let Some(within) = entry
            .parent
            .and_then(|(_, group)| group_windows.get(&group))
        else {
            continue;
        };
        let placed = held.windows.get(id).is_some_and(|window| {
            window.entry.parent == entry.parent
                && window.entry.order.to_bits() == entry.order.to_bits()
                && entry
                    .parent
                    .is_some_and(|(_, group)| groups_staying.contains(&group))
        });
        if !placed {
            doc.put(within, id.to_string(), entry.order)?;
        }
    }
    Ok(doc.pending_ops() > ops)
}

/// Take `held`, kept as `id` in its parent's map, out of that map.
fn delete_within(
    doc: &mut AutoCommit,
    held: &HeldEntry,
    id: u64,
) -> Result<(), automerge::AutomergeError> {
    match &held.within {
        Some(within) => doc.delete(within, id.to_string()),
        None => Ok(()),
    }
}

/// The map at `obj[key]`, stood up where `obj` holds none.
fn map_at(
    doc: &mut AutoCommit,
    obj: &ObjId,
    key: &'static str,
) -> Result<ObjId, automerge::AutomergeError> {
    match doc.get(obj, key)? {
        Some((Value::Object(ObjType::Map), map)) => Ok(map),
        _ => doc.put_object(obj, key, ObjType::Map),
    }
}

/// `value` written as the field `key` of `obj`: the document is the only
/// thing that can refuse a value made of JSON.
fn write_json(
    doc: &mut AutoCommit,
    obj: &ObjId,
    key: &'static str,
    value: &serde_json::Value,
) -> Result<(), automerge::AutomergeError> {
    json::write(doc, obj, key, value).map_err(|error| match error {
        json::JsonError::Automerge(error) => error,
        shape @ json::JsonError::Shape { .. } => automerge::AutomergeError::InvalidValueType {
            expected: "a JSON value".to_owned(),
            unexpected: shape.to_string(),
        },
    })
}

/// The held orders of the entries in `level` under `parent`.
fn held_orders<K: Copy + Eq + std::hash::Hash>(
    level: &BTreeMap<K, HeldEntry>,
    parent: Option<u64>,
) -> HashMap<K, f64> {
    level
        .iter()
        .filter(|(_, held)| held.entry.parent.map(|(_, id)| id) == parent)
        .filter(|(_, held)| held.entry.order.is_finite())
        .map(|(id, held)| (*id, held.entry.order))
        .collect()
}

/// Where a window group stands on the canvas and how it floats, as its entry keeps them.
fn group_fields(layout: &WorkspaceLayout, group: u64) -> Vec<(&'static str, Field)> {
    let place = layout
        .place_of(group)
        .and_then(|place| serde_json::to_value(place).ok())
        .map(|place| (PLACE, Field::Json(place)));
    let float = layout
        .float_of(group)
        .and_then(|float| serde_json::to_value(float).ok())
        .map(|float| (FLOAT, Field::Json(float)));
    place.into_iter().chain(float).collect()
}

/// The entries `desktop` is written as, its orders kept from `held`'s.
fn wanted(desktop: &SharedDesktop, held: &Levels<HeldEntry>) -> Levels<Entry> {
    let records: HashMap<u64, &String> = desktop.records.iter().map(|(t, r)| (*t, r)).collect();
    let items: HashMap<u64, &String> = desktop.items.iter().map(|(t, i)| (*t, i)).collect();
    let author = |id: u64| {
        desktop
            .authors
            .get(&id)
            .map(|author| (AUTHOR, Field::Text(author.clone())))
    };
    let mut want = Levels::default();
    let workspaces = &desktop.tree.workspaces;
    let ids: Vec<WorkspaceId> = workspaces.iter().map(Workspace::id).collect();
    let workspace_orders = orders(&ids, &held_orders(&held.workspaces, None));
    for (workspace, order) in workspaces.iter().zip(workspace_orders) {
        let mut bare = workspace.clone();
        bare.strips.clear();
        bare.layout = WorkspaceLayout::default();
        let bare = serde_json::to_value(&bare).unwrap_or_default();
        let mut fields = vec![(WORKSPACE, Field::Json(bare))];
        if workspace.layout.kind != LayoutKind::Strips {
            fields.push((KIND, Field::Text(workspace.layout.kind.as_str().to_owned())));
        }
        want.workspaces.insert(
            workspace.id(),
            Entry {
                parent: None,
                order,
                fields,
            },
        );
        let ids: Vec<u64> = workspace.strips.iter().map(|s| s.id.0).collect();
        let strip_orders = orders(&ids, &held_orders(&held.strips, None));
        for (strip, order) in workspace.strips.iter().zip(strip_orders) {
            let mut fields = vec![
                (WORKSPACE, Field::Text(workspace.id().to_string())),
                (NAME, Field::Text(strip.name.clone())),
            ];
            fields.extend(author(strip.id.0));
            want.strips.insert(
                strip.id.0,
                Entry {
                    parent: None,
                    order,
                    fields,
                },
            );
            let ids: Vec<u64> = strip.window_groups.iter().map(|g| g.id).collect();
            let group_orders = orders(&ids, &held_orders(&held.groups, Some(strip.id.0)));
            for (group, order) in strip.window_groups.iter().zip(group_orders) {
                want.groups.insert(
                    group.id,
                    Entry {
                        parent: Some((STRIP, strip.id.0)),
                        order,
                        fields: group_fields(&workspace.layout, group.id),
                    },
                );
                let ids: Vec<u64> = group.tabs.iter().map(|t| t.id).collect();
                let tab_orders = orders(&ids, &held_orders(&held.windows, Some(group.id)));
                for (tab, order) in group.tabs.iter().zip(tab_orders) {
                    let written = serde_json::to_value(tab).unwrap_or_default();
                    let mut fields = vec![(TAB, Field::Json(written))];
                    fields.extend(author(tab.id));
                    if let Some(record) = records.get(&tab.id) {
                        fields.push((RECORD, Field::Text((*record).clone())));
                    }
                    if let Some(item) = items.get(&tab.id) {
                        fields.push((ITEM, Field::Text((*item).clone())));
                    }
                    if let Some(opened) = desktop
                        .opened_by
                        .get(&tab.id)
                        .and_then(|opened| serde_json::to_value(opened).ok())
                    {
                        fields.push((OPENED_BY, Field::Json(opened)));
                    }
                    let parent = Some((GROUP, group.id));
                    want.windows.insert(
                        tab.id,
                        Entry {
                            parent,
                            order,
                            fields,
                        },
                    );
                }
            }
        }
    }
    want
}

/// An entry a document holds: its map, the map it is kept in when that is its parent's, and what
/// it says.
struct HeldEntry {
    obj: ObjId,
    within: Option<ObjId>,
    /// Written without seeing the workspace's record ([`At::placed_entries`]).
    blind: bool,
    entry: Entry,
}

/// What a field of an entry holds, as the record keeps it.
#[derive(Clone, Copy)]
enum Shape {
    Text,
    Json,
}
use Shape::{Json, Text};

/// Each level's ids are its own kind: a workspace's id, a strip's or a window's number.
fn keyed<K: std::str::FromStr + Ord>(entries: Vec<(String, HeldEntry)>) -> BTreeMap<K, HeldEntry> {
    entries
        .into_iter()
        .filter_map(|(id, held)| Some((id.parse().ok()?, held)))
        .collect()
}

/// What `doc` holds of each kind of entry, by id, now (`None`) or as of `heads`.
fn held(doc: &impl ReadDoc, heads: Option<&[ChangeHash]>) -> Levels<HeldEntry> {
    let at = At { doc, heads };
    let fields_of = |obj: &ObjId, fields: &[(&'static str, Shape)]| {
        fields
            .iter()
            .filter_map(|(field, shape)| {
                let value = match shape {
                    Shape::Text => Field::Text(at.text(obj, field)?),
                    Shape::Json => Field::Json(at.json(obj, field)?),
                };
                Some((*field, value))
            })
            .collect()
    };
    let level = |key: &str, fields: &[(&'static str, Shape)]| {
        at.placed_entries(key)
            .into_iter()
            .map(|(id, (obj, blind))| {
                let entry = Entry {
                    parent: None,
                    order: at.number(&obj, ORDER).unwrap_or(f64::NAN),
                    fields: fields_of(&obj, fields),
                };
                let held = HeldEntry {
                    obj,
                    within: None,
                    blind,
                    entry,
                };
                (id, held)
            })
            .collect::<Vec<_>>()
    };
    let mut held = Levels {
        workspaces: keyed(level(WORKSPACES, &[(WORKSPACE, Json), (KIND, Text)])),
        strips: keyed(level(
            STRIPS,
            &[(WORKSPACE, Text), (NAME, Text), (AUTHOR, Text)],
        )),
        windows: keyed(level(
            WINDOWS,
            &[
                (TAB, Json),
                (AUTHOR, Text),
                (RECORD, Text),
                (ITEM, Text),
                (OPENED_BY, Json),
            ],
        )),
        ..Levels::default()
    };
    let strips = held
        .strips
        .iter()
        .map(|(id, strip)| (*id, strip.obj.clone()));
    for group in at.placed(strips, GROUPS) {
        let Some(obj) = group.obj else { continue };
        if held.groups.contains_key(&group.id) {
            held.twice.push((group.within, group.id));
            continue;
        }
        let entry = Entry {
            parent: Some((STRIP, group.parent)),
            order: group.order.unwrap_or(f64::NAN),
            fields: fields_of(&obj, &[(PLACE, Json), (FLOAT, Json)]),
        };
        let held_group = HeldEntry {
            obj,
            within: Some(group.within),
            blind: false,
            entry,
        };
        held.groups.insert(group.id, held_group);
    }
    let groups = held
        .groups
        .iter()
        .map(|(id, group)| (*id, group.obj.clone()));
    for window in at.placed(groups, WINDOWS) {
        match held.windows.get_mut(&window.id) {
            Some(held) if held.within.is_none() => {
                held.entry.parent = Some((GROUP, window.parent));
                held.entry.order = window.order.unwrap_or(f64::NAN);
                held.within = Some(window.within);
            }
            _ => held.twice.push((window.within, window.id)),
        }
    }
    held
}

/// What of where an entry is its own map keeps.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keeps {
    /// Its parent and its order.
    Both,
    Order,
    /// A window: the group that holds it keeps both.
    Neither,
}

/// Make the entries at `ROOT[key]` exactly `want`, writing only what differs. Returns the map of
/// each.
fn reconcile<K: Copy + Ord + ToString>(
    doc: &mut AutoCommit,
    key: &str,
    held: &BTreeMap<K, HeldEntry>,
    want: &BTreeMap<K, Entry>,
    keeps: Keeps,
) -> Result<BTreeMap<K, ObjId>, automerge::AutomergeError> {
    let containers = At {
        doc: &*doc,
        heads: None,
    }
    .containers(key);
    // Removed entries, from every container that holds them.
    for id in held.keys().filter(|id| !want.contains_key(id)) {
        let name = id.to_string();
        for container in &containers {
            if doc.get(container, name.as_str())?.is_some() {
                doc.delete(container, name.as_str())?;
            }
        }
    }
    let container = match containers.first() {
        Some(container) => container.clone(),
        None if want.is_empty() => return Ok(BTreeMap::new()),
        None => doc.put_object(ROOT, key, ObjType::Map)?,
    };
    let mut objs = BTreeMap::new();
    for (id, entry) in want {
        let before = held.get(id).map(|existing| &existing.entry);
        let obj = if let Some(existing) = held.get(id) {
            existing.obj.clone()
        } else {
            let obj = doc.put_object(&container, id.to_string(), ObjType::Map)?;
            if key == STRIPS {
                // Every group the strip will hold goes into this one map, however many people
                // place one at once.
                doc.put_object(&obj, GROUPS, ObjType::Map)?;
            }
            obj
        };
        update(doc, &obj, before, entry, keeps)?;
        objs.insert(*id, obj);
    }
    Ok(objs)
}

/// Write what of `entry` differs from what `obj` holds (`before`).
fn update(
    doc: &mut AutoCommit,
    obj: &ObjId,
    before: Option<&Entry>,
    entry: &Entry,
    keeps: Keeps,
) -> Result<(), automerge::AutomergeError> {
    if before == Some(entry) {
        return Ok(());
    }
    if keeps == Keeps::Both
        && let Some((field, parent)) = entry.parent
        && before.and_then(|b| b.parent) != Some((field, parent))
    {
        doc.put(obj, field, parent.to_string())?;
    }
    if keeps != Keeps::Neither && before.is_none_or(|b| b.order.to_bits() != entry.order.to_bits())
    {
        doc.put(obj, ORDER, entry.order)?;
    }
    for (field, value) in &entry.fields {
        let same = before.is_some_and(|b| b.fields.iter().any(|(f, v)| f == field && v == value));
        if !same {
            match value {
                Field::Text(text) => doc.put(obj, *field, text.as_str())?,
                Field::Json(value) => write_json(doc, obj, field, value)?,
            }
        }
    }
    for (field, _) in before.map(|b| b.fields.as_slice()).unwrap_or_default() {
        // Who opened a window goes with the window: a writer that does
        // not say it knows nothing of it.
        if *field != OPENED_BY && !entry.fields.iter().any(|(f, _)| f == field) {
            doc.delete(obj, *field)?;
        }
    }
    Ok(())
}

/// The message a change of the record is committed with: an edit of the
/// shared desktop by `person`, who made it. It names its action, as every
/// change a device signs must, and who made it, as the desktop's history
/// tells it ([`change_author`]). Written for `doc`, the record as the change leaves it
/// ([`tilo_actions::ActionContext::entry_in`]).
#[must_use]
pub fn change_message(person: &str, doc: &impl automerge::ReadDoc) -> String {
    tilo_actions::ActionContext::for_resource(
        crate::ownership::DESKTOP_DOCUMENT,
        crate::ownership::DESKTOP_KIND,
        "Desktop",
    )
    .with_invoker(tilo_actions::ActionInvoker::person(person))
    .entry_in(doc)
    .unwrap_or_else(|| {
        tilo_actions::ActionContext::whole_edit_by(&tilo_actions::Acting::person(person), doc)
    })
}

/// `person`'s change of the record as one step of theirs: [`change_message`]'s, with the gesture
/// it is, which also orders it among their steps of other records. A step made while the record
/// could not be written keeps this until it is, and writes [`step_message`] then.
#[must_use]
pub fn step_context(person: &str) -> tilo_actions::ActionContext {
    tilo_actions::ActionContext {
        gesture: Some(tilo_actions::ActionId::new()),
        ..tilo_actions::ActionContext::for_resource(
            crate::ownership::DESKTOP_DOCUMENT,
            crate::ownership::DESKTOP_KIND,
            "Desktop",
        )
        .with_invoker(tilo_actions::ActionInvoker::person(person))
    }
}

/// The message of `step` ([`step_context`]) by `person`, a change of `doc`, the record as the
/// change leaves it.
#[must_use]
pub fn step_message(
    step: &tilo_actions::ActionContext,
    person: &str,
    doc: &impl automerge::ReadDoc,
) -> String {
    step.entry_in(doc).unwrap_or_else(|| {
        tilo_actions::ActionContext::whole_edit_by(&tilo_actions::Acting::person(person), doc)
    })
}

/// `person`'s change of the record that is nobody's step: what it shows, or the layout it was
/// founded on.
#[must_use]
pub fn housekeeping_message(person: &str, doc: &impl automerge::ReadDoc) -> String {
    tilo_actions::ActionContext::default()
        .with_invoker(tilo_actions::ActionInvoker::person(person))
        .with_change(tilo_actions::ChangeKind::Housekeeping)
        .entry_in(doc)
        .unwrap_or_else(|| change_message(person, doc))
}

/// The person who made a change of the record, as its message ([`change_message`])
/// names them.
#[must_use]
pub fn change_author(message: Option<&str>) -> Option<String> {
    tilo_actions::ActionContext::from_change_message(message?)?
        .invoker?
        .acting
        .person_id()
        .filter(|person| !person.is_empty())
        .map(str::to_owned)
}

/// Commit what `doc` holds as one change, by `author` at `time` (seconds since the epoch), so the
/// layout's history says who did it and when. An `action` names what they did, as the change's own
/// entry; without one the change is the author's edit of the layout.
pub fn commit_change(
    doc: &mut AutoCommit,
    author: &str,
    time: i64,
    action: Option<&tilo_actions::ActionContext>,
) {
    let message = action
        .and_then(|action| action.entry_in(&*doc))
        .unwrap_or_else(|| change_message(author, &*doc));
    let message = claiming_renames(doc, &doc.base_heads(), message);
    doc.commit_with(
        automerge::transaction::CommitOptions::default()
            .with_message(message)
            .with_time(time),
    );
}

/// The strips whose name what `doc` holds now gives another than it had at `before`: renamed, not
/// made. A strip `before` lacks is named as it is made, which is no rename.
#[must_use]
pub fn renamed_strips(doc: &AutoCommit, before: &[ChangeHash]) -> Vec<u64> {
    let names = |heads: Option<&[ChangeHash]>| -> HashMap<u64, String> {
        read_as_kept(doc, heads)
            .map(|desktop| {
                desktop
                    .tree
                    .workspaces
                    .iter()
                    .flat_map(|workspace| &workspace.strips)
                    .map(|strip| (strip.id.0, strip.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let (was, is) = (names(Some(before)), names(None));
    let mut renamed: Vec<u64> = is
        .iter()
        .filter(|(id, name)| was.get(*id).is_some_and(|old| old != *name))
        .map(|(id, _)| *id)
        .collect();
    renamed.sort_unstable();
    renamed
}

/// `message`, the history entry the change `doc` holds uncommitted beyond `before` is to be
/// committed with, naming each strip the change renames as the moderation it is
/// ([`crate::ownership::rename_path`]): whoever decides the change decides those claims against
/// its writer's grants, without reading what it wrote. A message that is no entry, or a change
/// that renames nothing, stays as it is.
#[must_use]
pub fn claiming_renames(doc: &AutoCommit, before: &[ChangeHash], message: String) -> String {
    let renamed = renamed_strips(doc, before);
    if renamed.is_empty() {
        return message;
    }
    let Some(mut context) = tilo_actions::ActionContext::from_change_message(&message) else {
        return message;
    };
    if context.resource.is_none() {
        context.resource = Some(tilo_actions::ActionResource {
            id: crate::ownership::DESKTOP_DOCUMENT.into(),
            kind: crate::ownership::DESKTOP_KIND.into(),
            label: "Desktop".into(),
        });
    }
    let mut members: Vec<tilo_actions::Did> = match context.what.take() {
        Some(tilo_actions::Did::Group(group)) if group.distinct.is_empty() => group.members,
        Some(tilo_actions::Did::Group(group)) => group.distinct,
        Some(what) => vec![what],
        None => Vec::new(),
    };
    members.extend(renamed.into_iter().map(|strip| {
        tilo_actions::Did::Edit(tilo_actions::FieldEdit {
            ty: crate::ownership::DESKTOP_KIND.into(),
            field: NAME.into(),
            path: crate::ownership::rename_path(strip),
            op: tilo_actions::EditOp::Set,
            old: None,
            new: None,
            args: std::collections::BTreeMap::new(),
        })
    }));
    context.what = Some(tilo_actions::Did::group(members));
    context.entry_in(doc).unwrap_or(message)
}

pub mod device;
pub mod guard;

#[cfg(test)]
mod tests;
