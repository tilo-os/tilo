//! The steps a write took in the listings it changed: where each item that joined a collection
//! stands now, and where each one that left it stood. A view showing the collection takes them
//! as they are, a row in and a row out, rather than reading the whole list again.
//!
//! The store says where resources stand in a listing from its index ([`Command::Positions`]):
//! one read for every item that moved, however many moved and however long the collection is.
//! What left is read before the write reaches the store and what came after it.

use collab_types::store::wire::{Command, Reply};
use collab_types::store::{Cell, Filter, PARENT, Query, Value};
use std::collections::{BTreeMap, BTreeSet};

use tilolang_runtime::ids::{Actor, DocId};
use tilolang_runtime::store::{ChangeSummary, FieldKey, ListingChange, Splice};

use super::{ResourceStore, STANDS_IN, item_of};

/// One collection a write changed the items of, between reading where what left stood and
/// reading where what came stands.
pub(super) struct Stepping {
    doc: DocId,
    key: FieldKey,
    /// A new parent with only fresh children already has its entire order here.
    query: Option<Query>,
    /// What left, where it stood, as the store held it before the write.
    left: Vec<(usize, String)>,
    /// What came, by id.
    came: Vec<String>,
}

/// What a run's commits changed, held until the run ends: the views hear of a run's writes once
/// the store holds them, as one change of each document.
#[derive(Clone)]
pub(super) struct Heard {
    /// The open run it is part of, told when that run ends, or not at all when it fails.
    pub run: Option<String>,
    /// How many trial runs were open: what a trial run dropped takes back.
    pub trial: usize,
    pub touched: BTreeMap<DocId, BTreeSet<FieldKey>>,
    pub collections: BTreeMap<DocId, BTreeSet<FieldKey>>,
    /// The resources written, in the order first touched.
    pub order: Vec<String>,
    pub by: Option<Actor>,
}

/// What the changes heard of one document told: the fields they wrote, the collections among
/// them, and who wrote the last.
type Told = (BTreeSet<FieldKey>, BTreeSet<FieldKey>, Option<Actor>);

impl ResourceStore {
    /// What writing what [`Inner::local`] holds of `order` does to each of `collections` whose
    /// items it changed, as far as the store can say before the write reaches it. The caller
    /// knows the store holds everything else as it was: what is written here and unsent is
    /// this write and nothing more.
    pub(super) fn steps_before(
        &self,
        collections: &BTreeMap<DocId, BTreeSet<FieldKey>>,
        order: &[String],
    ) -> Vec<Stepping> {
        let mut out = Vec::new();
        // Steps are what a watched listing takes in: with nothing watching the document no view
        // reads them, so a run with no window open — an import of a file of contacts — reads
        // none of the collections it writes.
        let watched: BTreeSet<DocId> = self
            .inner
            .subs
            .borrow()
            .iter()
            .map(|sub| sub.doc.clone())
            .collect();
        if !collections.keys().any(|doc| watched.contains(doc)) {
            return out;
        }
        // Only previously possible members need a before-position. Group new rows once
        // by their actual parent, so sibling collections never send one another's ids.
        let local = self.inner.local.borrow();
        let mut prior = Vec::new();
        let mut fresh = BTreeMap::<&str, Vec<&String>>::new();
        for id in order {
            if let Some(Some(row)) = local.get(id)
                && row.fresh
            {
                if let Some(parent) = &row.parent {
                    fresh.entry(parent).or_default().push(id);
                }
            } else {
                prior.push(id.clone());
            }
        }
        for (doc, keys) in collections {
            if !watched.contains(doc) {
                continue;
            }
            for key in keys {
                let added = fresh
                    .get(key.resource.as_str())
                    .map_or(&[][..], Vec::as_slice);
                if let Some(stepping) = self.stepping(&prior, added, doc, key) {
                    out.push(stepping);
                }
            }
        }
        out
    }

    /// Tell the views the fields the runs still open have written, without ending them: a run
    /// that waits on an answer is one action still, and what it wrote stands on screen while it
    /// waits — the store already reads it — as a run that fails takes it back and the views are
    /// told again.
    pub fn tell_written(&self) {
        let heard = self.inner.heard.borrow();
        if heard.is_empty() {
            return;
        }
        self.tell(heard.clone(), Vec::new());
    }

    /// Tell the views what `heard` changed, now that the store holds it, with the steps
    /// `stepping` took: one change of each document, every field any of them named.
    pub(super) fn tell(&self, heard: Vec<Heard>, stepping: Vec<Stepping>) {
        let mut listings: BTreeMap<DocId, Vec<ListingChange>> = BTreeMap::new();
        for (doc, change) in self.steps_after(stepping) {
            listings.entry(doc).or_default().push(change);
        }
        let mut docs: BTreeMap<DocId, Told> = BTreeMap::new();
        // Who made each document's change: one person, or no one the views may count on when
        // the writes it gathers are of more than one.
        let mut made: BTreeMap<DocId, Option<Actor>> = BTreeMap::new();
        for heard in heard {
            for (doc, fields) in heard.touched {
                let held = docs.entry(doc.clone()).or_default();
                held.0.extend(fields);
                if let Some(collections) = heard.collections.get(&doc) {
                    held.1.extend(collections.iter().cloned());
                }
                let by = made.entry(doc).or_insert_with(|| heard.by.clone());
                if *by != heard.by {
                    *by = None;
                }
            }
        }
        for (doc, by) in made {
            if let Some(held) = docs.get_mut(&doc) {
                held.2 = by;
            }
        }
        for (doc, (fields, collections, by)) in docs {
            let listings = listings.remove(&doc).unwrap_or_default();
            self.notify(&ChangeSummary {
                doc,
                fields: fields.into_iter().collect(),
                collections: collections.into_iter().collect(),
                listings,
                by,
            });
        }
    }

    /// [`Self::steps_before`] of the collection `key`: `None` where its items are of more than
    /// one kind, as a union's are, so no one listing holds them.
    fn stepping(
        &self,
        prior: &[String],
        added: &[&String],
        doc: &DocId,
        key: &FieldKey,
    ) -> Option<Stepping> {
        let ty = self.type_of_id(&key.resource)?;
        let entry = self.field(&ty, &key.field)?;
        let items = entry.items;
        let [item] = items.as_slice() else {
            return None;
        };
        let kinds = self.kinds_of_type(item).ok()?;
        let [kind] = kinds.as_slice() else {
            return None;
        };
        let query = Query::of(kind.clone(), 1).filter(Filter::Is(
            PARENT.to_owned(),
            Value::Text(key.resource.clone()),
        ));
        let shared = self.shares_holder(&ty, &key.field);
        let query = if shared {
            query.filter(Filter::Is(
                STANDS_IN.to_owned(),
                Value::Text(key.field.clone()),
            ))
        } else {
            query
        };
        let local = self.inner.local.borrow();
        let stands = |held: &super::Held| {
            held.kind == *kind
                && held.parent.as_deref() == Some(&key.resource)
                && (!shared
                    || matches!(held.fields.get(STANDS_IN), Some(Cell::One(Value::Text(field))) if field == &key.field))
        };
        let new_parent = local
            .get(&key.resource)
            .and_then(Option::as_ref)
            .is_some_and(|row| row.fresh && !self.ruled(&row.kind));
        let mut left = Vec::new();
        let mut came = Vec::new();
        let stood_at = if new_parent {
            vec![None; prior.len()]
        } else {
            self.positions(&query, prior)?
        };
        for (id, stood) in prior.iter().zip(stood_at) {
            let now = local
                .get(id)
                .and_then(Option::as_ref)
                .filter(|held| stands(held));
            let was = match stood {
                Some(at) => {
                    let Reply::Resource(Some(indexed)) = self
                        .command(Command::Get {
                            kind: kind.clone(),
                            id: id.clone(),
                        })
                        .ok()?
                    else {
                        return None;
                    };
                    Some((at, indexed.order))
                }
                None => None,
            };
            match (was, now) {
                (None, None) => {}
                (Some((_, order)), Some(held)) if order == held.order => {}
                (was, now) => {
                    if let Some((at, _)) = was {
                        left.push((at, id.clone()));
                    }
                    if now.is_some() {
                        came.push(id.clone());
                    }
                }
            }
        }
        // The store still decides every position in an existing or reader-ruled
        // collection. Only a fresh holder filled solely with fresh rows has no
        // earlier positions to merge. Publish these splices only after flush succeeds.
        let mut known = new_parent && came.is_empty() && !self.ruled(kind);
        let mut inserted = Vec::new();
        for &id in added {
            let row = local.get(id)?.as_ref()?;
            if stands(row) {
                known &= row.order.is_some();
                inserted.push((&row.order, id));
            }
        }
        if known {
            inserted.sort_unstable();
            known = inserted.is_sorted_by(|left, right| left.0 < right.0);
        }
        came.extend(inserted.into_iter().map(|(_, id)| id.clone()));
        Some(Stepping {
            doc: doc.clone(),
            key: key.clone(),
            query: (!known).then_some(query),
            left,
            came,
        })
    }

    /// The steps of `stepping`, now that the write is in the store: what left taken out from
    /// the last, then what came put in from the first, each where the listing has it. A
    /// collection a position of which the store cannot say takes none, and its readers read it
    /// whole.
    fn steps_after(&self, stepping: Vec<Stepping>) -> Vec<(DocId, ListingChange)> {
        let mut out = Vec::new();
        'collections: for Stepping {
            doc,
            key,
            query,
            mut left,
            came,
        } in stepping
        {
            left.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
            let mut splices: Vec<Splice> = left
                .into_iter()
                .map(|(at, id)| Splice::Remove {
                    at,
                    item: item_of(&id),
                })
                .collect();
            let stand = match query {
                Some(query) => {
                    let Some(stand) = self.positions(&query, &came) else {
                        continue 'collections;
                    };
                    stand
                }
                None => (0..came.len()).map(Some).collect(),
            };
            let mut placed = Vec::with_capacity(came.len());
            for (id, at) in came.into_iter().zip(stand) {
                let Some(at) = at else {
                    continue 'collections;
                };
                placed.push((at, id));
            }
            placed.sort();
            splices.extend(placed.into_iter().map(|(at, id)| Splice::Insert {
                at,
                item: item_of(&id),
            }));
            out.push((doc, ListingChange { key, splices }));
        }
        out
    }

    /// Where each of `ids` stands in the listing of `query`, in their order, `None` for one it
    /// holds none of: one read for all of them. `None` where the store could not be asked.
    fn positions(&self, query: &Query, ids: &[String]) -> Option<Vec<Option<usize>>> {
        if ids.is_empty() {
            return Some(Vec::new());
        }
        match self.command(Command::Positions {
            query: query.clone(),
            ids: ids.to_vec(),
        }) {
            Ok(Reply::Positions(at)) if at.len() == ids.len() => Some(at),
            _ => None,
        }
    }
}
