//! Collections read lazily, and what a view depends on of one.
//!
//! Code that reads a collection field gets a [`Value::Coll`]: the field, not a list of its
//! items. Its length, an item at an index, its first and its last item are read through the
//! store's listing ([`crate::store::Store::listing`]), shared, one at a time. A view records
//! each read as what it saw ([`CollSeen`]), and a change to the collection re-runs it only if
//! something it saw is no longer so: `messages.last()` depends on the last message, not on the
//! 10,000 before it, and builds one reference, not 10,000. An action reads the listing it
//! first read ([`crate::value::Pinned`]), so sending a reply reads the last message's page, not
//! the conversation. A run that journals its reads journals each read it makes of a collection,
//! and a replay answers those reads again from the journal.
//!
//! Wherever the items are needed as values (compared, stored, put into a list or a tuple) the
//! collection is read whole into a [`Value::List`], and the view then depends on the whole
//! collection, as before. A sort keeps the collection: the store lists its items in the order
//! asked for ([`Core::coll_ordered`]), so a list sorted by a field stays one list of the
//! collection, read a page at a time.

use std::rc::Rc;

use crate::core::{Args, Core, HResult, trap};
use crate::meta::FieldKind;
use crate::run::{JournalEntry, ListingRead};
use crate::store::{ChangeSummary, FieldRead, FieldSpec, Listing, Splice, Store, StoreError};
use crate::value::{CollRef, RefValue, Value};

/// What a view saw of one collection: its length, its first and last item, the item at each
/// index it read (an item by its id), and the item right before each item it asked for. It
/// still holds after a change when each is still what it was.
#[derive(Clone, Debug)]
pub(crate) struct CollSeen {
    pub coll: Rc<CollRef>,
    /// The collection's resource, as [`crate::value::ResourceRef::id_string`] writes it.
    pub resource: String,
    /// How long it is: the most it can hold while its filter checks items one by one as it
    /// reads them.
    pub len: Option<usize>,
    /// How many items a view counted it as holding, where it read the count to show it.
    pub count: Option<usize>,
    pub first: End,
    pub last: End,
    pub at: Vec<(usize, Rc<str>)>,
    /// The item read as the one right before each item a view asked for
    /// ([`crate::host_values::Imp::ListPrevious`]): a row's neighbour, which stays the one it
    /// saw while the rows ahead of them come and go.
    before: Vec<(Rc<str>, Option<Rc<str>>)>,
    /// Whether the listing held each item a view asked the place of, where the store answered
    /// without reading its items.
    holds: Vec<(Rc<str>, bool)>,
    /// The texts its items hold in a field, each once, where a view read them
    /// ([`Core::coll_values`]): a change to that field of any item runs it again when they are
    /// other texts now, and no other change to it does.
    pub values: Vec<(FieldSpec, Vec<String>)>,
    /// How many items were read one after the other from the first: a loop over the
    /// collection. Once it read them all, the view depends on the whole collection (a read of
    /// its field) and what it reads of it item by item is no longer kept.
    sweep: usize,
    whole: bool,
    walked: Option<Box<Walked>>,
}

/// The listing a frame read. Only an unabridged answer can stand for the
/// store's positions when a later change appends items to the end.
#[derive(Clone, Debug)]
pub(crate) struct ViewListing {
    coll: Rc<CollRef>,
    items: Rc<Listing>,
    source: Option<std::rc::Weak<Listing>>,
}

/// The identities a view walked to the end, in collection order. A later
/// render still reads fields and decides visibility for the current viewer.
#[derive(Clone, Debug)]
pub(crate) struct Walked {
    seen: ViewListing,
    added: Vec<String>,
}

impl Walked {
    fn continued(&self, now: &Rc<Listing>) -> Option<Rc<Listing>> {
        let before = &self.seen.items;
        if self.added.is_empty() {
            let source = self.seen.source.as_ref()?.upgrade()?;
            return Rc::ptr_eq(&source, now).then(|| Rc::clone(before));
        }
        let start = before.len();
        if !now.len_is_exact() || now.len() != start.checked_add(self.added.len())? {
            return None;
        }
        let mut items = before.items();
        if items.len() != start {
            return None;
        }
        // Check the tail against the store's current listing. A step that
        // does not fit, or an identity seen twice, requires the full listing.
        let mut added = std::collections::HashSet::with_capacity(self.added.len());
        for id in &self.added {
            let item = now.get(items.len())?;
            if &*item != id || !added.insert(id.as_str()) {
                return None;
            }
            items.push(item);
        }
        if items.get(..start)?.iter().any(|id| added.contains(&**id)) {
            return None;
        }
        Some(Rc::new(Listing::from_items(items)))
    }
}

impl CollSeen {
    fn new(coll: &Rc<CollRef>) -> Self {
        Self {
            coll: Rc::clone(coll),
            resource: coll.target.id_string(),
            len: None,
            count: None,
            first: End::Unread,
            last: End::Unread,
            at: Vec::new(),
            before: Vec::new(),
            holds: Vec::new(),
            values: Vec::new(),
            sweep: 0,
            whole: false,
            walked: None,
        }
    }

    /// Only explicit, contiguous appends preserve the part already read.
    /// A move, a removal or an unknown change makes the next read start afresh.
    pub(crate) fn follow(&mut self, change: &ChangeSummary) {
        if self.coll.target.doc != change.doc {
            return;
        }
        let Some(mut walked) = self.walked.take() else {
            return;
        };
        let key = crate::store::FieldKey::new(&self.coll.target, self.coll.field.clone());
        if let Some(steps) = change.listing(&key) {
            for step in steps {
                let Splice::Insert { at, item } = step else {
                    return;
                };
                if *at != walked.seen.items.len().saturating_add(walked.added.len()) {
                    return;
                }
                walked.added.push(item.clone());
            }
        } else if change.fields.is_empty()
            || change.unsaid(&key)
            || change.fields.iter().any(|f| {
                f.resource == self.resource
                    && (f.field == crate::store::ANY_FIELD || f.field == self.coll.field)
            })
        {
            return;
        }
        self.walked = Some(walked);
    }

    pub(crate) fn take_walk(&mut self) -> Option<Walked> {
        self.walked.take().map(|walk| *walk)
    }

    /// Whether the texts the items hold in each field a view read them of are still those it
    /// read, as `store` answers now.
    pub(crate) fn values_hold(&self, store: &dyn Store) -> bool {
        self.values
            .iter()
            .all(|(of, seen)| values_of(store, &self.coll, of).is_ok_and(|now| now == *seen))
    }

    /// What a preview of `coll` sees: its length and its first `shown` items.
    pub fn shown(coll: &Rc<CollRef>, listing: &Listing, shown: usize) -> Self {
        let mut seen = Self::new(coll);
        seen.len = Some(listing.len());
        seen.at = listing.iter().take(shown).enumerate().collect();
        seen
    }

    /// Whether this is what was seen of `coll`.
    pub(crate) fn is_of(&self, coll: &CollRef) -> bool {
        self.coll.field == coll.field
            && self.coll.target == coll.target
            && self.coll.filter == coll.filter
            && self.coll.order == coll.order
    }

    /// Whether everything seen is still so in `listing`.
    pub fn holds(&self, listing: &Listing) -> bool {
        // Read whole, it depends on the collection's field instead.
        if self.whole {
            return true;
        }
        if self.len.is_some_and(|len| len != listing.len()) {
            return false;
        }
        // A count is exact where the listing knows its length without reading its run: one that
        // checks its entries as it reads them was read to its end to say the count, and a
        // listing that changed is read again rather than trusted.
        if self
            .count
            .is_some_and(|count| !listing.len_is_exact() || count != listing.len())
        {
            return false;
        }
        // This listing is another state of the store, and reads its run again. Where it holds
        // as many items as were seen but is not sure it has them all (a filter that checks
        // them one by one as it reads, [`Listing::len_is_exact`]), where its end is would cost
        // reading the run: the view runs again and keeps the rows it has, as a list of any
        // length does.
        if !listing.len_is_exact() && (!self.at.is_empty() || matches!(self.last, End::Read(_))) {
            return false;
        }
        self.first.holds_in(|| listing.first())
            && self.last.holds_in(|| listing.last())
            && self
                .at
                .iter()
                .all(|(i, id)| listing.get(*i).as_ref() == Some(id))
            && self.before.iter().all(|(item, seen)| {
                matches!(before_in(listing, item), Neighbour::At(now) if now == *seen)
            })
            // A listing that cannot say where an item is was read again: it may hold it now.
            && self
                .holds
                .iter()
                .all(|(item, seen)| listing.holds(item) == Some(*seen))
    }

    /// Take on what `other`, of the same collection, saw.
    fn absorb(&mut self, other: Self) {
        for (of, values) in other.values {
            if !self.values.iter().any(|(held, _)| *held == of) {
                self.values.push((of, values));
            }
        }
        if self.whole || other.whole {
            self.whole = true;
            self.at = Vec::new();
            self.before = Vec::new();
            self.holds = Vec::new();
            return;
        }
        self.len = self.len.or(other.len);
        self.count = self.count.or(other.count);
        if matches!(self.first, End::Unread) {
            self.first = other.first;
        }
        if matches!(self.last, End::Unread) {
            self.last = other.last;
        }
        self.at.extend(other.at);
        self.before.extend(other.before);
        self.holds.extend(other.holds);
    }
}

/// What a view saw at one end of a collection: nothing, or the item there (none when empty).
#[derive(Clone, Debug)]
pub(crate) enum End {
    Unread,
    Read(Option<Rc<str>>),
}

impl End {
    /// Whether the end still has the item seen, `now` reading the item there now: read only
    /// when an item was seen there, so a collection whose length alone was seen reads none of
    /// its items.
    fn holds_in(&self, now: impl FnOnce() -> Option<Rc<str>>) -> bool {
        match self {
            Self::Unread => true,
            Self::Read(seen) => *seen == now(),
        }
    }
}

/// Merge what nested views saw into `into`, one entry per collection.
pub(crate) fn merge_seen(into: &mut Vec<CollSeen>, seen: Vec<CollSeen>) {
    for one in seen {
        match into.iter_mut().find(|held| held.is_of(&one.coll)) {
            Some(held) => held.absorb(one),
            None => into.push(one),
        }
    }
}

/// The texts the items of `coll` hold in their field `of`, each once, as a person reads a list
/// of them: in the order of the alphabet whatever their case, and no empty text.
///
/// # Errors
///
/// As [`Store::values`].
pub(crate) fn values_of(
    store: &dyn Store,
    coll: &CollRef,
    of: &FieldSpec,
) -> Result<Vec<String>, StoreError> {
    let spec = FieldSpec {
        id: coll.field.clone(),
        kind: FieldKind::Collection,
    };
    let mut values = store.values(&coll.target, &spec, &coll.item, coll.filter.as_deref(), of)?;
    values.retain(|value| !value.is_empty());
    values.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    Ok(values)
}

/// The listing of `coll` in `store`: its items, or those its filter holds of.
///
/// # Errors
///
/// As [`Store::listing`] and [`Store::listing_where`].
pub(crate) fn listing_of(store: &dyn Store, coll: &CollRef) -> Result<Rc<Listing>, StoreError> {
    let spec = FieldSpec {
        id: coll.field.clone(),
        kind: FieldKind::Collection,
    };
    let listed = match (coll.filter.as_deref(), &coll.order) {
        (None, None) => store.listing(&coll.target, &spec),
        (Some(pred), None) => store.listing_where(&coll.target, &spec, &coll.item, pred),
        (pred, Some(order)) => {
            store.listing_query(&coll.target, &spec, &coll.item, pred, Some(order))
        }
    };
    match listed {
        Err(StoreError::NotFound(_)) if crate::held::unmade(store, &coll.target) => {
            Ok(Rc::new(Listing::from_ids(Vec::new())))
        }
        other => other,
    }
}

/// `pred`, its fields (by id) resolved to what the store reads of items of the type `item`:
/// `None` when it reads a field the type lacks or one no filter reads.
pub(crate) fn field_reads(
    pred: &tilolang::pred::Pred<String>,
    item: &crate::registry::TypeInfo,
) -> Option<crate::store::Pred> {
    pred.resolve(&mut |id: &String| {
        let field = item.fields.iter().find(|f| f.id == **id)?;
        FieldRead::of(id, field.kind, &field.ty, field.default.as_ref())
    })
}

/// A value the code holds as a predicate compares it: `None` for one it does not.
fn lit_of_value(v: &Value) -> Option<tilolang::pred::Lit> {
    use tilolang::pred::{Float, Lit};
    Some(match v {
        Value::Int(i) => Lit::Int(*i),
        Value::Float(f) => Lit::Float(Float(*f)),
        Value::Bool(b) => Lit::Bool(*b),
        Value::Text(t) => Lit::Text(t.clone()),
        Value::Ref(r) => Lit::Ref(r.target.id_string()),
        // A case with nothing in it is the case a field holds (`x -> x.status == status`); one
        // that carries values is more than the field's case, and the loop compares it whole.
        Value::Enum(e) if e.fields.is_empty() => Lit::Variant(e.variant.clone()),
        Value::Opt(None) => Lit::Absent,
        Value::Opt(Some(inner)) => return lit_of_value(inner),
        _ => return None,
    })
}

/// The item right before `item` in `listing`: a row's neighbour holds while the item before
/// it is still the one it saw, wherever the rows ahead of them come and go.
fn before_in(listing: &Listing, item: &str) -> Neighbour {
    match listing.position(item) {
        Some(at) => Neighbour::At(
            at.and_then(|at| at.checked_sub(1))
                .and_then(|at| listing.get(at)),
        ),
        None => Neighbour::Unknown,
    }
}

/// What a listing says stands right before an item: the item there, or none where it is the
/// first or not in the listing. A listing that cannot say where the item stands says nothing.
enum Neighbour {
    At(Option<Rc<str>>),
    Unknown,
}

/// One read of a collection, recorded as what it saw.
enum Read {
    Len(usize),
    Count(usize),
    First(Option<Rc<str>>),
    Last(Option<Rc<str>>),
    At(usize, Rc<str>),
    Before(Rc<str>, Option<Rc<str>>),
    /// Whether the listing held the item, where a view asked where it stands and the store
    /// answered that without reading the items: an item that joins or leaves runs it again.
    Holds(Rc<str>, bool),
    /// The texts its items hold in a field, each once ([`Core::coll_values`]).
    Values(FieldSpec, Vec<String>),
}

impl Core {
    /// A reference to the item `id` of `coll`, counted: what reading collections materialized.
    pub(crate) fn item_ref(&self, coll: &CollRef, id: &str) -> Value {
        self.items_built
            .set(self.items_built.get().saturating_add(1));
        if coll.item.is_empty() {
            // A collection of a union's types: the item's own type.
            let target = coll.target.item(id, String::new());
            let ty = self.stored_type(&target);
            return Value::Ref(crate::value::RefValue {
                target: Rc::new(coll.target.item(id, ty)),
                author: coll.author.clone(),
            });
        }
        coll.item_ref(id)
    }

    /// The listing of `coll`: the one it was first read as outside a view, the one this view
    /// run read already, else the store's.
    pub(crate) fn coll_listing(&self, coll: &Rc<CollRef>) -> Result<Rc<Listing>, String> {
        if let Some(pin) = &coll.pinned.0 {
            if let Some(listing) = pin.get()
                && listing.serves_all()
            {
                return Ok(Rc::clone(listing));
            }
            // A write froze this listing before the read read its items: read the collection now.
            let listing = if self.frames.borrow().run().is_some_and(|run| run.journaled) {
                self.as_read(coll, self.journaled_listing(coll)?)
            } else {
                self.listing_as_read(coll).map_err(|e| e.to_string())?
            };
            let _ = pin.set(Rc::clone(&listing));
            return Ok(listing);
        }
        if let Some(vs) = self.frames.borrow().view()
            && let Some(held) = vs
                .listings
                .iter()
                .find(|held| Rc::ptr_eq(&held.coll, coll) || held.coll == *coll)
        {
            return Ok(Rc::clone(&held.items));
        }
        let current = listing_of(&**self.store.borrow(), coll).map_err(|e| e.to_string())?;
        let items = if let Some(view) = self.frames.borrow().view()
            && let Some(walk) = view.walked.iter().find(|walk| walk.seen.coll == *coll)
        {
            current.answered()?;
            walk.continued(&current)
                .unwrap_or_else(|| Rc::clone(&current))
        } else {
            Rc::clone(&current)
        };
        let listing = self.as_read(coll, Rc::clone(&items));
        // A view reads what the store has answered so far: a listing it has not answered yet is
        // waiting, never one that holds nothing. A view's first tree draws its waiting state for
        // it until the answer comes; a tree drawn after it keeps what it drew until then.
        if crate::store::in_view() || crate::store::in_render() {
            listing.answered()?;
        }
        if let Some(vs) = self.frames.borrow_mut().view_mut() {
            vs.listings.push(ViewListing {
                coll: Rc::clone(coll),
                items: Rc::clone(&listing),
                source: Rc::ptr_eq(&items, &listing).then(|| Rc::downgrade(&current)),
            });
        }
        Ok(listing)
    }

    /// The store's listing of `coll`, as the one the code reads for reads it ([`Self::as_read`]).
    pub(crate) fn listing_as_read(&self, coll: &CollRef) -> Result<Rc<Listing>, StoreError> {
        let listing = listing_of(&**self.store.borrow(), coll)?;
        Ok(self.as_read(coll, listing))
    }

    /// `listing` as the one the code reads for reads it ([`Self::reading_for`]): without the
    /// items the workspace's read decision keeps from them, as if those were never there.
    fn as_read(&self, coll: &CollRef, listing: Rc<Listing>) -> Rc<Listing> {
        let Some(who) = self.reading_for() else {
            return listing;
        };
        let kept: Vec<Rc<str>> = (listing.iter())
            .filter(|id| self.reads_as(&who, &coll.target.item(id, coll.item.clone())))
            .collect();
        if kept.len() == listing.len() {
            return listing;
        }
        Rc::new(Listing::from_items(kept))
    }

    /// The listing of `coll` in a run that journals its reads: the store's, with each read the
    /// run makes of it journaled as it is made ([`JournalEntry::Listing`]). A replay answers
    /// those reads from the journal, so it walks what the run walked, and reads the store only
    /// past them. A run reads a column of three thousand finished tasks a page at a time, as a
    /// run that journals nothing does, and its journal keeps the few items it looked at.
    fn journaled_listing(&self, coll: &Rc<CollRef>) -> Result<Rc<Listing>, String> {
        if self.writing.get() {
            // A read a write makes on its way is the write's own: the journal answers the write.
            return listing_of(&**self.store.borrow(), coll).map_err(|e| e.to_string());
        }
        let (run, entry, recorded) = {
            let mut frames = self.frames.borrow_mut();
            let Some(run) = frames.run_mut().filter(|run| run.journaled) else {
                drop(frames);
                return listing_of(&**self.store.borrow(), coll).map_err(|e| e.to_string());
            };
            let entry = run.cursor;
            let recorded = match run.next_entry() {
                Some(JournalEntry::Listing { reads }) => Some(reads),
                Some(_) => {
                    return Err(
                        "the run diverged from its journal: expected the reads of a collection"
                            .to_owned(),
                    );
                }
                None => {
                    run.push(JournalEntry::Listing { reads: Vec::new() });
                    None
                }
            };
            (run.run.clone(), entry, recorded)
        };
        let live = listing_of(&**self.store.borrow(), coll).map_err(|e| e.to_string())?;
        let core = self.rc()?;
        let items = Rc::new(JournaledItems {
            core: Rc::downgrade(&core),
            run,
            entry,
            coll: Rc::clone(coll),
            live,
            read: std::cell::RefCell::new(Answered::of(recorded.unwrap_or_default())),
        });
        self.journaled_listings.borrow_mut().push(Rc::clone(&items));
        Ok(Rc::new(Listing::paged(items)))
    }

    /// Before the run `run` makes the call it stopped for, journal every item of each collection
    /// its attempt read that the journal does not hold yet: the call may change the collection,
    /// and the replay that follows walks the items as they were. A run that calls nothing, or
    /// reads no collection before its call, lists nothing.
    pub(crate) fn freeze_listings(&self, run: &str, journal: &mut crate::run::Journal) {
        for items in self.forget_listings(run) {
            let reads = items.rest();
            if let Some(JournalEntry::Listing { reads: held }) =
                journal.entries.get_mut(items.entry)
            {
                held.extend(reads);
            }
        }
    }

    /// The collections the run `run`'s attempt read, no longer kept for it.
    pub(crate) fn forget_listings(&self, run: &str) -> Vec<Rc<JournaledItems>> {
        let mut listings = self.journaled_listings.borrow_mut();
        let (theirs, others) = std::mem::take(&mut *listings)
            .into_iter()
            .partition(|items| items.run == run);
        *listings = others;
        theirs
    }

    /// Record, in a view's frame, what one read of `coll`, of `len` items, saw.
    fn saw(&self, coll: &Rc<CollRef>, read: Read, len: usize) {
        let mut frames = self.frames.borrow_mut();
        let Some(vs) = frames.view_mut() else {
            return;
        };
        let deciding = vs.decides;
        let at = vs
            .colls
            .iter()
            .position(|seen| seen.is_of(coll))
            .unwrap_or_else(|| {
                vs.colls.push(CollSeen::new(coll));
                vs.colls.len().saturating_sub(1)
            });
        let Some(seen) = vs.colls.get_mut(at) else {
            return;
        };
        // What its items hold in a field is no part of the listing: a collection read whole
        // depends on it too, as its field does not change when an item's does.
        let read = match read {
            Read::Values(of, values) => {
                if !seen.values.iter().any(|(held, _)| *held == of) {
                    seen.values.push((of, values));
                }
                return;
            }
            read => read,
        };
        if seen.whole {
            return;
        }
        match read {
            Read::Len(len) => seen.len = Some(len),
            Read::Count(count) => seen.count = Some(count),
            Read::First(id) => seen.first = End::Read(id),
            Read::Last(id) => seen.last = End::Read(id),
            Read::At(i, id) => {
                if i == seen.sweep {
                    seen.sweep = seen.sweep.saturating_add(1);
                }
                seen.at.push((i, id));
            }
            Read::Before(item, before) => seen.before.push((item, before)),
            Read::Holds(item, holds) => seen.holds.push((item, holds)),
            Read::Values(..) => {}
        }
        // A filtered or ordered collection read whole still depends on what it saw item by
        // item: an item changing whether it is in, or where, is no change to the collection's
        // field. An empty one is read whole by any read of it: the first item it gains is the
        // change that moves what it answered (a seat taken at an empty table opens leaving it).
        if seen.sweep == len && !coll.derived() {
            seen.whole = true;
            if !deciding
                && len > 0
                && let Some(held) = vs.listings.iter().find(|held| held.coll == *coll)
                && held.source.is_some()
                && held.items.len_is_exact()
            {
                seen.walked = Some(Box::new(Walked {
                    seen: held.clone(),
                    added: Vec::new(),
                }));
            }
            seen.at = Vec::new();
            vs.reads.push((seen.resource.clone(), coll.field.clone()));
        } else if deciding && coll.derived() {
            // What a requirement, an `applies` condition or a presentation read of a filtered
            // collection is decided by every item's own fields, and it is kept as an answer
            // another turn reads again ([`crate::runtime::Reading`]): that answer is the
            // collection's field, which a change to any item under it reaches. The view
            // offering the action keeps what it saw of the collection too: an edit of an item
            // names the item alone, and reaches the views whose filter reads the field it
            // changed (`Live::reach_item`).
            let field = (seen.resource.clone(), coll.field.clone());
            if !vs.reads.contains(&field) {
                vs.reads.push(field);
            }
        }
    }

    /// `coll_where(list, pred)`: the items of the collection `list` that the predicate written
    /// `pred` holds of, as a collection the store lists (some), when `list` is a collection read
    /// in a view and the predicate reads fields the store answers for; none otherwise, and the
    /// caller's loop runs instead.
    pub(crate) fn coll_where(&self, list: i32, pred: i32) -> HResult<Value> {
        let Value::Coll(coll) = self.val(list)? else {
            return Ok(Value::none());
        };
        let text = self.text(pred)?;
        let Ok(written) = serde_json::from_str::<tilolang::pred::Pred<String>>(&text) else {
            return Ok(Value::none());
        };
        let Some((_, item)) = self.registry.borrow().type_info(&coll.item) else {
            return Ok(Value::none());
        };
        let resolved = self.store_filter(&written, &item);
        Ok(resolved.map_or_else(Value::none, |pred| {
            Value::some(Value::Coll(Rc::new(coll.filtered(pred))))
        }))
    }

    /// [`field_reads`], where the store can answer `pred` as the code reads: not where it reads
    /// a type that refers to its own records (a note's parent) for someone who may not read some
    /// of them, as such a reference reads for them ([`Core::read_value`]); the caller's loop
    /// answers then.
    fn store_filter(
        &self,
        pred: &tilolang::pred::Pred<String>,
        item: &crate::registry::TypeInfo,
    ) -> Option<crate::store::Pred> {
        let own = |field: &crate::registry::FieldInfo| {
            let Some(crate::meta::Ty::Record(key)) = crate::host_res::inner_ty(&field.ty) else {
                return false;
            };
            self.registry.borrow().type_for(key).as_ref() == Some(&item.id)
        };
        if self.reading_for().is_some() && item.fields.iter().any(own) {
            return None;
        }
        field_reads(pred, item)
    }

    /// `coll_relatives(holder, field, parent, node, down)`: the items of the collection `field`
    /// of `holder` under `node` (above it, for `down` 0) by the reference field `parent`, those
    /// under it in the order the collection keeps them and those above it from the nearest, as
    /// a list (some); none when the store cannot follow that field, and the caller's walk runs
    /// instead.
    ///
    /// A view is not answered: what it depends on is the `parent` field of every item that is
    /// not under the one it asks after, which the walk reads and records one item at a time.
    pub(crate) fn coll_relatives(&self, a: &Args<'_>) -> HResult<Value> {
        let (holder, field, parent, node, down) = (a.h(0)?, a.h(1)?, a.h(2)?, a.h(3)?, a.h(4)?);
        if self.frames.borrow().view().is_some() {
            return Ok(Value::none());
        }
        let Ok(holder) = self.ref_arg(holder) else {
            return Ok(Value::none());
        };
        let Ok(node) = self.ref_arg(node) else {
            return Ok(Value::none());
        };
        let (Ok(field), Ok(parent)) = (self.text(field), self.text(parent)) else {
            return Ok(Value::none());
        };
        let Ok((_, collection)) = self.lookup_field(&holder.target, &field) else {
            return Ok(Value::none());
        };
        let Ok(item) = self.item_type(&collection.ty) else {
            return Ok(Value::none());
        };
        let Some(parent) = item.field_by_id_or_name(&parent) else {
            return Ok(Value::none());
        };
        let Some(found) = self
            .store
            .borrow()
            .relatives(
                &holder.target,
                &collection.id,
                &parent.id,
                &node.target,
                down != 0,
            )
            .map_err(|e| e.to_string())?
        else {
            return Ok(Value::none());
        };
        let author = Some(self.module_of_frame()?);
        let holder = holder.target;
        let reader = self.reading_for();
        Ok(Value::some(Value::List(
            found
                .into_iter()
                .filter(|(id, ty)| {
                    let at = holder.item(id, ty.clone());
                    reader.as_ref().is_none_or(|who| self.reads_as(who, &at))
                })
                .map(|(id, ty)| {
                    Value::Ref(RefValue {
                        target: Rc::new(holder.item(&id, ty)),
                        author: author.clone(),
                    })
                })
                .collect(),
        )))
    }

    /// `coll_ordered(list, order)`: the items of the collection `list` in the order written
    /// `order` (`{"field": id, "descending": bool, "absent_last": bool, "then": {...}}`, each
    /// field a declared one or a version, `$created` or `$updated`), as a collection the store
    /// lists (some), when `list` is a collection read in a view and the store can order by the
    /// fields; none otherwise, and the caller sorts the items itself. A collection already in an
    /// order keeps it where this one holds two items equal: the order the caller gave stands
    /// among the items this one cannot tell apart.
    pub(crate) fn coll_ordered(&self, list: i32, order: i32) -> HResult<Value> {
        #[derive(serde::Deserialize)]
        struct Written {
            field: String,
            #[serde(default)]
            descending: bool,
            #[serde(default)]
            absent_last: bool,
            #[serde(default)]
            then: Option<Box<Written>>,
        }
        let Value::Coll(coll) = self.val(list)? else {
            return Ok(Value::none());
        };
        let text = self.text(order)?;
        let Ok(written) = serde_json::from_str::<Written>(&text) else {
            return Ok(Value::none());
        };
        let Some((_, item)) = self.registry.borrow().type_info(&coll.item) else {
            return Ok(Value::none());
        };
        let mut levels = Vec::new();
        let mut at = Some(&written);
        while let Some(level) = at {
            let kind = if crate::store::Reflected::of(&level.field).is_some() {
                FieldKind::Register
            } else {
                match item.field(&level.field).map(|f| f.kind) {
                    Some(kind @ (FieldKind::Register | FieldKind::Counter | FieldKind::Text)) => {
                        kind
                    }
                    _ => return Ok(Value::none()),
                }
            };
            levels.push(crate::query::Order {
                field: level.field.clone(),
                kind,
                descending: level.descending,
                absent_last: level.absent_last,
                then: None,
            });
            at = level.then.as_deref();
        }
        // The order the collection is already in settles the items this one cannot separate.
        levels.extend(coll.order.clone());
        let Some(order) = crate::query::Order::chained(levels) else {
            return Ok(Value::none());
        };
        let ordered = CollRef {
            order: Some(order),
            pinned: coll.pinned.derived(),
            ..(*coll).clone()
        };
        Ok(Value::some(Value::Coll(Rc::new(ordered))))
    }

    /// `coll_where_with(list, pred, args)`: as [`Self::coll_where`], the predicate comparing
    /// fields with the values the tuple `args` holds (`c -> c.column == col`): each bound as
    /// the literal it is now. None when one is a value no predicate compares.
    pub(crate) fn coll_where_with(&self, list: i32, pred: i32, args: i32) -> HResult<Value> {
        let Value::Coll(coll) = self.val(list)? else {
            return Ok(Value::none());
        };
        let text = self.text(pred)?;
        let Ok(written) = serde_json::from_str::<tilolang::pred::Pred<String>>(&text) else {
            return Ok(Value::none());
        };
        let Value::Tuple(values) = self.val(args)? else {
            return Ok(Value::none());
        };
        let Some(lits) = values.iter().map(lit_of_value).collect::<Option<Vec<_>>>() else {
            return Ok(Value::none());
        };
        let Some(bound) = written.bind(&lits) else {
            return Ok(Value::none());
        };
        let Some((_, item)) = self.registry.borrow().type_info(&coll.item) else {
            return Ok(Value::none());
        };
        Ok(self
            .store_filter(&bound, &item)
            .map_or_else(Value::none, |pred| {
                Value::some(Value::Coll(Rc::new(coll.filtered(pred))))
            }))
    }

    /// How long `coll` is: what its listing knows of its length without reading it. A filter
    /// that checks items one by one as it reads them knows only the most it can hold until it
    /// has read them all, and says that rather than claim it exact
    /// ([`crate::store::Listing::len_is_exact`]); how many it holds is [`Self::coll_count`],
    /// which a view asks for where it shows a count rather than a list's extent.
    pub(crate) fn coll_len(&self, coll: &Rc<CollRef>) -> HResult<usize> {
        let listing = self.coll_listing(coll)?;
        let len = listing.len();
        self.saw(coll, Read::Len(len), len);
        Ok(len)
    }

    /// How many items `coll` holds: its listing's count, read to its end where a filter checks
    /// its items as it reads them ([`crate::store::Listing::count`]). A view pays what the
    /// collection shows for it, so it counts a collection it draws as a whole, never the
    /// workspace a filter picks from.
    ///
    /// What it depends on is the count itself: it is another one when the listing's length is,
    /// which the store answers without reading the run, and a listing that has to check its
    /// entries again is read again rather than trusted.
    pub(crate) fn coll_count(&self, coll: &Rc<CollRef>) -> HResult<usize> {
        let listing = self.coll_listing(coll)?;
        let count = listing.count();
        self.saw(coll, Read::Count(count), listing.len());
        Ok(count)
    }

    /// [`Core::coll_count`], when the store has read the whole workspace, and none before it
    /// has: a view shows a number only when it is the workspace's, never the part read so far.
    ///
    /// A run the store does not count answers the number only where it is no longer than the
    /// page a window reads anyway: a filter checked item by item over a run the workspace holds
    /// is never read to its end for one, so a place filtered on the day or the person reading
    /// it says nothing there rather than read the workspace into the frame that opens it.
    pub(crate) fn coll_counted(&self, coll: &Rc<CollRef>) -> HResult<Option<usize>> {
        let listing = self.coll_listing(coll)?;
        let len = listing.len();
        if !listing.len_is_exact() && len > crate::marks::WINDOW_PAGE {
            self.saw(coll, Read::Len(len), len);
            return Ok(None);
        }
        let count = listing.count();
        self.saw(coll, Read::Count(count), len);
        Ok(self.settled().then_some(count))
    }

    /// `coll_values(coll, field)`: the texts the items of the collection `coll` hold in their
    /// field `field` (by id), each once, in the order of the alphabet: the labels in use
    /// across a workspace's tasks. A store with an index answers from the count it keeps of
    /// each value ([`Store::values`]), so a view pays the same at ten items or ten thousand.
    ///
    /// What it depends on is the texts themselves: a change to that field of an item runs the
    /// view again when they are other texts now.
    pub(crate) fn coll_values(&self, coll: i32, field: i32) -> HResult<Value> {
        let coll = self.with_val(coll, |v| match v {
            Value::Coll(coll) => Ok(Rc::clone(coll)),
            other => trap(format!(
                "`values` reads a stored collection, got {}",
                other.kind_name()
            )),
        })?;
        let field = self.text(field)?;
        let (_, collection) = self.lookup_field(&coll.target, &coll.field)?;
        let item = self.item_type(&collection.ty)?;
        let Some(of) = item.field_by_id_or_name(&field) else {
            return trap(format!("{} has no field {field}", item.name));
        };
        let of = FieldSpec {
            id: of.id.clone(),
            kind: of.kind,
        };
        let values = values_of(&**self.store.borrow(), &coll, &of).map_err(|e| e.to_string())?;
        let len = values.len();
        self.saw(&coll, Read::Values(of, values.clone()), len);
        Ok(Value::List(values.into_iter().map(Value::Text).collect()))
    }

    /// Whether the store has read the whole workspace ([`crate::store::Store::settled`]).
    pub(crate) fn settled(&self) -> bool {
        self.store.borrow().settled()
    }

    /// Whether `coll` holds nothing: whether the store knows its length, which no read costs,
    /// or where a listing it reads page by page does not, whether it shows no first item. An
    /// empty listing answers that by reading the page its first item is on, never by reading its
    /// run to the end, which is what counting it costs ([`Self::coll_count`]); a listing it
    /// filters as it reads has no such page: where its first kept item is depends on every entry
    /// checked before it, which for one holding none is its run whole.
    ///
    /// What it depends on is where its first item is: the listing shows another one, or none,
    /// when that changes.
    pub(crate) fn coll_empty(&self, coll: &Rc<CollRef>) -> HResult<bool> {
        let listing = self.coll_listing(coll)?;
        if listing.len_is_exact() {
            let count = listing.count();
            self.saw(coll, Read::Count(count), listing.len());
            return Ok(count == 0);
        }
        let first = listing.first();
        let empty = first.is_none();
        self.saw(coll, Read::First(first), listing.len());
        Ok(empty)
    }

    /// Record that a view read the whole of `coll`: it depends on the collection's field, or,
    /// for a filtered or ordered one, on the items it saw, each of which decides whether it is
    /// in or where.
    fn read_whole(&self, coll: &Rc<CollRef>, listing: &Listing) {
        if coll.derived() {
            self.saw(coll, Read::Len(listing.len()), listing.len());
            for (i, id) in listing.iter().enumerate() {
                self.saw(coll, Read::At(i, id), listing.len());
            }
        } else if let Some(vs) = self.frames.borrow_mut().view_mut() {
            vs.reads.push((coll.target.id_string(), coll.field.clone()));
        }
    }

    /// Where the item `id` stands in `coll`, as the store's listing finds it: by what orders the
    /// listing — a page or two —, not by reading its items one by one. The view depends on the
    /// item there, so an item that moves runs it again.
    pub(crate) fn coll_index_of(&self, coll: &Rc<CollRef>, id: &str) -> HResult<Option<usize>> {
        let listing = self.coll_listing(coll)?;
        let Some(at) = listing.position(id) else {
            // A listing that cannot say where an item stands, one that checks its items as it
            // reads them, is read item by item: the read is what its items are.
            let mut found = None;
            for (at, item) in listing.iter().enumerate() {
                if found.is_none() && &*item == id {
                    found = Some(at);
                }
                self.saw(coll, Read::At(at, item), listing.len());
            }
            return Ok(found);
        };
        match at {
            Some(at) => self.saw(coll, Read::At(at, Rc::from(id)), listing.len()),
            // Not in the listing: the view depends on the item joining it, which the store
            // answers without reading the listing's items.
            None => self.saw(coll, Read::Holds(Rc::from(id), false), listing.len()),
        }
        Ok(at)
    }

    /// A reference to the item at `index` of `coll`.
    pub(crate) fn coll_get(&self, coll: &Rc<CollRef>, index: usize) -> HResult<Value> {
        let listing = self.coll_listing(coll)?;
        let Some(id) = listing.get(index) else {
            if index < listing.len() {
                return trap("the collection's items could not be read".to_owned());
            }
            return trap(format!(
                "list index {index} out of range for length {}",
                listing.len()
            ));
        };
        self.saw(coll, Read::At(index, Rc::clone(&id)), listing.len());
        Ok(self.item_ref(coll, &id))
    }

    /// The item right before the item at `at` in `coll`, as a row asks for its neighbour: the
    /// read is what the item before it is, not the place either stood at, so rows after one
    /// that left keep theirs.
    pub(crate) fn coll_before(&self, coll: &Rc<CollRef>, at: usize, item: &str) -> HResult<Value> {
        let listing = self.coll_listing(coll)?;
        let before = at.checked_sub(1).and_then(|before| listing.get(before));
        self.saw(
            coll,
            Read::Before(Rc::from(item), before.clone()),
            listing.len(),
        );
        Ok(before
            .as_deref()
            .map_or_else(Value::none, |id| Value::some(self.item_ref(coll, id))))
    }

    /// The first or last item of `coll`, as an option.
    pub(crate) fn coll_end(&self, coll: &Rc<CollRef>, last: bool) -> HResult<Value> {
        let listing = self.coll_listing(coll)?;
        let end = if last {
            listing.last()
        } else {
            listing.first()
        };
        let value = end
            .as_deref()
            .map_or_else(Value::none, |id| Value::some(self.item_ref(coll, id)));
        self.saw(
            coll,
            if last {
                Read::Last(end)
            } else {
                Read::First(end)
            },
            listing.len(),
        );
        Ok(value)
    }

    /// The first `n` items of `coll`, as references: the items a `take` shows, and no more, so
    /// a view that walks a collection up to a count reads that many of its items, not all.
    ///
    /// # Errors
    ///
    /// A message when the store cannot list the collection.
    pub(crate) fn coll_take(&self, coll: &Rc<CollRef>, n: usize) -> Result<Vec<Value>, String> {
        let listing = self.coll_listing(coll)?;
        let len = listing.len();
        let mut out = Vec::new();
        for i in 0..n {
            let Some(id) = listing.get(i) else {
                break;
            };
            self.saw(coll, Read::At(i, Rc::clone(&id)), len);
            out.push(self.item_ref(coll, &id));
        }
        Ok(out)
    }

    /// The last `n` items of `coll`, as references: what a view reads of a conversation from
    /// its end, so looking at the last of a long one reads that many items, not all. It depends
    /// on the item at the end, so an item arriving there runs the view again.
    ///
    /// # Errors
    ///
    /// A message when the store cannot list the collection.
    pub(crate) fn coll_take_end(&self, coll: &Rc<CollRef>, n: usize) -> Result<Vec<Value>, String> {
        let listing = self.coll_listing(coll)?;
        let len = listing.len();
        let start = len.saturating_sub(n);
        // Where its end is, even when it is empty: the first item arriving there runs the view.
        self.saw(coll, Read::Last(listing.last()), len);
        let mut out = Vec::new();
        for i in start..len {
            let Some(id) = listing.get(i) else {
                break;
            };
            self.saw(coll, Read::At(i, id.clone()), len);
            out.push(self.item_ref(coll, &id));
        }
        Ok(out)
    }

    /// Every item of `coll`, as references: the whole collection, which a view running now then
    /// depends on.
    ///
    /// # Errors
    ///
    /// A message when the store cannot list the collection.
    pub(crate) fn coll_items(&self, coll: &Rc<CollRef>) -> Result<Vec<Value>, String> {
        let listing = self.coll_listing(coll)?;
        self.read_whole(coll, &listing);
        Ok(listing.iter().map(|id| self.item_ref(coll, &id)).collect())
    }

    /// A copy of the value behind a handle, a collection read whole into a list: for a value
    /// that goes into another one, or out of the view.
    pub(crate) fn val_whole(&self, h: i32) -> HResult<Value> {
        match self.val(h)? {
            Value::Coll(coll) => Ok(Value::List(self.coll_items(&coll)?)),
            other => Ok(other),
        }
    }
}

/// The reads a journaled run made of one listing, by what they asked.
#[derive(Debug, Default)]
#[allow(
    clippy::option_option,
    reason = "where an item stands is the listing's answer: nowhere, or that it cannot say"
)]
struct Answered {
    len: Option<(usize, bool)>,
    at: std::collections::HashMap<usize, Option<Rc<str>>>,
    position: std::collections::HashMap<String, Option<Option<usize>>>,
    holds: std::collections::HashMap<String, Option<bool>>,
}

impl Answered {
    fn of(reads: Vec<ListingRead>) -> Self {
        let mut answered = Self::default();
        for read in reads {
            answered.note(read);
        }
        answered
    }

    /// Every item, in order, when the journal holds them all: a listing journaled whole before
    /// a call, which answers where an item stands from them.
    fn whole(&self) -> Option<Vec<&Rc<str>>> {
        let (len, true) = self.len? else {
            return None;
        };
        (0..len)
            .map(|at| self.at.get(&at).and_then(Option::as_ref))
            .collect()
    }

    fn note(&mut self, read: ListingRead) {
        match read {
            ListingRead::Len { len, exact } => self.len = Some((len, exact)),
            ListingRead::Get { at, item } => {
                self.at.insert(at, item.map(Rc::from));
            }
            ListingRead::Position { item, at } => {
                self.position.insert(item, at);
            }
            ListingRead::Holds { item, held } => {
                self.holds.insert(item, held);
            }
        }
    }
}

/// A listing a journaled run reads ([`Core::journaled_listing`]): each read is answered from
/// the journal when the run made it before, else from the store's listing, and journaled.
pub(crate) struct JournaledItems {
    core: std::rc::Weak<Core>,
    run: crate::ids::RunId,
    /// Where the run's journal holds this listing's reads.
    entry: usize,
    coll: Rc<CollRef>,
    /// The store's listing, read when a read is not in the journal.
    live: Rc<Listing>,
    read: std::cell::RefCell<Answered>,
}

impl std::fmt::Debug for JournaledItems {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JournaledItems")
            .field("run", &self.run)
            .field("entry", &self.entry)
            .field("coll", &self.coll)
            .finish_non_exhaustive()
    }
}

impl JournaledItems {
    /// Journal `read`, made of the store's listing, so a replay answers it.
    fn journal(&self, read: ListingRead) {
        self.read.borrow_mut().note(read.clone());
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let Ok(mut frames) = core.frames.try_borrow_mut() else {
            return;
        };
        if let Some(run) = frames.run_named_mut(&self.run)
            && let Some(JournalEntry::Listing { reads }) = run.journal.entries.get_mut(self.entry)
        {
            reads.push(read);
        }
    }

    /// The reads that journal the items not journaled yet, and the length: the listing whole.
    fn rest(&self) -> Vec<ListingRead> {
        let mut reads = Vec::new();
        let known = self.read.borrow().len;
        let (len, exact) = known.unwrap_or_else(|| {
            let len = (self.live.len(), self.live.len_is_exact());
            reads.push(ListingRead::Len {
                len: len.0,
                exact: len.1,
            });
            self.read.borrow_mut().len = Some(len);
            len
        });
        // A count that may yet come down is read up to the last item there is.
        let mut at = 0;
        while !exact || at < len {
            let known = self.read.borrow().at.get(&at).cloned();
            let item = known.unwrap_or_else(|| {
                let item = self.live.get(at);
                reads.push(ListingRead::Get {
                    at,
                    item: item.as_deref().map(str::to_owned),
                });
                self.read.borrow_mut().at.insert(at, item.clone());
                item
            });
            if item.is_none() {
                break;
            }
            at = at.saturating_add(1);
        }
        if !exact {
            reads.push(ListingRead::Len {
                len: at,
                exact: true,
            });
            self.read.borrow_mut().len = Some((at, true));
        }
        reads
    }

    fn len_read(&self) -> (usize, bool) {
        if let Some(len) = self.read.borrow().len {
            return len;
        }
        let len = (self.live.len(), self.live.len_is_exact());
        self.journal(ListingRead::Len {
            len: len.0,
            exact: len.1,
        });
        len
    }
}

impl crate::store::PagedItems for JournaledItems {
    fn len(&self) -> usize {
        self.len_read().0
    }

    fn len_is_exact(&self) -> bool {
        self.len_read().1
    }

    fn get(&self, index: usize) -> Option<Rc<str>> {
        if let Some(item) = self.read.borrow().at.get(&index) {
            return item.clone();
        }
        let item = self.live.get(index);
        self.journal(ListingRead::Get {
            at: index,
            item: item.as_deref().map(str::to_owned),
        });
        item
    }

    fn position(&self, id: &str) -> Option<Option<usize>> {
        {
            let read = self.read.borrow();
            if let Some(at) = read.position.get(id) {
                return *at;
            }
            if let Some(whole) = read.whole() {
                return Some(whole.iter().position(|item| &***item == id));
            }
        }
        let at = self.live.position(id);
        self.journal(ListingRead::Position {
            item: id.to_owned(),
            at,
        });
        at
    }

    fn holds(&self, id: &str) -> Option<bool> {
        {
            let read = self.read.borrow();
            if let Some(held) = read.holds.get(id) {
                return *held;
            }
            if let Some(whole) = read.whole() {
                return Some(whole.iter().any(|item| &***item == id));
            }
        }
        let held = self.live.holds(id);
        self.journal(ListingRead::Holds {
            item: id.to_owned(),
            held,
        });
        held
    }
}
