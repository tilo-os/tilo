//! The live tree of a view: every view call a boundary of its own, re-run only when what it
//! read changed, and rows of a list rendered only when the host shows them.
//!
//! A [`Live`] holds the composed tree the host sees and, beside it, one [`Bound`] per view
//! call: which view with which arguments, what it read, and where its `fragment` sits in the
//! tree. A change names (resource, field) pairs; an index maps each to the boundaries that read
//! it, so a change to one note marks that note's row and nothing else. Re-running a boundary
//! diffs only its subtree, and a view call inside it whose view and arguments are unchanged
//! keeps its subtree without running again (memoized by key, view and arguments).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use crate::colls::CollSeen;
use crate::core::Core;
use crate::error::RuntimeError;
use crate::handles::Retained;
use crate::ids::Actor;
use crate::render::{Boundaries, LoopRows, Offer, Rendered, Scoped, Stub, ViewTarget, VirtualRows};
use crate::space::Space;
use crate::store::{ANY_FIELD, ChangeSummary, Splice, doc_of};
use crate::value::Value;
use crate::view::{Patch, UiNode, VirtualLists, diff_at};

mod virtual_rows;

use crate::view_state::StateKey;
use virtual_rows::Virtual;

pub(crate) type BoundId = usize;

/// One view call: the root view, or a call inside another boundary.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent facet of the call: rendered, a row, a row that stands \
              open, and a row that says of itself whether it is new"
)]
pub(crate) struct Bound {
    /// The key of the call's `fragment` in the tree; empty for the root.
    pub key: String,
    pub target: Rc<ViewTarget>,
    pub args: Vec<Value>,
    pub depth: usize,
    pub children: Vec<BoundId>,
    /// Child indices from the tree's root to the call's `fragment` (to the root node for the
    /// root boundary).
    pub path: Vec<usize>,
    /// Whether its tree is in the composed tree. A row of a list is not until it is shown.
    pub rendered: bool,
    /// A row of a list: rendered on demand.
    pub lazy: bool,
    pub reads: Vec<(String, String)>,
    /// What it saw of the collections it read item by item.
    pub colls: Vec<CollSeen>,
    /// The loops over collections whose rows it holds: they follow their collections, and it
    /// does not depend on which items those have.
    pub loops: Vec<Rc<LoopRows>>,
    /// The space the host last said layout gave the call's `fragment`: what its `space` reads.
    /// Until the host says, the one its parent boundary has, and it follows that one for as
    /// long as the host names no space of its own.
    pub space: Space,
    /// Whether the host named this boundary's own space, rather than it reading the one of the
    /// boundary that placed it.
    pub space_given: bool,
    pub space_reads: Vec<(String, f64)>,
    /// Whether it showed something only the window knows: a member's name, a day or a time
    /// of day in the person's formats, a word in the language their window speaks.
    pub person_reads: bool,
    pub state_reads: Vec<(StateKey, u64)>,
    pub state_seen: Vec<(StateKey, Value)>,
    /// When the time it read next reads differently (seconds since 1970, UTC): it runs again
    /// then. `None` when it read no time.
    pub changes_at: Option<i64>,
    /// The resources the call's tree draws through their own view (`show(r)`), by id: what the
    /// window shows, published with it while the tree draws them.
    pub shown: Vec<String>,
    /// Where the person looking is in a document this boundary draws, as the view declared it
    /// with `presence`: the resource, and the place in the document's own units.
    pub spot: Option<(crate::value::ResourceRef, [f64; 6])>,
    /// What the row was drawn knowing: whether the list it stands in stands a divider where
    /// its unseen part starts, which its own marks answer to. A row is built again when that
    /// changes under it, so a mark it drew for being new goes when the divider arrives.
    pub says_new: bool,
    /// Whether the row stands open into its item where it stands: its document is built here,
    /// and in no closed row. A row is built again when it opens or closes.
    pub open: bool,
    /// Whether the row builds the menu of the item it shows: the host asked for it. A row is
    /// built again when that changes.
    pub menu: bool,
    pub retained: Vec<Retained>,
}

impl Bound {
    /// The boundary of a view call, not rendered yet.
    fn new(stub: Stub<'_>, lazy: bool) -> Self {
        Self {
            key: stub.key.to_owned(),
            target: stub.target,
            args: stub.args,
            depth: stub.depth,
            children: Vec::new(),
            path: Vec::new(),
            rendered: false,
            lazy,
            reads: Vec::new(),
            colls: Vec::new(),
            loops: Vec::new(),
            space: Space::default(),
            space_given: false,
            space_reads: Vec::new(),
            person_reads: false,
            state_reads: Vec::new(),
            state_seen: Vec::new(),
            changes_at: None,
            shown: Vec::new(),
            spot: None,
            says_new: false,
            open: stub.open,
            menu: stub.menu,
            retained: Vec::new(),
        }
    }
}

/// A map keyed by resource ids, of which a view over a list reads tens of thousands: hashed
/// fast.
type FastMap<K, V> = HashMap<K, V, foldhash::fast::RandomState>;

/// `reads` without repeats, in the order first read.
fn distinct<T: std::hash::Hash + Eq>(mut reads: Vec<T>) -> Vec<T> {
    let first: Vec<bool> = {
        let mut seen =
            HashSet::with_capacity_and_hasher(reads.len(), foldhash::fast::RandomState::default());
        reads.iter().map(|read| seen.insert(read)).collect()
    };
    let mut first = first.into_iter();
    reads.retain(|_| first.next().unwrap_or(false));
    reads
}

/// What a boundary saw of each view state slot it read, each slot once where it first read it,
/// with the value it read last.
fn last_seen(seen: Vec<(StateKey, Value)>) -> Vec<(StateKey, Value)> {
    let mut at: FastMap<StateKey, usize> = FastMap::default();
    let mut out: Vec<(StateKey, Value)> = Vec::new();
    for (key, value) in seen {
        if let Some(&index) = at.get(&key) {
            if let Some(slot) = out.get_mut(index) {
                slot.1 = value;
            }
        } else {
            at.insert(key.clone(), out.len());
            out.push((key, value));
        }
    }
    out
}

/// The collection an item resource (written as [`crate::value::ResourceRef::id_string`]) is
/// in, as the store has it: its holder (written the same way) and the collection's field, and
/// the item's id.
fn item_in(core: &Core, resource: &str) -> Option<(String, String, String)> {
    let at = crate::value::ResourceRef::parse_id(resource, String::new())?;
    let item = at.item.clone()?;
    let (holder, field) = core.store.borrow().container(&at).ok()??;
    Some((holder.id_string(), field, item))
}

type ParsedSplices<'a> = (HashSet<&'a str>, HashSet<&'a str>, bool);

struct ChangeListings<'a> {
    by_key: HashMap<&'a str, HashMap<&'a str, &'a [Splice]>>,
    parsed: HashMap<(&'a str, &'a str), ParsedSplices<'a>>,
    named_by_coll: Option<HashMap<(String, String), BTreeSet<String>>>,
}

impl<'a> ChangeListings<'a> {
    fn new(change: &'a ChangeSummary) -> Self {
        let mut by_key: HashMap<&'a str, HashMap<&'a str, &'a [Splice]>> =
            HashMap::with_capacity(change.listings.len());
        for l in &change.listings {
            by_key
                .entry(&*l.key.resource)
                .or_default()
                .entry(&*l.key.field)
                .or_insert(&*l.splices);
        }
        Self {
            by_key,
            parsed: HashMap::new(),
            named_by_coll: None,
        }
    }

    fn joined_items<'b>(
        &mut self,
        key: (&str, &str),
        item: Option<&'b str>,
    ) -> Option<BTreeSet<&'b str>>
    where
        'a: 'b,
    {
        let (&res_k, fields) = self.by_key.get_key_value(key.0)?;
        let (&fld_k, &splices) = fields.get_key_value(key.1)?;
        let (ins, rem, only) = self.parsed.entry((res_k, fld_k)).or_insert_with(|| {
            let (mut ins, mut rem, mut only) = (HashSet::new(), HashSet::new(), true);
            for s in splices {
                if matches!(s, Splice::Insert { .. }) {
                    ins.insert(s.item());
                } else {
                    (only, _) = (false, rem.insert(s.item()));
                }
            }
            (ins, rem, only)
        });
        match item {
            Some(i) => (ins.contains(i) && !rem.contains(i)).then(|| BTreeSet::from([i])),
            None => (*only).then(|| ins.iter().copied().collect()),
        }
    }

    fn named_items(
        &mut self,
        core: &Core,
        change: &ChangeSummary,
        res: &str,
        field: &str,
    ) -> Option<&BTreeSet<String>> {
        self.named_by_coll
            .get_or_insert_with(|| {
                let mut by_coll: HashMap<(String, String), BTreeSet<String>> = HashMap::new();
                for named in &change.fields {
                    if let Some((h, c, i)) = item_in(core, &named.resource) {
                        by_coll.entry((h, c)).or_default().insert(i);
                    }
                }
                by_coll
            })
            .get(&(res.to_owned(), field.to_owned()))
    }
}

type FieldReaders = BTreeMap<String, BTreeSet<BoundId>>;
type LoopFieldReaders = BTreeMap<String, BTreeMap<BoundId, usize>>;

fn add_field_reader(
    map: &mut FastMap<String, FieldReaders>,
    res: &str,
    field: &str,
    id: BoundId,
) -> bool {
    map.entry(res.to_owned())
        .or_default()
        .entry(field.to_owned())
        .or_default()
        .insert(id)
}

fn remove_field_entry<C>(
    map: &mut FastMap<String, BTreeMap<String, C>>,
    resource: &str,
    field: &str,
    remove: impl FnOnce(&mut C) -> bool,
) {
    if let Some(fields) = map.get_mut(resource) {
        if fields.get_mut(field).is_some_and(remove) {
            fields.remove(field);
        }
        if fields.is_empty() {
            map.remove(resource);
        }
    }
}

fn iter_fields<'a, V: 'a>(
    map: &'a FastMap<String, BTreeMap<String, V>>,
    resource: &str,
    field: &str,
) -> impl Iterator<Item = (&'a str, &'a V)> + 'a {
    let fields = map.get(resource);
    let (one, many) = if field == ANY_FIELD {
        (None, fields)
    } else {
        (fields.and_then(|f| f.get_key_value(field)), None)
    };
    one.into_iter()
        .chain(many.into_iter().flat_map(BTreeMap::iter))
        .map(|(k, v)| (k.as_str(), v))
}

/// Which boundaries read what.
///
/// A view over a list reads a field of every item, so a boundary can hold tens of thousands of
/// reads: they are indexed per resource, each resource with the fields read on it and by whom,
/// which costs a key per resource read rather than per field and boundary.
#[derive(Default)]
struct Index {
    resources: FastMap<String, FieldReaders>,
    /// The collections read item by item, per resource: a change to one reaches a boundary only
    /// if what it saw of it no longer holds.
    colls: FastMap<String, FieldReaders>,
    /// The collections whose rows a boundary holds, per resource.
    loops: FastMap<String, LoopFieldReaders>,
    docs: FastMap<String, HashSet<BoundId>>,
    space: HashSet<BoundId>,
    /// The boundaries that show something only the window knows: a name, a format, a word.
    people: HashSet<BoundId>,
    /// The boundaries that read the time, by when it next reads differently for them: the
    /// first is when the view next needs to run without anything else changing.
    times: BTreeSet<(i64, BoundId)>,
}

impl Index {
    fn add<'b>(&mut self, id: BoundId, b: &'b Bound) {
        let mut last_doc: Option<&'b str> = None;
        let mut note_doc = |docs: &mut FastMap<String, HashSet<BoundId>>, res: &'b str| {
            let doc = doc_of(res);
            if last_doc.replace(doc) != Some(doc) {
                docs.entry(doc.to_owned()).or_default().insert(id);
            }
        };
        for (r, f) in &b.reads {
            add_field_reader(&mut self.resources, r, f, id);
            note_doc(&mut self.docs, r);
        }
        for s in &b.colls {
            add_field_reader(&mut self.colls, &s.resource, &s.coll.field, id);
            note_doc(&mut self.docs, &s.resource);
        }
        for rows in &b.loops {
            let c = self
                .loops
                .entry(rows.resource.clone())
                .or_default()
                .entry(rows.coll.field.clone())
                .or_default()
                .entry(id)
                .or_insert(0);
            *c = c.saturating_add(1);
            note_doc(&mut self.docs, &rows.resource);
        }
        if !b.space_reads.is_empty() {
            self.space.insert(id);
        }
        if b.person_reads {
            self.people.insert(id);
        }
        if let Some(at) = b.changes_at {
            self.times.insert((at, id));
        }
    }

    fn insert_field_read(&mut self, id: BoundId, resource: &str, field: &str) -> bool {
        let fresh = add_field_reader(&mut self.resources, resource, field, id);
        if fresh {
            self.docs
                .entry(doc_of(resource).to_owned())
                .or_default()
                .insert(id);
        }
        fresh
    }

    fn remove<'b>(&mut self, id: BoundId, b: &'b Bound) {
        let mut last_doc: Option<&'b str> = None;
        let mut rem_doc = |docs: &mut FastMap<String, HashSet<BoundId>>, res: &'b str| {
            let doc = doc_of(res);
            if last_doc.replace(doc) != Some(doc)
                && docs.get_mut(doc).is_some_and(|s| {
                    s.remove(&id);
                    s.is_empty()
                })
            {
                docs.remove(doc);
            }
        };
        let rem_set = |s: &mut BTreeSet<BoundId>| {
            s.remove(&id);
            s.is_empty()
        };
        for (resource, field) in &b.reads {
            remove_field_entry(&mut self.resources, resource, field, rem_set);
            rem_doc(&mut self.docs, resource);
        }
        for seen in &b.colls {
            remove_field_entry(&mut self.colls, &seen.resource, &seen.coll.field, rem_set);
            rem_doc(&mut self.docs, &seen.resource);
        }
        for rows in &b.loops {
            remove_field_entry(&mut self.loops, &rows.resource, &rows.coll.field, |m| {
                m.remove(&id);
                m.is_empty()
            });
            rem_doc(&mut self.docs, &rows.resource);
        }
        self.space.remove(&id);
        self.people.remove(&id);
        if let Some(at) = b.changes_at {
            self.times.remove(&(at, id));
        }
    }

    /// The boundaries that read `field` of `resource`, or any field of it for [`ANY_FIELD`].
    fn readers(&self, resource: &str, field: &str) -> impl Iterator<Item = BoundId> + '_ {
        iter_fields(&self.resources, resource, field).flat_map(|(_, ids)| ids.iter().copied())
    }

    /// The boundaries that read the collection `field` of `resource` item by item, or any
    /// collection of it for [`ANY_FIELD`].
    fn coll_readers<'a>(
        &'a self,
        resource: &str,
        field: &str,
    ) -> impl Iterator<Item = (BoundId, &'a str)> + 'a {
        iter_fields(&self.colls, resource, field)
            .flat_map(|(f, ids)| ids.iter().map(move |&id| (id, f)))
    }

    /// The boundaries that hold the rows of the collection `field` of `resource`, or of any
    /// collection of it for [`ANY_FIELD`].
    fn loop_holders<'a>(
        &'a self,
        resource: &str,
        field: &str,
    ) -> impl Iterator<Item = (BoundId, &'a str)> + 'a {
        iter_fields(&self.loops, resource, field).flat_map(|(f, counts)| {
            counts
                .iter()
                .flat_map(move |(&id, &n)| std::iter::repeat_n((id, f), n))
        })
    }
}

#[derive(Default)]
pub(super) struct DirtySet {
    depths: HashMap<BoundId, Option<usize>>,
    by_depth: BTreeSet<(usize, BoundId)>,
    unindexed: Vec<BoundId>,
}

impl DirtySet {
    fn is_empty(&self) -> bool {
        self.depths.is_empty()
    }

    pub(super) fn contains(&self, id: BoundId) -> bool {
        self.depths.contains_key(&id)
    }

    fn insert(&mut self, id: BoundId) -> bool {
        let fresh = !self.depths.contains_key(&id);
        if fresh {
            self.depths.insert(id, None);
            self.unindexed.push(id);
        }
        fresh
    }

    fn remove(&mut self, id: BoundId) -> bool {
        let Some(old) = self.depths.remove(&id) else {
            return false;
        };
        if let Some(depth) = old {
            self.by_depth.remove(&(depth, id));
        }
        if self.depths.is_empty() {
            self.unindexed.clear();
        }
        true
    }

    fn index(&mut self, id: BoundId, depth: usize) {
        if let Some(slot) = self.depths.get_mut(&id) {
            if let Some(old) = slot.replace(depth) {
                self.by_depth.remove(&(old, id));
            }
            self.by_depth.insert((depth, id));
        }
    }
}

impl Extend<BoundId> for DirtySet {
    fn extend<T: IntoIterator<Item = BoundId>>(&mut self, iter: T) {
        for id in iter {
            self.insert(id);
        }
    }
}

/// Steps of a collection's listing for the rows of a loop to take, from one change.
struct Pending {
    holder: BoundId,
    rows: Rc<LoopRows>,
    steps: Steps,
    /// The change is the viewer's own: a row of theirs that its steps take out of a query
    /// lingers where it is (see [`crate::live::virtual_rows`]).
    mine: bool,
}

/// `pending`, the items several changes moved in one query's rows taken as one step: where each
/// was is read from the listing the rows stand for, and where it is from the listing now, so
/// the changes between are one.
fn coalesce_moved(pending: Vec<Pending>) -> Vec<Pending> {
    let mut out: Vec<Pending> = Vec::with_capacity(pending.len());
    let mut seen: HashMap<(*const LoopRows, bool), usize> = HashMap::new();
    for step in pending {
        if let Steps::Moved(ids) = step.steps {
            let key = (Rc::as_ptr(&step.rows), step.mine);
            if let Some(&at) = seen.get(&key)
                && let Some(Pending {
                    steps: Steps::Moved(held),
                    ..
                }) = out.get_mut(at)
            {
                held.extend(ids);
                continue;
            }
            seen.insert(key, out.len());
            out.push(Pending {
                steps: Steps::Moved(ids),
                ..step
            });
            continue;
        }
        out.push(step);
    }
    out
}

/// What one change did to the listing a loop's rows are made of.
enum Steps {
    /// The collection's steps, the rows being its items.
    Splices(Vec<Splice>),
    /// The items that came, went or moved in a query of the collection (filtered or sorted),
    /// whose rows are a virtual list's: the store says where each was and where it is
    /// ([`crate::store::moved_steps`]), and the others keep their order.
    Moved(BTreeSet<String>),
}

/// What a change reaches: the boundaries to re-run, and the steps the rows of loops take.
#[derive(Default)]
struct Reach {
    hit: Vec<BoundId>,
    steps: Vec<Pending>,
    /// The items the person looking changed, when the change is theirs: a list of values keeps
    /// the rows of those items where they stand ([`crate::live::virtual_rows`]).
    mine: std::collections::BTreeSet<String>,
}

/// What the changes heard together had checked of the collections boundaries saw: each listing
/// read once for every boundary that saw it, and each thing a boundary saw checked once against
/// it, however many fields of the changes reach it.
#[derive(Default)]
struct CollChecks {
    listings: Vec<(Rc<crate::value::CollRef>, Option<Rc<crate::store::Listing>>)>,
    /// Whether what each boundary saw of a collection, by the boundary and where it is among
    /// what it saw, no longer holds.
    seen: HashMap<(BoundId, usize), bool>,
    /// The fields of items read to check filters, by the item and the field: each read once
    /// however many views filter by it (`None` for one the store could not read).
    read: HashMap<(String, String), Option<crate::store::Lit>>,
}

impl CollChecks {
    /// Whether the filter of `coll` holds of none of `items`, read as the store holds them now:
    /// items that were not in its collection before are then not in it either. A filter that
    /// reads the time or the person looking, or that cannot be read of an item, is not answered
    /// here.
    fn none_held(
        &mut self,
        core: &Core,
        coll: &crate::value::CollRef,
        items: &BTreeSet<&str>,
    ) -> bool {
        let Some(pred) = coll.filter.as_deref() else {
            return false;
        };
        if coll.item.is_empty() || pred.reads_clock() || pred.reads_viewer() {
            return false;
        }
        let store = core.store.borrow();
        items.iter().all(|item| {
            let target = coll.target.item(item, coll.item.clone());
            let mut lit = |read: &crate::store::FieldRead| {
                self.read
                    .entry((target.id_string(), read.spec.id.clone()))
                    .or_insert_with(|| store.field_lit(&target, read).ok())
                    .clone()
                    .ok_or_else(|| crate::store::StoreError::Invalid(read.spec.id.clone()))
            };
            matches!(pred.eval(&mut lit), Ok(false))
        })
    }

    /// Whether `seen`, what the boundary `id` saw of a collection at `at` among what it saw, no
    /// longer holds in the store.
    fn stale(&mut self, core: &Core, id: (BoundId, usize), seen: &CollSeen) -> bool {
        if let Some(stale) = self.seen.get(&id) {
            return *stale;
        }
        let at = self
            .listings
            .iter()
            .position(|(held, _)| seen.is_of(held))
            .unwrap_or_else(|| {
                let listing = core.listing_as_read(&seen.coll);
                self.listings.push((Rc::clone(&seen.coll), listing.ok()));
                self.listings.len().saturating_sub(1)
            });
        let stale = !self
            .listings
            .get(at)
            .and_then(|(_, listing)| listing.as_ref())
            .is_some_and(|listing| seen.holds(listing))
            || !seen.values_hold(&**core.store.borrow());
        self.seen.insert(id, stale);
        stale
    }
}

/// What a view instance counts, for tests and the benchmark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveStats {
    /// Boundaries rendered (a view call run), since the view was opened.
    pub renders: u64,
    /// Of those, the runs of the view's root: how many times a change reached the window.
    pub root_runs: u64,
    /// Boundaries in the tree now.
    pub boundaries: usize,
    /// Of those, rows of lists not rendered because they were not shown.
    pub unrendered: usize,
    /// What the boundaries in the tree depend on: resources and fields, collections, spaces
    /// and state, as their views read them. The cost of a change reaching them, whatever the
    /// workspace holds: a header's mark reads the same whether the window lists ten items or
    /// ten thousand.
    pub reads: usize,
}

/// The tree, its boundaries and what they depend on.
pub(crate) struct Live {
    pub tree: UiNode,
    bounds: Vec<Option<Bound>>,
    free: Vec<BoundId>,
    by_key: HashMap<String, BoundId>,
    index: Index,
    dirty: DirtySet,
    pub viewer: Actor,
    pub window: String,
    /// Whether rows of lists wait to be shown before they render.
    pub lazy_rows: bool,
    /// How often the window was asked for a place, as each scroll that keeps one in view reads
    /// it ([`crate::view::stamp_asks`]).
    pub place_asks: i64,
    pub renders: u64,
    /// Of those, the runs of the root: how many times a change reached the window.
    pub root_runs: u64,
    /// View calls kept without running during the current re-render, by key.
    reused: HashSet<String>,
    /// Action references of trees replaced during the current re-render: released once the
    /// diff no longer compares against them.
    to_release: Vec<Retained>,
    /// The rows of each list (by its key) rendered because the host showed them.
    shown: HashMap<String, HashSet<BoundId>>,
    /// The keys of the rows the host shows, each with its list's key. A row's call can be made
    /// again (its arguments changed, or the call holding its list did) while the host still
    /// shows it: the new call renders at once, where a row the host does not show waits.
    shown_keys: HashMap<String, String>,
    /// Where each list the host asked about was last found: checked before use, searched for
    /// again when the tree moved it.
    list_paths: RefCell<HashMap<String, Vec<usize>>>,
    /// Where each other node [`Self::find`] walked the tree for was last found, checked the same
    /// way: a host edits and presses the same few nodes again and again.
    found_paths: RefCell<HashMap<String, Vec<usize>>>,
    /// The view-state clock last checked.
    state_clock: u64,
    /// The members' policy last drawn by ([`Core::policy_generation`]).
    policy: u64,
    /// Steps heard for the rows of loops, applied at the next poll.
    pending: Vec<Pending>,
    /// The items the person looking changed in this window since the last poll: the rows of a
    /// list of values their own change took out of it stand where they are until the view is
    /// left ([`crate::live::virtual_rows`]).
    mine_items: std::collections::BTreeSet<String>,
    /// The virtual lists, by key: lists whose rows are built when the host shows them.
    lists: HashMap<String, Virtual>,
    lists_by_holder: HashMap<BoundId, HashSet<String>>,
    row_in_list: HashMap<BoundId, String>,
    /// What became of the rows of the virtual lists met by the render under way, for its diff.
    row_changes: VirtualLists,
    /// Whether a call was made again with another view or other arguments since the host was
    /// last told which calls read their space: a call starts with the room its caller has, so
    /// the host measures it again and says the room layout gives it.
    restarted: bool,
}

pub(crate) const ROOT: BoundId = 0;

impl Live {
    /// Whether a call was made again with another view or other arguments since this was last
    /// asked (see [`Self::restarted`]), answering no from then on.
    pub(crate) fn take_restarted(&mut self) -> bool {
        std::mem::take(&mut self.restarted)
    }

    pub fn open(
        core: &Rc<Core>,
        (viewer, window): (Actor, String),
        target: ViewTarget,
        args: Vec<Value>,
    ) -> Result<Self, RuntimeError> {
        let root = Bound {
            key: String::new(),
            target: Rc::new(target),
            args,
            depth: 0,
            children: Vec::new(),
            path: Vec::new(),
            rendered: false,
            lazy: false,
            reads: Vec::new(),
            colls: Vec::new(),
            loops: Vec::new(),
            space: Space::default(),
            space_given: false,
            space_reads: Vec::new(),
            person_reads: false,
            state_reads: Vec::new(),
            state_seen: Vec::new(),
            changes_at: None,
            shown: Vec::new(),
            spot: None,
            says_new: false,
            open: false,
            menu: true,
            retained: Vec::new(),
        };
        let mut live = Self {
            tree: UiNode::empty("fragment", ""),
            bounds: vec![Some(root)],
            free: Vec::new(),
            by_key: HashMap::new(),
            index: Index::default(),
            dirty: DirtySet::default(),
            viewer,
            window,
            lazy_rows: true,
            place_asks: 0,
            renders: 0,
            root_runs: 0,
            reused: HashSet::new(),
            to_release: Vec::new(),
            shown: HashMap::new(),
            shown_keys: HashMap::new(),
            list_paths: RefCell::default(),
            found_paths: RefCell::default(),
            state_clock: core.view_states.borrow().clock(),
            policy: core.policy_generation(),
            pending: Vec::new(),
            mine_items: std::collections::BTreeSet::new(),
            lists: HashMap::new(),
            lists_by_holder: HashMap::new(),
            row_in_list: HashMap::new(),
            row_changes: VirtualLists::new(),
            restarted: false,
        };
        // A view's first tree never waits on the store: a record read the store has not answered
        // draws the call's waiting state, and the call runs again when the store answers (see
        // [`crate::store::building_view`]). A tree drawn after it is a render's read, which the
        // port gives up on at the render's patience (see [`crate::store::drawing_view`]).
        let tree = {
            let _first = crate::store::building_view();
            live.render(core, ROOT)?
        };
        live.tree = tree;
        live.reused.clear();
        live.row_changes.clear();
        live.refresh_paths(ROOT);
        live.release(core);
        Ok(live)
    }

    pub fn bound(&self, id: BoundId) -> Option<&Bound> {
        self.bounds.get(id).and_then(Option::as_ref)
    }

    /// Take `reads` into what the root boundary read, after it ran: a host converting what the
    /// view shows reads more of the workspace than the view did (a record whose content a card
    /// of it shows), and tells the view, so a change to it runs the root again and the host
    /// converts again. The reads are the root's until it runs again, which replaces them with
    /// what it read then; the host registers its own again after converting.
    pub fn shows(&mut self, reads: impl IntoIterator<Item = (String, String)>) {
        let Some(mut b) = self.bounds.get_mut(ROOT).and_then(Option::take) else {
            return;
        };
        for (resource, field) in reads {
            if self.index.insert_field_read(ROOT, &resource, &field) {
                b.reads.push((resource, field));
            }
        }
        if let Some(slot) = self.bounds.get_mut(ROOT) {
            *slot = Some(b);
        }
    }

    fn bound_mut(&mut self, id: BoundId) -> Option<&mut Bound> {
        self.bounds.get_mut(id).and_then(Option::as_mut)
    }

    /// The documents some boundary read.
    pub fn docs(&self) -> impl Iterator<Item = &String> {
        self.index.docs.keys()
    }

    pub fn stats(&self) -> LiveStats {
        let boundaries = self.bounds.iter().flatten().count();
        let unrendered = self.bounds.iter().flatten().filter(|b| !b.rendered).count();
        let reads = self
            .bounds
            .iter()
            .flatten()
            .map(|b| {
                [
                    b.reads.len(),
                    b.colls.len(),
                    b.loops.len(),
                    b.space_reads.len(),
                    usize::from(b.person_reads),
                    b.state_reads.len(),
                ]
                .into_iter()
                .fold(0usize, usize::saturating_add)
            })
            .fold(0usize, usize::saturating_add);
        LiveStats {
            renders: self.renders,
            root_runs: self.root_runs,
            boundaries,
            unrendered,
            reads,
        }
    }

    /// The resources the window shows now, by [`ResourceRef::id_string`]: the views' own
    /// targets, the items of the rows rendered, and the items the virtual lists built (the
    /// visible rows and the overscan). What an app publishes for the window to act on: a
    /// surface bounded by what a person can reach, whatever the workspace holds.
    pub fn shown_refs(&self, core: &Core) -> Vec<String> {
        let mut out = BTreeSet::new();
        let collect = |out: &mut BTreeSet<String>, args: &[Value]| {
            for arg in args {
                if let Value::Ref(held) = arg {
                    out.insert(held.target.id_string());
                }
            }
        };
        if let Some(root) = self.bound(ROOT) {
            collect(&mut out, &root.args);
        }
        for id in self.shown.values().flatten() {
            if let Some(bound) = self.bound(*id) {
                collect(&mut out, &bound.args);
            }
        }
        for list in self.lists.values() {
            for item in list.shown_items(core) {
                if let Value::Ref(held) = &item {
                    out.insert(held.target.id_string());
                }
            }
        }
        // What a call's tree draws through its own view is shown too: the page a window draws
        // in its body belongs to the window, not only the resource the window itself is on.
        for bound in self.bounds.iter().flatten() {
            if bound.rendered {
                out.extend(bound.shown.iter().cloned());
            }
        }
        out.into_iter().collect()
    }

    // invalidation

    /// What a change reaches: the boundaries that read a field it changed, those that saw
    /// something of a collection it changed that is no longer so, and the steps the rows of
    /// loops over a collection it changed take. Rows whose steps the store could not tell are
    /// built again by their boundary.
    fn reached(&self, core: &Core, change: &ChangeSummary, checked: &mut CollChecks) -> Reach {
        let mut reach = Reach::default();
        // What the person looking did in this window, as opposed to anyone else's change:
        // the rows of a list they changed themselves linger ([`crate::live::virtual_rows`]).
        let mine = change.by.as_ref() == Some(&self.viewer);
        if mine {
            for key in &change.fields {
                if let Some((_, item)) = key.resource.split_once('/') {
                    reach.mine.insert(item.to_owned());
                }
            }
        }
        // A window's change mark counts every version in its document: any change there is a
        // new one. A change that names its items' versions and nothing else names versions the
        // window was told of before, provisional, that the record holds now: whoever reads an
        // item's versions reads them again, and the count stands.
        let renamed = !change.fields.is_empty()
            && change
                .fields
                .iter()
                .all(|key| key.resource != change.doc && key.field == crate::marks::DOC_VERSIONS);
        if !renamed {
            reach
                .hit
                .extend(self.index.readers(&change.doc, crate::marks::DOC_VERSIONS));
            if !mine {
                reach.hit.extend(
                    self.index
                        .readers(&change.doc, crate::marks::DOC_VERSIONS_BY_OTHERS),
                );
            }
        }
        if change.fields.is_empty() {
            if let Some(set) = self.index.docs.get(&change.doc) {
                reach.hit.extend(set.iter().copied());
            }
            return reach;
        }
        let mut listings = ChangeListings::new(change);
        for key in &change.fields {
            reach
                .hit
                .extend(self.index.readers(&key.resource, &key.field));
            let joined = listings.joined_items((&key.resource, &key.field), None);
            self.reach_colls(
                core,
                (&key.resource, &key.field),
                (None, joined.as_ref()),
                checked,
                &mut reach,
            );
            for (id, field) in self.index.loop_holders(&key.resource, &key.field) {
                self.reach_loop_holder(
                    core,
                    change,
                    (&key.resource, &key.field),
                    (id, field, mine),
                    &mut listings,
                    &mut reach,
                );
            }
            // A field of an item of a collection decides whether the item is in a filtered
            // view of it, and where in a sorted one: the readers of those views look again,
            // and the rows of a virtual list over one find where the item is now.
            if let Some((parent, coll, item)) = item_in(core, &key.resource) {
                let at = (parent.as_str(), coll.as_str(), item.as_str());
                self.reach_item(
                    core,
                    (&mut listings, &key.field, mine),
                    at,
                    checked,
                    &mut reach,
                );
            }
        }
        reach
    }

    fn reach_loop_holder<'a>(
        &self,
        core: &Core,
        change: &'a ChangeSummary,
        (resource, key_field): (&str, &str),
        (id, field, mine): (BoundId, &str, bool),
        listings: &mut ChangeListings<'a>,
        reach: &mut Reach,
    ) {
        let held = self.bound(id).into_iter().flat_map(|b| &b.loops);
        for rows in held.filter(|rows| rows.coll.field == field) {
            match listings
                .by_key
                .get(resource)
                .and_then(|fields| fields.get(key_field))
                .copied()
            {
                Some([]) if self.lists.contains_key(&rows.parent) => {
                    if let Some(named) = listings.named_items(core, change, resource, key_field)
                        && !named.is_empty()
                    {
                        reach.steps.push(Pending {
                            holder: id,
                            rows: Rc::clone(rows),
                            steps: Steps::Moved(named.clone()),
                            mine,
                        });
                    }
                }
                Some([]) => {}
                Some(splices) if key_field != ANY_FIELD && !rows.coll.derived() => {
                    reach.steps.push(Pending {
                        holder: id,
                        rows: Rc::clone(rows),
                        steps: Steps::Splices(splices.to_vec()),
                        mine,
                    });
                }
                Some(splices)
                    if key_field != ANY_FIELD && self.lists.contains_key(&rows.parent) =>
                {
                    let moved = splices.iter().map(|s| s.item().to_owned()).collect();
                    reach.steps.push(Pending {
                        holder: id,
                        rows: Rc::clone(rows),
                        steps: Steps::Moved(moved),
                        mine,
                    });
                }
                _ => reach.hit.push(id),
            }
        }
    }

    /// What a change of the field `field_of_item` of `item`, an item of the collection `coll` of
    /// `parent`, reaches of the views of that collection: those that filter or order it by that
    /// field ([`Self::reach_colls`]), and the rows of loops over it.
    fn reach_item(
        &self,
        core: &Core,
        (listings, field_of_item, mine): (&mut ChangeListings<'_>, &str, bool),
        (parent, coll, item): (&str, &str, &str),
        checked: &mut CollChecks,
        reach: &mut Reach,
    ) {
        // An item that came into the collection with this change was in none of its
        // filtered views before, whatever its fields were.
        let joined = listings.joined_items((parent, coll), Some(item));
        self.reach_colls(
            core,
            (parent, coll),
            (Some(field_of_item), joined.as_ref()),
            checked,
            reach,
        );
        for (id, held_field) in self.index.loop_holders(parent, coll) {
            let held = self.bound(id).into_iter().flat_map(|b| &b.loops);
            for rows in held
                .filter(|rows| rows.coll.field == held_field)
                .filter(|rows| rows.coll.reads_field(field_of_item))
            {
                if rows.coll.derived() && self.lists.contains_key(&rows.parent) {
                    reach.steps.push(Pending {
                        holder: id,
                        rows: Rc::clone(rows),
                        steps: Steps::Moved(BTreeSet::from([item.to_owned()])),
                        mine,
                    });
                } else {
                    reach.hit.push(id);
                }
            }
        }
    }

    /// The boundaries that saw something of the collection `field` of `resource` (or of any
    /// collection of it, for [`ANY_FIELD`]) that no longer holds. When only the field
    /// `item_field` of one of its items changed, of the views of it whose filter or order reads
    /// that field alone: no other view of it holds other items or orders them otherwise. When
    /// what changed is items `joined` that were not in the collection before, of the filtered
    /// views of it whose filter holds of one of them now: no other one lists them. What
    /// `checked` holds was checked against the store as it is now by an earlier field of the same
    /// changes, and is not checked again.
    fn reach_colls(
        &self,
        core: &Core,
        (resource, field): (&str, &str),
        (item_field, joined): (Option<&str>, Option<&BTreeSet<&str>>),
        checked: &mut CollChecks,
        reach: &mut Reach,
    ) {
        for (id, coll) in self.index.coll_readers(resource, field) {
            let Some(b) = self.bound(id) else {
                continue;
            };
            let stale = b
                .colls
                .iter()
                .enumerate()
                .filter(|(_, seen)| seen.resource == resource && seen.coll.field == coll)
                .filter(|(_, seen)| {
                    item_field.is_none_or(|read| {
                        (seen.coll.derived() && seen.coll.reads_field(read))
                            || seen.values.iter().any(|(of, _)| of.id == read)
                    })
                })
                .any(|(at, seen)| {
                    !joined.is_some_and(|items| checked.none_held(core, &seen.coll, items))
                        && checked.stale(core, (id, at), seen)
                });
            if stale {
                reach.hit.push(id);
            }
        }
    }

    /// Mark the boundaries the changes `changes` reach, heard together: the store is as each of
    /// them left it, so what one of them had checked of a collection holds for the rest.
    pub fn absorb(&mut self, core: &Core, changes: &[ChangeSummary]) {
        let mut checked = CollChecks::default();
        for change in changes {
            let reach = self.reached(core, change, &mut checked);
            self.dirty.extend(reach.hit);
            // Walking a collection in full registers its field. Its readers
            // are already dirty when the membership or order changes.
            for id in self.dirty.depths.keys() {
                if let Some(Some(bound)) = self.bounds.get_mut(*id) {
                    for seen in &mut bound.colls {
                        seen.follow(change);
                    }
                }
            }
            self.pending.extend(reach.steps);
            self.mine_items.extend(reach.mine);
        }
    }

    /// Whether a view state moved since the boundaries' states were last checked.
    pub fn states_moved(&self, core: &Core) -> bool {
        core.view_states.borrow().clock() != self.state_clock
    }

    /// Mark the boundaries whose view state moved since they read it.
    pub fn check_states(&mut self, core: &Core) {
        let states = core.view_states.borrow();
        let clock = states.clock();
        if clock == self.state_clock {
            return;
        }
        self.state_clock = clock;
        // Each boundary's reads are looked at once: a view over every item of another app's
        // reading reads a slot per item, ten thousand of them for a workspace of ten thousand
        // people, and any slot moving (the clock's minute) checks them all.
        let mut left: Vec<(BoundId, &StateKey)> = Vec::new();
        for (id, bound) in self.bounds.iter().enumerate() {
            let Some(bound) = bound else {
                continue;
            };
            for (key, seen) in &bound.state_reads {
                if states.generation(key) != *seen {
                    left.push((id, key));
                }
            }
        }
        drop(states);
        // The state a view declares is what its rows stand in: moving it leaves that view, and
        // the rows the person kept for looking at it settle
        // ([`crate::live::virtual_rows`]).
        let settling = self.left_lists(core, &left);
        let hit: Vec<BoundId> = left.into_iter().map(|(id, _)| id).collect();
        self.settle_kept(&settling);
        self.dirty.extend(hit);
        // Who reads what moved: every boundary draws again, as its person reads now.
        let policy = core.policy_generation();
        if std::mem::replace(&mut self.policy, policy) != policy {
            let all = self.bounds.iter().enumerate().filter(|(_, b)| b.is_some());
            self.dirty.extend(all.map(|(id, _)| id));
        }
    }

    /// Layout gave the boundary `key` (empty or the root's key for the view's root) the space
    /// `space`: mark it to run again when a value it read of its own space differs, and so each
    /// boundary inside it the host has named no space of its own — what it reads is the space of
    /// the boundary that placed it, so the room around the window reaches it. Whether any of
    /// them runs. A key no boundary stands at now is forgotten: the host tells again once the
    /// boundary it names arrives, as it does after every layout.
    pub fn set_space(&mut self, key: &str, space: Space) -> bool {
        let id = if key.is_empty() || key == self.tree.key {
            ROOT
        } else {
            match self.by_key.get(key) {
                Some(&id) => id,
                None => return false,
            }
        };
        let (hit, children) = self.give_space(id, space);
        if hit {
            self.dirty.insert(id);
        }
        self.descend_space(children, space, hit)
    }

    /// Give boundary `id` the space `space` the host named it: its own from now on, whatever
    /// the boundary above it is given. Whether a value it read of space differs, and the
    /// boundaries it holds now.
    fn give_space(&mut self, id: BoundId, space: Space) -> (bool, Vec<BoundId>) {
        let Some(b) = self.bound_mut(id) else {
            return (false, Vec::new());
        };
        let moved = b
            .space_reads
            .iter()
            .any(|(name, seen)| space.field(name) != Some(*seen));
        b.space = space;
        b.space_given = true;
        let children = b.children.clone();
        (moved, children)
    }

    /// Boundary `id` reads `space`, the one of the boundary that placed it, when the host has
    /// named no space of its own: whether a value it read of space differs, and the boundaries
    /// it holds. `None` when it has a space of its own and keeps it.
    fn adopt_space(&mut self, id: BoundId, space: Space) -> Option<(bool, Vec<BoundId>)> {
        let b = self.bound_mut(id)?;
        if b.space_given {
            return None;
        }
        let hit = b
            .space_reads
            .iter()
            .any(|(name, seen)| space.field(name) != Some(*seen));
        b.space = space;
        let children = b.children.clone();
        Some((hit, children))
    }

    /// The boundaries `children` the host has named no space of their own read `space`, the one
    /// of the boundary that placed them, and so do theirs: each runs again when a value it read
    /// differs. Whether any of them does.
    fn descend_space(&mut self, children: Vec<BoundId>, space: Space, mut moved: bool) -> bool {
        for child in children {
            let Some((hit, below)) = self.adopt_space(child, space) else {
                continue;
            };
            if hit {
                self.dirty.insert(child);
            }
            let below_moved = self.descend_space(below, space, false);
            moved |= hit || below_moved;
        }
        moved
    }

    /// The boundaries that read the space layout gives them, by key, in the order they stand:
    /// what the host measures. The root's read is the level's own, which the host tells anyway.
    pub fn space_readers(&self) -> Vec<String> {
        let mut keys: Vec<(usize, String)> = self
            .index
            .space
            .iter()
            .filter_map(|id| {
                let b = self.bound(*id)?;
                (!b.space_reads.is_empty() && *id != ROOT).then(|| (*id, b.key.clone()))
            })
            .collect();
        keys.sort();
        keys.into_iter().map(|(_, key)| key).collect()
    }

    /// When the time some boundary read next reads differently, in seconds since 1970 (UTC):
    /// the view runs again then ([`Self::pass_time`]). `None` when no boundary read the time,
    /// and then nothing ever wakes the view for it.
    pub fn wakes_at(&self) -> Option<i64> {
        self.index.times.first().map(|(at, _)| *at)
    }

    /// The clock reads `now` (seconds since 1970, UTC): mark the boundaries for which the time
    /// they read reads differently by now, and only those. Each is taken off the times it waits
    /// for: it waits again for what its next run reads, and a run that fails leaves it waiting
    /// for nothing rather than due forever.
    pub fn pass_time(&mut self, now: i64) {
        while let Some(&(at, id)) = self.index.times.first() {
            if at > now {
                break;
            }
            self.index.times.remove(&(at, id));
            if let Some(b) = self.bound_mut(id) {
                b.changes_at = None;
            }
            self.dirty.insert(id);
        }
    }

    /// Mark the boundaries that show something only the window knows: the person chose another
    /// language, another clock or another date style, or the window calls a member
    /// something else, and what shows one shows it again. A view that shows none is not run.
    pub fn person_moved(&mut self) {
        let hit: Vec<BoundId> = self.index.people.iter().copied().collect();
        self.dirty.extend(hit);
    }

    /// The view state keys the living boundaries last read, each once, in the order they first
    /// read it: what a host follows a reading for while a view shows it, and stops following once
    /// none does.
    pub fn state_keys_read(&self) -> Vec<StateKey> {
        let mut out: Vec<StateKey> = Vec::new();
        for bound in self.bounds.iter().flatten() {
            for (key, _) in &bound.state_seen {
                if !out.contains(key) {
                    out.push(key.clone());
                }
            }
        }
        out
    }

    /// The value a view state slot had when a boundary last read it, its default included.
    pub fn state_seen(&self, key: &StateKey) -> Option<Value> {
        self.bounds.iter().flatten().find_map(|b| {
            b.state_seen
                .iter()
                .rev()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        })
    }

    pub fn is_dirty(&self) -> bool {
        !self.dirty.is_empty() || !self.pending.is_empty()
    }

    // rendering

    /// One more render counted, and one more of the root's own when `id` is the root.
    fn count_render(&mut self, id: BoundId) {
        self.renders = self.renders.saturating_add(1);
        if id == ROOT {
            self.root_runs = self.root_runs.saturating_add(1);
        }
    }

    /// Run boundary `id` and build its tree, re-running only the view calls inside it that
    /// changed. Returns the tree; the boundary's record is updated.
    fn render(&mut self, core: &Rc<Core>, id: BoundId) -> Result<UiNode, RuntimeError> {
        self.render_again(core, id, false)?
            .ok_or_else(|| RuntimeError::Package("a first render kept nothing".into()))
    }

    /// [`Self::render`], for a boundary that may have drawn its content before (`again`): when
    /// its run waits on a reading on its way, what it drew stands, and the boundary runs again
    /// when the reading comes. `None` then: its tree is the one it has. A person's hand on what
    /// it drew (a window's bar they carry, a field they type in) stays there, rather than the
    /// screen flashing to its waiting state and back each time a write of theirs moves the
    /// records it reads.
    #[allow(
        clippy::too_many_lines,
        reason = "one boundary's whole pass, in the order its parts must be taken: the render, \
                  the calls that left, the record it replaces and the index it updates"
    )]
    fn render_again(
        &mut self,
        core: &Rc<Core>,
        id: BoundId,
        again: bool,
    ) -> Result<Option<UiNode>, RuntimeError> {
        // No render holds the window for the store: a tree drawn after the first waits a
        // render's own patience for what it reads, then draws what the device did not answer
        // while the rest of the screen stands (see [`crate::store::drawing_view`]).
        let _drawn = crate::store::drawing_view();
        let _for = core.draw_for(&self.viewer);
        let (target, args, depth, key, old_children, row, space) = {
            let b = self
                .bound(id)
                .ok_or_else(|| RuntimeError::Package("a vanished boundary".into()))?;
            (
                b.target.clone(),
                b.args.clone(),
                b.depth,
                b.key.clone(),
                b.children.clone(),
                b.lazy.then(|| b.path.clone()),
                b.space,
            )
        };
        // A row of a `list` that stands a divider where its unseen part starts: the divider
        // already says which rows are new, so a row there says it no further.
        let says_new = row.as_deref().is_some_and(|path| self.row_says_new(path));
        let (open, menu) = self.bound(id).map_or((false, true), |b| (b.open, b.menu));
        let old: HashMap<String, BoundId> = old_children
            .iter()
            .filter_map(|c| self.bound(*c).map(|b| (b.key.clone(), *c)))
            .collect();
        let viewer = self.viewer.clone();
        let window = self.window.clone();
        let offer = Offer {
            space,
            viewer: &viewer,
            window: &window,
            depth,
        };
        let held = self.lists_of(id);
        let walked = self
            .bound_mut(id)
            .into_iter()
            .flat_map(|b| &mut b.colls)
            .filter_map(CollSeen::take_walk)
            .collect();
        let mut builder = Builder {
            live: self,
            core,
            id,
            old,
            new: Vec::new(),
            loops: Vec::new(),
        };
        let prefix = (id != ROOT).then_some(key.as_str());
        // A call that fails for want of a reading that has not arrived draws its waiting state,
        // and one that cannot be shown at all draws a failed state naming it; either way the
        // rest of the tree stands, so one place's failure causes no other place to fail.
        let rendered = core.render_boundary_waiting(
            &key,
            &target,
            &args,
            offer,
            Some(Scoped {
                walked,
                prefix,
                says_new,
                open,
                menu,
                boundaries: Some(&mut builder),
            }),
        );
        let Builder {
            old, new, loops, ..
        } = builder;
        if again
            && let Ok((waiting, crate::render::Waited::Yes)) = &rendered
            && self.bound(id).is_some_and(|b| b.rendered)
        {
            self.keep_drawn(id, &old_children, &new, waiting);
            return Ok(None);
        }
        let rendered = rendered.map(|(rendered, _)| rendered);
        for list in held {
            if !self.row_changes.contains_key(&list) {
                self.remove_list(&list);
            }
        }
        // Calls that are gone take their subtrees with them.
        let kept: HashSet<BoundId> = new.iter().copied().collect();
        for gone in old.values().filter(|c| !kept.contains(c)) {
            self.drop_bound(*gone);
        }
        let rendered = rendered?;
        self.count_render(id);
        let Rendered {
            root,
            reads,
            colls,
            space_reads,
            person_reads,
            retained,
            state_reads,
            state_seen,
            changes_at,
            shown,
            spot,
        } = rendered;
        // A view over a list reads each item's fields once per expression that uses them (a
        // count and a filter), tens of thousands of reads: duplicates go by hash, not a sort.
        let reads = distinct(reads);
        // So does it read the view state slot of each item of another app's reading, once per
        // expression that reads the item: one is kept of each.
        let state_reads = distinct(state_reads);
        let state_seen = last_seen(state_seen);
        if let Some(mut b) = self.bounds.get_mut(id).and_then(Option::take) {
            self.index.remove(id, &b);
            self.to_release.append(&mut b.retained);
            b.children = new;
            b.reads = reads;
            b.colls = colls;
            b.loops = loops;
            b.space_reads = space_reads;
            b.person_reads = person_reads;
            b.state_reads = state_reads;
            b.state_seen = state_seen;
            b.changes_at = changes_at;
            b.shown = shown;
            b.spot = spot;
            b.retained = retained;
            b.says_new = says_new;
            b.rendered = true;
            self.index.add(id, &b);
            if let Some(slot) = self.bounds.get_mut(id) {
                *slot = Some(b);
            }
        }
        self.dirty.remove(id);
        Ok(Some(root))
    }

    /// The boundary `id` drew its content, and its run again waits on a reading on its way
    /// (`waiting`, the waiting state it would draw): what the run built before it waited goes
    /// (the calls of `made` not among the boundary's `drawn` ones), the calls it drew before
    /// stand, and it runs again on what wakes a waiting view.
    fn keep_drawn(
        &mut self,
        id: BoundId,
        drawn: &[BoundId],
        made: &[BoundId],
        waiting: &crate::render::Rendered,
    ) {
        for call in made.iter().filter(|call| !drawn.contains(call)) {
            self.drop_bound(*call);
        }
        if let Some(mut b) = self.bounds.get_mut(id).and_then(Option::take) {
            self.index.remove(id, &b);
            b.state_reads.extend(waiting.state_reads.iter().cloned());
            b.state_seen.extend(waiting.state_seen.iter().cloned());
            self.index.add(id, &b);
            if let Some(slot) = self.bounds.get_mut(id) {
                *slot = Some(b);
            }
        }
        self.dirty.remove(id);
    }

    /// The virtual lists the boundary `id` holds. One its next render no longer builds left the
    /// tree, and the rows it kept for the person go with it: a list there again is a new one.
    fn lists_of(&self, id: BoundId) -> Vec<String> {
        self.lists_by_holder
            .get(&id)
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }

    pub(super) fn insert_list(&mut self, key: String, list: Virtual) {
        let _ = self.remove_list(&key);
        self.lists_by_holder
            .entry(list.holder)
            .or_default()
            .insert(key.clone());
        for &(_, row_id) in &list.built {
            self.row_in_list.insert(row_id, key.clone());
        }
        self.lists.insert(key, list);
    }

    pub(super) fn remove_list(&mut self, key: &str) -> Option<Virtual> {
        let old = self.lists.remove(key)?;
        if self.lists_by_holder.get_mut(&old.holder).is_some_and(|k| {
            k.remove(key);
            k.is_empty()
        }) {
            self.lists_by_holder.remove(&old.holder);
        }
        for &(_, row_id) in &old.built {
            if self.row_in_list.get(&row_id).map(String::as_str) == Some(key) {
                self.row_in_list.remove(&row_id);
            }
        }
        Some(old)
    }

    pub(super) fn remove_lists_of(&mut self, id: BoundId) {
        for key in self.lists_of(id) {
            self.remove_list(&key);
        }
    }

    // All children, including rows materialized after a scroll or a
    // collection edit, start in their caller's space. Layout can still
    // give a child its own offer on a subsequent pass.
    fn add_bound(&mut self, holder: BoundId, mut b: Bound) -> BoundId {
        if let Some(parent) = self.bound(holder) {
            b.space = parent.space;
        }
        let key = b.key.clone();
        let id = if let Some(id) = self.free.pop() {
            if let Some(slot) = self.bounds.get_mut(id) {
                *slot = Some(b);
            }
            id
        } else {
            self.bounds.push(Some(b));
            self.bounds.len().saturating_sub(1)
        };
        self.by_key.insert(key, id);
        id
    }

    /// Forget a boundary and every boundary inside it.
    fn drop_bound(&mut self, id: BoundId) {
        let Some(mut b) = self.bounds.get_mut(id).and_then(Option::take) else {
            return;
        };
        self.index.remove(id, &b);
        self.dirty.remove(id);
        for rows in self.shown.values_mut() {
            rows.remove(&id);
        }
        self.to_release.append(&mut b.retained);
        if self.by_key.get(&b.key) == Some(&id) {
            self.by_key.remove(&b.key);
        }
        self.forget_rows_of(id);
        self.free.push(id);
        for child in b.children {
            self.drop_bound(child);
        }
    }

    /// Forget what a boundary rendered: it renders again when it is shown.
    fn unrender(&mut self, id: BoundId) {
        let children = match self.bound(id) {
            Some(b) => b.children.clone(),
            None => return,
        };
        for child in children {
            self.drop_bound(child);
        }
        self.remove_lists_of(id);
        if let Some(mut b) = self.bounds.get_mut(id).and_then(Option::take) {
            self.index.remove(id, &b);
            self.to_release.append(&mut b.retained);
            b.children.clear();
            b.reads.clear();
            b.colls.clear();
            b.loops.clear();
            b.space_reads.clear();
            b.person_reads = false;
            b.state_reads.clear();
            b.changes_at = None;
            b.rendered = false;
            if let Some(slot) = self.bounds.get_mut(id) {
                *slot = Some(b);
            }
        }
        self.dirty.remove(id);
    }

    pub fn release(&mut self, core: &Core) {
        let mut frames = core.frames.borrow_mut();
        for r in self.to_release.drain(..) {
            frames.release(r);
        }
    }

    /// Release everything the view holds.
    pub fn release_all(&mut self, core: &Core) {
        core.view_states.borrow_mut().release_scoped(
            &self.window,
            &self.viewer,
            std::iter::empty(),
        );
        for b in self.bounds.iter_mut().flatten() {
            self.to_release.append(&mut b.retained);
        }
        self.release(core);
    }

    // the tree

    fn node_at(&self, path: &[usize]) -> Option<&UiNode> {
        path.iter()
            .try_fold(&self.tree, |node, i| node.children.get(*i))
    }

    fn node_at_mut(&mut self, path: &[usize]) -> Option<&mut UiNode> {
        path.iter()
            .try_fold(&mut self.tree, |node, i| node.children.get_mut(*i))
    }

    /// The keys from the root down to the node at `path`, the node included.
    fn keys_at(&self, path: &[usize]) -> Vec<String> {
        let mut out = vec![self.tree.key.clone()];
        let mut node = &self.tree;
        for i in path {
            let Some(next) = node.children.get(*i) else {
                break;
            };
            out.push(next.key.clone());
            node = next;
        }
        out
    }

    /// Record where each boundary inside `id` (itself included) sits now.
    fn refresh_paths(&mut self, id: BoundId) {
        let Some(path) = self.bound(id).map(|b| b.path.clone()) else {
            return;
        };
        let mut found: Vec<(BoundId, Vec<usize>)> = Vec::new();
        if let Some(node) = self.node_at(&path) {
            let mut at = path.clone();
            collect_paths(&self.by_key, node, &mut at, &mut found, id == ROOT);
        }
        let mut ahead: Vec<BoundId> = Vec::new();
        for (child, path) in found {
            // Only a row answers to the divider over it: it is built again when one comes or
            // goes, so a mark it drew for being new goes with it.
            let says_new = self.row_says_new(&path);
            let Some(b) = self.bound_mut(child) else {
                continue;
            };
            if b.lazy {
                if b.says_new != says_new {
                    ahead.push(child);
                }
                b.says_new = says_new;
            }
            b.path = path;
        }
        self.dirty.extend(ahead);
    }

    fn unseen_at(&self, list: &UiNode) -> Option<usize> {
        let Value::Ref(unseen) = list.props.get(crate::render::UNSEEN_FROM)? else {
            return None;
        };
        self.lists
            .get(&list.key)?
            .place(unseen.target.item.as_deref()?)
    }

    pub(crate) fn unseen_row(&self, list: &str) -> Option<usize> {
        self.unseen_at(self.list_node(list)?)
    }

    /// Whether the row at `path` stands in the unseen part of its list, under the divider where
    /// that part starts: the divider says which rows are new, so a row there says it no further.
    ///
    /// A list holds only the rows built, so a row's node stands at its place among them: what
    /// it is a row of is the index the list gave it ([`crate::live::virtual_rows`]).
    fn row_says_new(&self, path: &[usize]) -> bool {
        let Some((&place, above)) = path.split_last() else {
            return false;
        };
        let Some(list) = self.node_at(above) else {
            return false;
        };
        if !crate::view::is_virtual(&list.kind) {
            return false;
        }
        let Some(start) = self.unseen_at(list) else {
            return false;
        };
        let Some(index) = self.lists.get(&list.key).and_then(|rows| rows.row(place)) else {
            return false;
        };
        index >= start
    }

    /// Whether the `fragment` of boundary `id`, at `path`, is still the node the tree holds
    /// there for it: a `fragment` keyed by the boundary's own key, and whose key this boundary
    /// is the one that stands for. False for a boundary whose branch of the view has since
    /// left the tree, which has nowhere to write.
    ///
    /// The key alone is not enough. Two calls of one view can stand at once (a view drawn in
    /// two branches, a row called twice), and a boundary freed and handed to another call can
    /// keep a key the tree now holds elsewhere. Asking [`Self::by_key`] whose the fragment is,
    /// and refusing when it is not this boundary's, keeps a stale boundary from writing over
    /// the content the boundary there now owns.
    fn placed(&self, id: BoundId, path: &[usize]) -> bool {
        let Some(b) = self.bound(id) else {
            return false;
        };
        self.by_key.get(&b.key) == Some(&id)
            && self
                .node_at(path)
                .is_some_and(|node| node.kind == "fragment" && node.key == b.key)
    }

    /// Re-run every boundary that is stale, outermost first, and return the patches that
    /// bring the tree up to date.
    pub fn poll(&mut self, core: &Rc<Core>) -> Result<Vec<Patch>, RuntimeError> {
        // What this pass reads for the collections and rows it re-runs is a render's read too.
        let _drawn = crate::store::drawing_view();
        let _for = core.draw_for(&self.viewer);
        let mut patches = Vec::new();
        self.follow_collections(core, &mut patches)?;
        // The rows about to be rendered again read what links to them once for their page, not
        // once for each row: a place switch marks every row it shows stale.
        let page = !self.dirty.is_empty();
        if page {
            self.prefetch_dirty_rows(core);
        }
        while let Some(id) = self.next_dirty() {
            if let Err(error) = self.rerender(core, id, &mut patches) {
                if page {
                    core.release_links();
                }
                return Err(error);
            }
        }
        if page {
            core.release_links();
        }
        self.mine_items.clear();
        let reads = self
            .bounds
            .iter()
            .flatten()
            .flat_map(|b| b.state_reads.iter().map(|(key, _)| key));
        core.view_states
            .borrow_mut()
            .release_scoped(&self.window, &self.viewer, reads);
        Ok(patches)
    }

    /// The page the stale rows of virtual lists read what links to them from: the resources those
    /// rows show, read in one ask when a row first needs them.
    fn prefetch_dirty_rows(&self, core: &Core) {
        let mut ats: Vec<crate::value::ResourceRef> = Vec::new();
        for rows in self.lists.values() {
            for item in rows.refs_of(core, &self.dirty) {
                let crate::value::Value::Ref(item) = item else {
                    continue;
                };
                if !ats
                    .iter()
                    .any(|seen| seen.id_string() == item.target.id_string())
                {
                    ats.push(item.target.as_ref().clone());
                }
            }
        }
        core.prefetch_links(&ats);
    }

    /// The stale boundary to re-run next: the shallowest rendered one. A stale row that is not
    /// shown just waits.
    fn next_dirty(&mut self) -> Option<BoundId> {
        let pending = std::mem::take(&mut self.dirty.unindexed);
        for id in pending {
            if !self.dirty.contains(id) {
                continue;
            }
            match self.bound(id) {
                Some(b) if b.rendered => self.dirty.index(id, b.depth),
                _ => {
                    self.dirty.remove(id);
                }
            }
        }
        while let Some(&(depth, id)) = self.dirty.by_depth.first() {
            match self.bound(id) {
                Some(b) if b.rendered && b.depth == depth => return Some(id),
                Some(b) if b.rendered => self.dirty.index(id, b.depth),
                _ => {
                    self.dirty.remove(id);
                }
            }
        }
        None
    }

    fn rerender(
        &mut self,
        core: &Rc<Core>,
        id: BoundId,
        patches: &mut Vec<Patch>,
    ) -> Result<(), RuntimeError> {
        let Some(path) = self.bound(id).map(|b| b.path.clone()) else {
            return Ok(());
        };
        // A boundary writes into its own `fragment`, and nowhere else. Its path is a cached
        // trail of child indices, so it can outlive the node it named: when a branch of the
        // view swaps (a preset that lays the shell another way), the `fragment` the boundary
        // was made for leaves the tree while the boundary itself stays behind, rendered and
        // reading what changed. Its path is then the empty trail of a boundary that was never
        // placed, and an empty path names the root: writing there would put this one call's
        // content where the whole view's belongs, and the screen would show that call alone.
        // A boundary whose fragment the tree no longer holds has nothing to update; what is
        // drawn is drawn by whichever boundary holds the branch now, and the call makes a
        // boundary anew when the branch comes back.
        if id != ROOT && !self.placed(id, &path) {
            self.drop_bound(id);
            return Ok(());
        }
        self.reused.clear();
        self.row_changes.clear();
        let rendered = {
            let _phase = tilo_resource::profiling::Phase::start("tl.view.render");
            self.render_again(core, id, true)
        };
        let new_content = match rendered {
            Ok(Some(tree)) => tree,
            // It waits on a reading, and what it drew stands until that comes.
            Ok(None) => {
                self.row_changes.clear();
                self.reused.clear();
                return Ok(());
            }
            Err(e) => {
                self.dirty.remove(id);
                self.row_changes.clear();
                self.release(core);
                return Err(e);
            }
        };
        let reused = std::mem::take(&mut self.reused);
        let row_changes = std::mem::take(&mut self.row_changes);
        // The node under the boundary: the whole tree for the root, else the fragment's child.
        let (parent_keys, old) = if id == ROOT {
            (
                Vec::new(),
                std::mem::replace(&mut self.tree, UiNode::empty("fragment", "")),
            )
        } else {
            let keys = self.keys_at(&path);
            let Some(fragment) = self.node_at_mut(&path) else {
                return Ok(());
            };
            let old = std::mem::take(&mut fragment.children);
            (
                keys,
                old.into_iter()
                    .next()
                    .unwrap_or_else(|| UiNode::empty("fragment", "")),
            )
        };
        let mut old = old;
        let _diffing = tilo_resource::profiling::Phase::start("tl.view.diff");
        let mut kept: HashMap<String, Vec<UiNode>> = HashMap::new();
        if !reused.is_empty() {
            take_reused(&mut old, &reused, &mut kept);
        }
        let mut new_content = new_content;
        if self.place_asks > 0 {
            crate::view::stamp_asks(
                &mut new_content,
                self.place_asks,
                &mut Vec::new(),
                &mut Vec::new(),
            );
        }
        let same = |a: Retained, b: Retained| {
            let frames = core.frames.borrow();
            frames.retained(a) == frames.retained(b)
        };
        if id == ROOT {
            patches.extend(crate::view::diff_with(
                &old,
                &new_content,
                &same,
                &row_changes,
            ));
        } else {
            diff_at(
                &parent_keys,
                &old,
                &new_content,
                (&same, &row_changes),
                patches,
            );
        }
        if !kept.is_empty() {
            put_reused(&mut new_content, &mut kept);
        }
        if id == ROOT {
            self.tree = new_content;
        } else if let Some(fragment) = self.node_at_mut(&path) {
            fragment.children = vec![new_content];
        }
        self.refresh_paths(id);
        self.release(core);
        Ok(())
    }

    // rows that follow their collection

    /// Apply the steps heard for the rows of loops: each row inserted or removed is a patch, and
    /// the boundary that holds the loop does not run. Rows whose steps do not fit what they
    /// hold, or whose count then differs from the collection's, are built again by their
    /// boundary instead.
    fn follow_collections(
        &mut self,
        core: &Rc<Core>,
        patches: &mut Vec<Patch>,
    ) -> Result<(), RuntimeError> {
        let pending = coalesce_moved(std::mem::take(&mut self.pending));
        let mut followed: Vec<(BoundId, Rc<LoopRows>)> = Vec::new();
        for step in pending {
            let held = self
                .bound(step.holder)
                .is_some_and(|b| b.loops.iter().any(|rows| Rc::ptr_eq(rows, &step.rows)));
            // The rows of a virtual list take their steps even when their holder runs again:
            // it then finds them as the listing is, and keeps them.
            let virtual_rows = self.lists.contains_key(&step.rows.parent);
            if !held || (self.dirty.contains(step.holder) && !virtual_rows) {
                continue;
            }
            if !self.splice_rows(core, &step, patches)? {
                self.dirty.insert(step.holder);
                self.lose_rows(&step.rows.parent);
                continue;
            }
            if !followed
                .iter()
                .any(|(_, rows)| Rc::ptr_eq(rows, &step.rows))
            {
                followed.push((step.holder, step.rows));
            }
        }
        for (holder, rows) in followed {
            // A virtual list's rows stand for the listing as it is once they fit it, so they
            // are checked even when their holder runs again.
            let check = !self.dirty.contains(holder) || self.lists.contains_key(&rows.parent);
            if check && !self.rows_fit(core, holder, &rows) {
                // The rows the host holds are the ones the list built, unchanged: the holder
                // runs again and gives the host the steps between them and the listing as it
                // is now, so its rows move rather than being read anew.
                self.dirty.insert(holder);
            }
        }
        self.release(core);
        Ok(())
    }

    /// Apply one change's steps to the rows of a loop. False when they do not fit the rows.
    fn splice_rows(
        &mut self,
        core: &Rc<Core>,
        step: &Pending,
        patches: &mut Vec<Patch>,
    ) -> Result<bool, RuntimeError> {
        let rows = &step.rows;
        if self.lists.contains_key(&rows.parent) {
            return self.splice_virtual(core, step, patches);
        }
        let Some(at) = self.node_path_in(step.holder, &rows.parent) else {
            return Ok(false);
        };
        let Steps::Splices(step_splices) = &step.steps else {
            return Ok(false);
        };
        let parent = self.keys_at(&at);
        let mut from = usize::MAX;
        let mut splices = step_splices.iter().peekable();
        while let Some(splice) = splices.next() {
            let patch = match splice {
                // A removal and an insertion of the same item: the row moves, kept as it is.
                Splice::Remove { at: index, item }
                    if splices.peek().is_some_and(
                        |next| matches!(next, Splice::Insert { item: to, .. } if to == item),
                    ) =>
                {
                    let Some(Splice::Insert { at: to, .. }) = splices.next() else {
                        return Ok(false);
                    };
                    let key = rows.row_key(item);
                    let Some(row) = self.take_row(&at, *index, &key) else {
                        return Ok(false);
                    };
                    match self.node_at_mut(&at) {
                        Some(node) if *to <= node.children.len() => node.children.insert(*to, row),
                        _ => return Ok(false),
                    }
                    from = from.min(*index).min(*to);
                    Patch::Move {
                        parent: parent.clone(),
                        key,
                        from: *index,
                        to: *to,
                    }
                }
                Splice::Remove { at: index, item } => {
                    let key = rows.row_key(item);
                    if self.take_row(&at, *index, &key).is_none() {
                        return Ok(false);
                    }
                    if let Some(&id) = self.by_key.get(&key) {
                        self.drop_bound(id);
                        if let Some(holder) = self.bound_mut(step.holder) {
                            holder.children.retain(|child| *child != id);
                        }
                    }
                    from = from.min(*index);
                    Patch::Remove {
                        parent: parent.clone(),
                        key,
                        at: None,
                    }
                }
                Splice::Insert { at: index, item } => {
                    let Some(node) = self.insert_row(core, step, (&at, *index), item)? else {
                        return Ok(false);
                    };
                    from = from.min(*index);
                    Patch::Insert {
                        parent: parent.clone(),
                        index: *index,
                        node,
                    }
                }
            };
            patches.push(patch);
        }
        if from != usize::MAX {
            self.renumber_rows(&at, rows, from, step_splices.len());
        }
        Ok(true)
    }

    /// Take the row keyed `key` out of the node at `at`, where it is the `index`th child.
    /// `None` when it is not there.
    fn take_row(&mut self, at: &[usize], index: usize, key: &str) -> Option<UiNode> {
        let node = self.node_at_mut(at)?;
        if node.children.get(index)?.key != key {
            return None;
        }
        Some(node.children.remove(index))
    }

    /// Insert the row of `item` as the `index`th child of the node at `at`, a boundary of
    /// `step`'s holder, rendered unless it waits to be shown. Returns its node, or `None`
    /// when it does not fit: there is no such place, or the item has a row already.
    fn insert_row(
        &mut self,
        core: &Rc<Core>,
        step: &Pending,
        (at, index): (&[usize], usize),
        item: &str,
    ) -> Result<Option<UiNode>, RuntimeError> {
        let rows = &step.rows;
        let (key, args) = rows.row(core, item);
        let len = self.node_at(at).map_or(0, |node| node.children.len());
        if index > len || self.by_key.contains_key(&key) {
            return Ok(None);
        }
        let lazy = rows.rows.lazy && self.lazy_rows;
        let path = [at, &[index]].concat();
        let stub = rows.rows.stub(&key, args);
        let mut bound = Bound::new(stub, lazy);
        bound.path.clone_from(&path);
        let id = self.add_bound(step.holder, bound);
        if let Some(holder) = self.bound_mut(step.holder) {
            holder.children.push(id);
        }
        if let Some(node) = self.node_at_mut(at) {
            node.children
                .insert(index, rows.rows.fragment(key, Vec::new()));
        }
        if !lazy {
            let place = Some((Rc::clone(&rows.coll), index));
            self.render_row(core, id, place)?;
            if rows.rows.lazy {
                self.shown
                    .entry(rows.parent.clone())
                    .or_default()
                    .insert(id);
            }
        }
        Ok(self.node_at(&path).cloned())
    }

    /// Render the row `id` into its `fragment`, at its path, telling the view where it stands
    /// among the rows of `place`: the list's rows and the row's place in them.
    fn render_row(
        &mut self,
        core: &Rc<Core>,
        id: BoundId,
        place: Option<(Rc<crate::value::CollRef>, usize)>,
    ) -> Result<(), RuntimeError> {
        self.reused.clear();
        let outer = core.row_place.replace(place);
        let content = self.render(core, id);
        core.row_place.replace(outer);
        self.reused.clear();
        // A row's first render has nothing to diff: lists inside it start as they are.
        self.row_changes.clear();
        let content = content?;
        let path = self.bound(id).map(|b| b.path.clone()).unwrap_or_default();
        if let Some(fragment) = self.node_at_mut(&path) {
            fragment.children = vec![content];
        }
        self.refresh_paths(id);
        Ok(())
    }

    /// Bring the paths of the rendered rows of a loop up to date after steps at `from` and
    /// after moved each by at most `moved` places. Of a `list`'s rows only those shown are
    /// rendered: the work is in the rows on screen, not in the length of the list.
    fn renumber_rows(&mut self, at: &[usize], rows: &LoopRows, from: usize, moved: usize) {
        let depth = at.len();
        let Some(node) = self.node_at(at) else {
            return;
        };
        let place = |key: &str, hint: usize| {
            let near = hint.saturating_sub(moved)..=hint.saturating_add(moved);
            near.into_iter()
                .find(|i| node.children.get(*i).is_some_and(|row| row.key == key))
                .or_else(|| node.children.iter().position(|row| row.key == key))
        };
        let mut found: Vec<(BoundId, usize)> = Vec::new();
        if rows.rows.lazy && self.lazy_rows {
            for &id in self.shown.get(&rows.parent).into_iter().flatten() {
                let Some(b) = self.bound(id) else {
                    continue;
                };
                let hint = b.path.get(depth).copied().unwrap_or(from);
                if let Some(index) = place(&b.key, hint) {
                    found.push((id, index));
                }
            }
        } else {
            for (index, row) in node.children.iter().enumerate().skip(from) {
                if let Some(&id) = self.by_key.get(&row.key) {
                    found.push((id, index));
                }
            }
        }
        for (id, index) in found {
            self.set_index(id, depth, index);
        }
    }

    /// Set the step at `depth` of the paths of boundary `id` and those inside it to `index`.
    fn set_index(&mut self, id: BoundId, depth: usize, index: usize) {
        let children = match self.bound_mut(id) {
            Some(b) => {
                if let Some(step) = b.path.get_mut(depth) {
                    *step = index;
                }
                b.children.clone()
            }
            None => return,
        };
        for child in children {
            self.set_index(child, depth, index);
        }
    }

    /// Whether the rows of a loop are as many as its collection's items.
    fn rows_fit(&mut self, core: &Core, holder: BoundId, rows: &LoopRows) -> bool {
        if self.lists.contains_key(&rows.parent) {
            return self.virtual_fits(core, rows);
        }
        let Ok(listing) = core.listing_as_read(&rows.coll) else {
            return false;
        };
        self.node_path_in(holder, &rows.parent)
            .and_then(|at| self.node_at(&at))
            .is_some_and(|node| node.children.len() == listing.len())
    }

    /// The path of the node keyed `key` in boundary `holder`'s tree: where it was last found if
    /// it is still there, else searched for.
    fn node_path_in(&self, holder: BoundId, key: &str) -> Option<Vec<usize>> {
        let cached = self.list_paths.borrow().get(key).cloned();
        if let Some(path) = cached.filter(|path| self.node_at(path).is_some_and(|n| n.key == key)) {
            return Some(path);
        }
        let b = self.bound(holder)?;
        let base = self.node_at(&b.path)?;
        let node = base.find(key)?;
        let path = [b.path.as_slice(), &path_to(base, node)?].concat();
        self.list_paths
            .borrow_mut()
            .insert(key.to_owned(), path.clone());
        Some(path)
    }

    // lists

    /// The node with `key`: searched within the boundary whose key prefixes it, so a press in
    /// one row of a long list does not walk the whole tree.
    pub fn find(&self, key: &str) -> Option<&UiNode> {
        // A view call's own node is where its boundary is.
        if let Some(node) = self
            .by_key
            .get(key)
            .and_then(|id| self.bound(*id))
            .and_then(|b| self.node_at(&b.path))
            .filter(|n| n.key == key)
        {
            return Some(node);
        }
        let mut rest = key;
        while let Some((prefix, _)) = rest.rsplit_once('~') {
            if let Some(b) = self.by_key.get(prefix).and_then(|id| self.bound(*id))
                && let Some(node) = self.node_at(&b.path)
            {
                if let Some(found) = node.find(key) {
                    return Some(found);
                }
                break;
            }
            rest = prefix;
        }
        // Anything else (the root view's own nodes, an anchored node in any boundary) is found
        // by walking the tree once; where it was is kept, and checked before it is used again.
        if let Some(node) = self
            .found_paths
            .borrow()
            .get(key)
            .and_then(|path| self.node_at(path))
            .filter(|n| n.key == key)
        {
            return Some(node);
        }
        let node = self.tree.find(key)?;
        if let Some(path) = path_to(&self.tree, node) {
            self.found_paths.borrow_mut().insert(key.to_owned(), path);
        }
        Some(node)
    }

    /// The list with key `list`. A host asks for its rows one by one as they scroll into
    /// view, so the list's place is kept rather than searched for in the whole tree each time.
    fn list_node(&self, list: &str) -> Option<&UiNode> {
        let is_it = |n: &&UiNode| n.key == list && crate::view::is_virtual(&n.kind);
        let cached = self.list_paths.borrow().get(list).cloned();
        if let Some(node) = cached.and_then(|path| self.node_at(&path)).filter(is_it) {
            return Some(node);
        }
        let node = self
            .find(list)
            .filter(|n| crate::view::is_virtual(&n.kind))?;
        if let Some(path) = path_to(&self.tree, node) {
            self.list_paths.borrow_mut().insert(list.to_owned(), path);
        }
        Some(node)
    }

    pub fn list_len(&self, list: &str) -> Option<usize> {
        if let Some(rows) = self.lists.get(list) {
            return Some(rows.len);
        }
        self.list_node(list).map(|n| n.children.len())
    }

    /// The list's length, as reading a row of it left it ([`Virtual::settle_len`]).
    pub fn settle_len(&mut self, list: &str) {
        if let Some(rows) = self.lists.get_mut(list) {
            rows.settle_len();
        }
    }

    pub fn row_key(&self, list: &str, index: usize) -> Option<String> {
        if let Some(rows) = self.lists.get(list) {
            return rows.key(index);
        }
        self.list_node(list)?
            .children
            .get(index)
            .map(|row| row.key.clone())
    }

    /// Render row `index` of `list` if it is a view call that was not rendered yet.
    pub fn show_row(
        &mut self,
        core: &Rc<Core>,
        list: &str,
        index: usize,
    ) -> Result<Option<String>, RuntimeError> {
        let _for = core.draw_for(&self.viewer);
        if self.lists.contains_key(list) {
            return self.show_virtual(core, list, index);
        }
        let Some(key) = self.row_key(list, index) else {
            return Ok(None);
        };
        let Some(&id) = self.by_key.get(&key) else {
            // An ordinary node: it was rendered with the list.
            return Ok(Some(key));
        };
        if self.bound(id).is_some_and(|b| b.rendered) {
            return Ok(Some(key));
        }
        // The row's place: the list's and its index. Rows inserted or removed before it since
        // it was laid out moved it.
        let list_at = self.list_paths.borrow().get(list).cloned();
        if let (Some(mut path), Some(b)) = (list_at, self.bound_mut(id)) {
            path.push(index);
            b.path = path;
        }
        if let Err(e) = self.render_row(core, id, None) {
            self.release(core);
            return Err(e);
        }
        self.shown.entry(list.to_owned()).or_default().insert(id);
        self.shown_keys.insert(key.clone(), list.to_owned());
        self.release(core);
        Ok(Some(key))
    }

    /// The page of rows the host is about to build: the resources the rows `range` of `list`
    /// show. What links to them is read once for the page when a row first reads it, not once
    /// for each row.
    pub fn prefetch_links(&self, core: &Core, list: &str, range: std::ops::Range<usize>) {
        let ats = self
            .lists
            .get(list)
            .map(|rows| rows.refs(core, range))
            .unwrap_or_default();
        core.prefetch_links(&ats);
    }

    /// Forget the rendered rows of `list` outside `keep`: they render again when shown.
    /// Returns the patches that empty them.
    pub fn hide_rows(
        &mut self,
        core: &Core,
        list: &str,
        keep: std::ops::Range<usize>,
    ) -> Vec<Patch> {
        if self.lists.contains_key(list) {
            return self.hide_virtual(core, list, &keep);
        }
        let Some(node) = self.list_node(list) else {
            return Vec::new();
        };
        let kept: HashSet<&str> = node
            .children
            .get(keep.start.min(node.children.len())..keep.end.min(node.children.len()))
            .unwrap_or_default()
            .iter()
            .map(|row| row.key.as_str())
            .collect();
        // Only the rows the host showed can be hidden: the work is in the rows on screen, not in
        // the length of the list.
        let rows: Vec<String> = self
            .shown
            .get(list)
            .into_iter()
            .flatten()
            .filter_map(|&id| self.bound(id))
            .filter(|b| !kept.contains(b.key.as_str()))
            .map(|b| b.key.clone())
            .collect();
        let mut patches = Vec::new();
        for key in rows {
            let Some(&id) = self.by_key.get(&key) else {
                continue;
            };
            if !self.bound(id).is_some_and(|b| b.rendered && b.lazy) {
                continue;
            }
            let path = self.bound(id).map(|b| b.path.clone()).unwrap_or_default();
            let keys = self.keys_at(&path);
            // Only a row whose own `fragment` the tree still holds has rows to hide: a row kept
            // behind by a list the view no longer draws has nowhere to write, and hiding it would
            // empty whatever stands at its stale path.
            if self.placed(id, &path)
                && let Some(fragment) = self.node_at_mut(&path)
            {
                for child in std::mem::take(&mut fragment.children) {
                    patches.push(Patch::Remove {
                        parent: keys.clone(),
                        key: child.key,
                        at: None,
                    });
                }
            }
            self.unrender(id);
            if let Some(rows) = self.shown.get_mut(list) {
                rows.remove(&id);
            }
            self.shown_keys.remove(&key);
        }
        // A row the list no longer holds is shown nowhere.
        let by_key = &self.by_key;
        self.shown_keys
            .retain(|key, of| of != list || by_key.contains_key(key));
        self.release(core);
        patches
    }
}

/// Renders the view calls met while building one boundary's tree.
struct Builder<'a> {
    live: &'a mut Live,
    core: &'a Rc<Core>,
    /// The boundary being built.
    id: BoundId,
    /// The boundary's calls at its last render, by key.
    old: HashMap<String, BoundId>,
    /// Its calls now, in order.
    new: Vec<BoundId>,
    /// The loops over collections whose rows it holds.
    loops: Vec<Rc<LoopRows>>,
}

impl Builder<'_> {
    /// Run the call `id` (keyed `key`) this boundary made before again. One that drew its content
    /// and now waits on a reading on its way keeps what it drew, as a boundary run again on its
    /// own does: the screen's view running again for a change of its own never trades a window
    /// for the waiting state under the person's hand.
    fn again(&mut self, id: BoundId, key: &str) -> Result<Vec<UiNode>, RuntimeError> {
        let Some(tree) = self.live.render_again(self.core, id, true)? else {
            self.live.reused.insert(key.to_owned());
            return Ok(Vec::new());
        };
        Ok(vec![tree])
    }
}

impl Boundaries for Builder<'_> {
    fn rows(&mut self, rows: LoopRows) {
        self.loops.push(Rc::new(rows));
    }

    fn virtualizes(&self) -> bool {
        self.live.lazy_rows
    }

    fn virtual_rows(&mut self, rows: VirtualRows) -> Result<Vec<UiNode>, RuntimeError> {
        self.build_virtual(rows)
    }

    fn boundary(&mut self, stub: Stub<'_>) -> Result<Vec<UiNode>, RuntimeError> {
        let lazy = stub.lazy && self.live.lazy_rows;
        if let Some(&id) = self.old.get(stub.key) {
            let same = self.live.bound(id).is_some_and(|b| {
                b.target.module == stub.target.module
                    && b.target.export == stub.target.export
                    && b.args == stub.args
            });
            if same {
                let (rendered, dirty, opened, menu) = self
                    .live
                    .bound(id)
                    .map_or((false, false, false, true), |b| {
                        (b.rendered, self.live.dirty.contains(id), b.open, b.menu)
                    });
                self.new.push(id);
                if opened != stub.open || menu != stub.menu {
                    // The row it stands in opened or closed into its item, or its menu was
                    // asked for or let go: the call runs again, its tree holding the item's
                    // document or menu or not.
                    if let Some(b) = self.live.bound_mut(id) {
                        b.open = stub.open;
                        b.menu = stub.menu;
                    }
                    if !rendered && lazy {
                        return Ok(Vec::new());
                    }
                    return self.again(id, stub.key);
                }
                if rendered && !dirty {
                    // Unchanged: its subtree is kept as it is.
                    self.live.reused.insert(stub.key.to_owned());
                    return Ok(Vec::new());
                }
                if !rendered && lazy {
                    return Ok(Vec::new());
                }
                return self.again(id, stub.key);
            }
            // Another view or other arguments: a call of its own, which reads the room its
            // caller has until layout says what its own is.
            self.old.remove(stub.key);
            self.live.drop_bound(id);
            self.live.restarted = true;
        }
        // A row the host shows stays shown, whatever made its call anew: it renders where the
        // old call stood, so the row the host holds reads what it now says rather than nothing.
        let shown_in = lazy
            .then(|| self.live.shown_keys.get(stub.key).cloned())
            .flatten();
        let id = self.live.add_bound(self.id, Bound::new(stub, lazy));
        self.new.push(id);
        match shown_in {
            Some(list) => {
                self.live.shown.entry(list).or_default().insert(id);
            }
            None if lazy => return Ok(Vec::new()),
            None => {}
        }
        Ok(vec![self.live.render(self.core, id)?])
    }
}

/// Find the `fragment`s of boundaries below `node` (at `at`) and where they are. The walk does
/// not stop at a boundary: the ones inside it move with it.
/// The child indexes from `root` down to `node` (found by address).
fn path_to(root: &UiNode, node: &UiNode) -> Option<Vec<usize>> {
    if std::ptr::eq(root, node) {
        return Some(Vec::new());
    }
    for (i, child) in root.children.iter().enumerate() {
        if let Some(mut path) = path_to(child, node) {
            path.insert(0, i);
            return Some(path);
        }
    }
    None
}

fn collect_paths(
    by_key: &HashMap<String, BoundId>,
    node: &UiNode,
    at: &mut Vec<usize>,
    out: &mut Vec<(BoundId, Vec<usize>)>,
    is_root: bool,
) {
    if !is_root
        && node.kind == "fragment"
        && let Some(id) = by_key.get(&node.key)
    {
        out.push((*id, at.clone()));
    }
    for (i, child) in node.children.iter().enumerate() {
        at.push(i);
        collect_paths(by_key, child, at, out, false);
        at.pop();
    }
}

/// Take the subtrees of the kept view calls out of `node`, by key.
fn take_reused(
    node: &mut UiNode,
    reused: &HashSet<String>,
    out: &mut HashMap<String, Vec<UiNode>>,
) {
    if reused.contains(&node.key) {
        out.insert(node.key.clone(), std::mem::take(&mut node.children));
        return;
    }
    for child in &mut node.children {
        take_reused(child, reused, out);
    }
}

/// Put the kept subtrees back into the new tree.
fn put_reused(node: &mut UiNode, kept: &mut HashMap<String, Vec<UiNode>>) {
    if let Some(children) = kept.remove(&node.key) {
        node.children = children;
        return;
    }
    if kept.is_empty() {
        return;
    }
    for child in &mut node.children {
        put_reused(child, kept);
    }
}
