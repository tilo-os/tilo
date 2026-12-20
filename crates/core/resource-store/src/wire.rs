//! What an app asks of the device's one store, and what it is answered, as they cross the app's
//! connection. An app holds no store of its own: it writes and reads resources by kind and id,
//! and the device answers from its store, as the person the app acts for may read.
//!
//! The store carries a command out itself: [`write`] makes a write and answers each document's
//! change, which the device publishes as its own; [`read`] answers a read of only what the
//! reader check admits. Redo is the undo of an undo: the undo's own invocation, taken back.

use std::collections::BTreeSet;

use automerge::transaction::{Transactable as _, Transaction};
use automerge::{ObjId, ObjType, ReadDoc as _, ScalarValue};
use serde_json::Value as Json;

use collab_types::store::wire::{Command, Edit, PastChildren, Reach, Reply};
use collab_types::store::{Page, Resource};

use crate::store::{Store, StoreError, Written};
use crate::{Index, Stamp};

/// A write the store refused partway: a store written directly ([`write`]) holds what the batch
/// wrote before the refusal. A workspace keeps none of a refused batch's steps.
#[derive(Debug)]
pub struct Refused {
    pub error: StoreError,
    /// Each document's change the batch made before it was refused.
    pub written: Vec<Written>,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for Refused {}

/// Makes the write `command` in `store`, and answers each document's change.
///
/// # Errors
/// When `command` is a read, or the store refused the write.
pub fn write(store: &mut Store, command: Command) -> Result<Vec<Written>, Box<Refused>> {
    let command = placed_by_rules(store, command)?;
    let written = write_placed(store, command)?;
    // What stays on this device and holds nothing any more goes whole.
    if written
        .iter()
        .any(|write| collab_types::stays_on_device(&write.doc))
    {
        store.let_go_here();
    }
    Ok(written)
}

/// [`write`] of a command whose resources are placed already.
fn write_placed(store: &mut Store, command: Command) -> Result<Vec<Written>, Box<Refused>> {
    let mut written = Vec::new();
    match write_into(store, command, &mut written) {
        Ok(()) => Ok(written),
        Err(error) => Err(Box::new(Refused { error, written })),
    }
}

/// `command` with each resource it puts placed with the readers its type's rule gives it.
fn placed_by_rules(store: &Store, command: Command) -> Result<Command, Box<Refused>> {
    store.placed_by_rules(command).map_err(|error| {
        Box::new(Refused {
            error,
            written: Vec::new(),
        })
    })
}

/// Draft the writes the fields `app`'s ids lock `ids` retires make, once the workspace runs the
/// build whose surface is `own`: the writes to keep, and whether the drop waits for that
/// agreement. A store with no workspace to ask — the phone's before sign-in — has no version to
/// agree with, so it waits there too, and the workspace drops its fields after a carry.
///
/// # Errors
/// When the store cannot make a write.
pub fn retire(
    store: &mut Store,
    app: &str,
    (active_ids, active_names, retired): (&[String], &[String], &[(String, String)]),
    running: Option<[u8; 32]>,
    own: Option<[u8; 32]>,
    invoker: &str,
) -> Result<(Vec<Written>, usize, bool), String> {
    if running != own {
        return Ok((Vec::new(), 0, true));
    }
    // A kind a pass already left with none of the fields is not looked at again: an open of the
    // app reads none of its records for it.
    let plans = store.retire_plan(app, active_ids, active_names, retired);
    if plans.is_empty() {
        return Ok((Vec::new(), 0, false));
    }
    let scope = DraftScope {
        undo: true,
        ..DraftScope::default()
    };
    let (writes, dropped) =
        store.stage(&scope, |staged| staged.retire_writes(app, &plans, invoker))?;
    if writes.is_empty() {
        store.retired_clean(&plans);
    }
    Ok((writes, dropped, false))
}

/// Draft the writes a command makes, keeping the live store untouched.
///
/// # Errors
/// When the command is a read or the store refused a step.
pub fn draft(store: &mut Store, command: Command) -> Result<Vec<Written>, Box<Refused>> {
    let command = placed_by_rules(store, command)?;
    let mut scope = DraftScope::default();
    scope.add(&command);
    store.stage(&scope, |staged| write_placed(staged, command))
}

/// The writes that found the resource `id` of `kind`, read by `readers`, under `stamp`, holding
/// `content`: its placement, then each change of its content, in order. The store applies none of
/// them; kept as one batch, they found the resource whole or not at all.
///
/// # Errors
/// The store refuses the placement.
pub fn found(
    store: &mut Store,
    (kind, id): (&str, &str),
    readers: &str,
    stamp: Stamp,
    content: Vec<automerge::Change>,
) -> Result<Vec<Written>, Box<Refused>> {
    // Placed first: readers its type's rule names stand for the empty set a caller passes, and
    // its content is read by the same people as its placement.
    let placed = placed_by_rules(
        store,
        Command::Put {
            kind: kind.to_owned(),
            id: id.to_owned(),
            resource: Resource {
                readers: readers.to_owned(),
                parent: None,
                order: None,
                fields: std::collections::BTreeMap::new(),
                read: None,
            },
            stamp,
        },
    )?;
    let readers = match &placed {
        Command::Put { resource, .. } => resource.readers.clone(),
        _ => readers.to_owned(),
    };
    let mut scope = DraftScope::default();
    scope.add(&placed);
    let mut writes = store.stage(&scope, |staged| write_placed(staged, placed))?;
    let doc = crate::store::content_id(&readers, kind, id);
    writes.extend(content.into_iter().map(|change| Written {
        doc: doc.clone(),
        readers: readers.clone(),
        change,
    }));
    Ok(writes)
}

/// The live index rows and placement counters a command may consult while staging.
#[derive(Default)]
pub(crate) struct DraftScope {
    pub(crate) resources: BTreeSet<(String, String)>,
    pub(crate) placements: BTreeSet<(String, String)>,
    pub(crate) undo: bool,
    /// A check of writes already made: the index rows it reads are `resources`, and it keeps
    /// every placement and nesting the store knows.
    pub(crate) check: bool,
}

impl DraftScope {
    fn add(&mut self, command: &Command) {
        match command {
            Command::Put {
                kind, id, resource, ..
            } => {
                self.resources.insert((kind.clone(), id.clone()));
                self.placements.insert((
                    resource.readers.clone(),
                    resource.parent.as_ref().unwrap_or(kind).clone(),
                ));
            }
            Command::Remove { kind, id, .. }
            | Command::Edit { kind, id, .. }
            | Command::Checkpoint { kind, id, .. } => {
                self.resources.insert((kind.clone(), id.clone()));
            }
            // A restore writes resources it does not name: those nested in what it names, and an
            // undo of several steps whichever documents those steps touched.
            Command::Undo { .. } | Command::Restore { .. } | Command::UndoMany { .. } => {
                self.undo = true;
            }
            Command::Batch(commands) => {
                for step in commands {
                    self.add(step);
                }
            }
            _ => {}
        }
    }
}

fn write_into(
    store: &mut Store,
    command: Command,
    written: &mut Vec<Written>,
) -> Result<(), StoreError> {
    match command {
        Command::Put {
            kind,
            id,
            resource,
            stamp,
        } => written.extend(store.put(&kind, &id, resource, &stamp)?),
        Command::Remove { kind, id, stamp } => written.push(store.remove(&kind, &id, &stamp)?),
        Command::Undo { invocation, stamp } => {
            // A fresh named Undo must not acknowledge a reversal that wrote nothing.
            // Count only this command, even when earlier batch members wrote.
            let changes = store.undo(&invocation, &stamp)?;
            if changes.is_empty() {
                return Err(StoreError::History("nothing to undo".to_owned()));
            }
            written.extend(changes);
        }
        Command::UndoMany { invocations, stamp } => {
            let steps: Vec<_> = invocations.iter().map(String::as_str).collect();
            written.extend(store.undo_many(&steps, &stamp)?);
        }
        Command::Checkpoint {
            kind,
            id,
            name,
            stamp,
        } => written.push(store.checkpoint(&kind, &id, &name, &stamp)?),
        Command::Restore {
            resources,
            change,
            only,
            live,
            stamp,
        } => written.extend(store.restore_version(
            &resources,
            &change,
            only.as_deref(),
            live.as_deref(),
            &stamp,
        )?),
        Command::Edit {
            kind,
            id,
            edits,
            stamp,
        } => {
            // What each merge's field held after the last merge of it, while nothing else changed
            // the document since: what it is compared with, rather than every part of it read.
            let before = store.merged_before(&kind, &id, &edits);
            let ((), change) = store.edit_content(&kind, &id, &stamp, |tx, root| {
                edits
                    .iter()
                    .zip(&before)
                    .try_for_each(|(edit, before)| apply(tx, root, edit, before.as_ref()))
            }).map_err(|error| match error {
                StoreError::Document(automerge::AutomergeError::Fail)
                    if edits.iter().any(|e| matches!(e, Edit::ObservedRich { .. } | Edit::Rich { .. } | Edit::SpliceBlocks { .. })) =>
                    StoreError::History("The document could not be updated. Read it again before retrying the edit.".into()),
                other => other,
            })?;
            written.extend(change);
            store.keep_merged(&kind, &id, edits);
        }
        Command::Batch(commands) => {
            for command in commands {
                write_into(store, command, written)?;
            }
        }
        // Every other command makes no store write: the store's `read` answers the reads among
        // them, and its host answers the rest.
        _ => return Err(StoreError::NotAWrite),
    }
    Ok(())
}

/// Answers [`Command::Steps`] from `store`: the invocations of `invoker`'s last `steps` steps
/// still in effect, newest first, and the undos of theirs still in effect, read from the store's
/// own change graph, in the documents holding records of `kinds` (every document when it names
/// none). What an undo or redo is carried out by, also where the store was opened for the call
/// that asked.
#[must_use]
pub fn steps(store: &mut Store, steps: u32, invoker: &str, kinds: &[String]) -> Reply {
    let (undo, redo) = store.steps(steps as usize, invoker, kinds);
    Reply::Steps { undo, redo }
}

/// Whether the person `reader` (their key as a reader set names them) reads what the reader set
/// `readers` names: `*` names every member, and nobody reads as no one. What every host of the
/// store answers a read by.
pub fn reads_as(reader: &str) -> impl Fn(&str) -> bool + '_ {
    move |readers| {
        // A set that stays on this device is its one person's here.
        let readers = readers
            .strip_prefix(collab_types::DEVICE_READERS)
            .unwrap_or(readers);
        !reader.is_empty() && (readers == "*" || readers.split(',').any(|person| person == reader))
    }
}

/// Answers the read `command` from `index` alone, a copy a commit published, of only what
/// `may_read` admits: the reads of what the index holds (a resource, a page, a count, the values
/// held, positions in a listing), which take no lock and wait for no write. `None` for any other
/// command, which the store answers ([`read`]).
#[must_use]
pub fn read_index(
    index: &Index,
    command: &Command,
    may_read: &dyn Fn(&str) -> bool,
) -> Option<Reply> {
    Some(match command {
        Command::Get { kind, id } => {
            Reply::Resource(index.readable_get(kind, id, may_read).cloned())
        }
        Command::Query(query) => Reply::Page(index.query(query, may_read)),
        Command::Fields { query, fields } => {
            Reply::Page(fields_only(index.query(query, may_read), fields))
        }
        Command::Count { kind, filters } => Reply::Count(index.count(kind, filters, may_read)),
        Command::Values {
            kind,
            filters,
            field,
        } => Reply::Values(index.values(kind, filters, field, may_read)),
        Command::Positions { query, ids } => Reply::Positions(
            ids.iter()
                .map(|id| index.position(query, id, may_read))
                .collect(),
        ),
        Command::PageAt { query, at } => Reply::Page(index.at(query, *at, may_read)),
        _ => return None,
    })
}

/// Read from a workspace with a backing source. The index survives eviction, so a
/// missing resident document is not evidence that a record has never held content.
///
/// # Errors
/// An indexed document cannot be recovered at its committed heads.
pub fn read_sourced(
    store: &mut Store,
    command: &Command,
    may_read: &dyn Fn(&str) -> bool,
) -> Result<Option<Reply>, String> {
    let mut content = |kind: &str, id: &str| {
        with_saved_content(store, kind, id, may_read, |held| {
            held.content_json(kind, id)
        })
        .map(Option::flatten)
    };
    Ok(match command {
        Command::Content { kind, id } => Some(Reply::Content(content(kind, id)?)),
        Command::Contents { kind, ids } => Some(Reply::Contents(
            ids.iter()
                .map(|id| content(kind, id))
                .collect::<Result<_, _>>()?,
        )),
        Command::ObserveRich { kind, id } => {
            with_saved_content(store, kind, id, may_read, |held| {
                read(held, command, may_read)
            })?
            .flatten()
        }
        _ => read(store, command, may_read),
    })
}

/// Only load a readable record that has actually been written. Release just that
/// temporary copy, even on a version mismatch, before the next row is read.
fn with_saved_content<T>(
    store: &mut Store,
    kind: &str,
    id: &str,
    may_read: &dyn Fn(&str) -> bool,
    answer: impl FnOnce(&Store) -> T,
) -> Result<Option<T>, String> {
    if store.get(kind, id, may_read).is_none() {
        return Ok(None);
    }
    let unavailable = || "The saved record content is unavailable.".to_owned();
    let doc = store.content_doc(kind, id).ok_or_else(unavailable)?;
    if store.document(&doc).is_some() || store.index().heads(&doc).is_none_or(<[_]>::is_empty) {
        return Ok(Some(answer(store)));
    }
    let mut heads = store
        .content_document(kind, id)
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)?
        .get_heads();
    let mut expected = store.index().heads(&doc).unwrap_or_default().to_vec();
    expected.sort_unstable();
    heads.sort_unstable();
    let result = (heads == expected)
        .then(|| answer(store))
        .ok_or_else(unavailable);
    store.drop_cached(&doc);
    result.map(Some)
}

/// Answers the read `command` from `store`, of only what `may_read` admits; `None` for a write.
#[must_use]
pub fn read(store: &Store, command: &Command, may_read: &dyn Fn(&str) -> bool) -> Option<Reply> {
    if let Some(reply) = read_index(store.index(), command, may_read) {
        return Some(reply);
    }
    Some(match command {
        Command::ObserveRich { kind, id } => {
            store.get(kind, id, may_read)?;
            let heads = store
                .content_heads(kind, id)
                .map(|(_, heads)| heads.into_iter().map(|h| h.to_string()).collect())
                .unwrap_or_default();
            Reply::ObservedRich {
                content: store.content_json(kind, id),
                heads,
            }
        }
        Command::Content { kind, id } => Reply::Content(
            contents(store, kind, std::slice::from_ref(id), may_read)
                .pop()
                .flatten(),
        ),
        Command::Contents { kind, ids } => Reply::Contents(contents(store, kind, ids, may_read)),
        // A resource's history stays readable after its removal, by whoever could read it.
        Command::Versions { kind, id } => Reply::Versions(
            store
                .readers_of(kind, id)
                .filter(|readers| may_read(readers))
                .map(|_| store.versions_read(kind, id, may_read))
                .unwrap_or_default(),
        ),
        // Read as its history is: a removed resource's kind is still its reader's.
        Command::KindOf { id } => Reply::Kind(store.kind_of_any(id).filter(|kind| {
            store
                .readers_of(kind, id)
                .is_some_and(|readers| may_read(&readers))
        })),
        Command::VersionEnd { kind, id, last } => Reply::Versions(
            store
                .readers_of(kind, id)
                .filter(|readers| may_read(readers))
                .and_then(|_| store.version_end(kind, id, *last))
                .into_iter()
                .collect(),
        ),
        Command::At {
            kind,
            id,
            change,
            after,
        } => Reply::At(
            store
                .readers_of(kind, id)
                .filter(|readers| may_read(readers))
                .and_then(|_| store.at_change_read(kind, id, change, *after, may_read)),
        ),
        Command::Grouped { group } => grouped_reply(store, group, may_read),
        Command::Removed { kind, parent } => {
            Reply::Ids(store.removed(kind, parent.as_deref(), may_read))
        }
        Command::MadeFrom { ids } => made_from_reply(store, ids, may_read),
        Command::Newest { within, limit } => {
            let (mut versions, more) = store.newest(within, *limit, may_read);
            // A page of the newest versions of many resources says who changed each, and how,
            // never with what: one call stamps every resource it made with its argument, of up to
            // `MAX_RECORDED_ARGUMENT_BYTES`, so the page would carry it once for each of them, and
            // a window reads the page whenever it draws. The call's signature stays; a reader
            // after the argument reads the resource's own versions.
            for (_, _, version) in &mut versions {
                if let Some(call) = version
                    .stamp
                    .as_mut()
                    .and_then(|stamp| stamp.signed.as_mut())
                {
                    call.argument = None;
                }
            }
            Reply::Newest { versions, more }
        }
        Command::ChildrenAt {
            parent,
            change,
            from,
        } => Reply::ChildrenAt(
            store
                .children_at(parent, change, may_read)
                .map(|children| PastChildren::page(children, *from)),
        ),
        Command::Reach { .. } => Reply::Reach(Reach::default()),
        Command::ReviewRestore { resources, change } => Reply::Review(
            store
                .review_restore_held(&readable(store, resources, may_read), change, may_read)
                .map_err(|error| error.to_string()),
        ),
        // Every other command makes no store write, or reads a change graph that only its host
        // can: a store answers no read of it.
        _ => return None,
    })
}

/// What was made from each of `ids`, in their order, of only the resources `may_read` admits: the
/// answer [`Command::MadeFrom`] reads.
fn made_from_reply(store: &Store, ids: &[String], may_read: &dyn Fn(&str) -> bool) -> Reply {
    Reply::MadeFrom(
        store
            .made_from_many(ids)
            .into_iter()
            .map(|made| {
                made.into_iter()
                    .filter(|(kind, id)| store.get(kind, id, may_read).is_some())
                    .collect()
            })
            .collect(),
    )
}

/// The content of each of `ids` of `kind`, in their order, of only the resources `may_read`
/// admits: each as [`Reply::Content`] answers one.
fn contents(
    store: &Store,
    kind: &str,
    ids: &[String],
    may_read: &dyn Fn(&str) -> bool,
) -> Vec<Option<Json>> {
    ids.iter()
        .map(|id| {
            store
                .get(kind, id, may_read)
                .and_then(|_| store.content_json(kind, id))
        })
        .collect()
}

/// `page` with each resource cut down to `fields`.
fn fields_only(mut page: Page, fields: &[String]) -> Page {
    for (_, resource) in &mut page.resources {
        resource.fields.retain(|name, _| fields.contains(name));
    }
    page
}

/// The versions in `group`, of only the resources `may_read` admits.
fn grouped_reply(store: &Store, group: &str, may_read: &dyn Fn(&str) -> bool) -> Reply {
    Reply::Grouped(
        store
            .grouped(group)
            .into_iter()
            .filter(|(kind, id, _)| {
                store
                    .readers_of(kind, id)
                    .is_some_and(|readers| may_read(&readers))
            })
            .collect(),
    )
}

/// Those of `resources` (by kind and id) that `may_read` admits: what a review of a restore
/// reads.
#[must_use]
pub fn readable(
    store: &Store,
    resources: &[(String, String)],
    may_read: &dyn Fn(&str) -> bool,
) -> Vec<(String, String)> {
    resources
        .iter()
        .filter(|(kind, id)| store.get(kind, id, may_read).is_some())
        .cloned()
        .collect()
}

/// Makes `edit` in the content whose root is `root`; `before` is what a merge's field held, when
/// the store knows it without reading it.
fn apply(
    tx: &mut Transaction<'_>,
    root: &ObjId,
    edit: &Edit,
    before: Option<&Json>,
) -> Result<(), automerge::AutomergeError> {
    match edit {
        Edit::ObservedRich {
            field,
            value,
            heads,
            gesture,
        } => observed_rich(tx, root, field, value, heads, *gesture),
        Edit::Rich {
            field,
            before,
            value,
            append_from,
            ..
        } => merge_rich(tx, root, field, before.as_ref(), value, *append_from),
        Edit::SpliceBlocks {
            field,
            total,
            start,
            before,
            after,
            resolved,
        } => splice_blocks(
            tx,
            root,
            field,
            *total,
            *start,
            before,
            after,
            resolved.as_ref(),
        ),
        Edit::Set { field, value } => put_json(tx, root, field, value),
        Edit::Splice {
            field,
            at,
            delete,
            insert,
        } => {
            let text = match tx.get(root, field.as_str())? {
                Some((automerge::Value::Object(ObjType::Text), text)) => text,
                _ => tx.put_object(root, field.as_str(), ObjType::Text)?,
            };
            let delete = isize::try_from(*delete).map_err(|_| automerge::AutomergeError::Fail)?;
            tx.splice_text(&text, *at, delete, insert)
        }
        Edit::Add { field, by } => {
            if !matches!(
                tx.get(root, field.as_str())?,
                Some((automerge::Value::Scalar(ref held), _)) if matches!(held.as_ref(), ScalarValue::Counter(_))
            ) {
                tx.put(root, field.as_str(), ScalarValue::counter(0))?;
            }
            tx.increment(root, field.as_str(), *by)
        }
        Edit::MapPut { field, key, value } => {
            let map = match tx.get(root, field.as_str())? {
                Some((automerge::Value::Object(ObjType::Map), map)) => map,
                _ => tx.put_object(root, field.as_str(), ObjType::Map)?,
            };
            put_json(tx, &map, key, value)
        }
        Edit::MapDelete { field, key } => {
            if let Some((automerge::Value::Object(ObjType::Map), map)) =
                tx.get(root, field.as_str())?
                && tx.get(&map, key.as_str())?.is_some()
            {
                tx.delete(&map, key.as_str())?;
            }
            Ok(())
        }
        Edit::Remove { field } => {
            if tx.get(root, field.as_str())?.is_some() {
                tx.delete(root, field.as_str())?;
            }
            Ok(())
        }
        Edit::Merge {
            field,
            value,
            texts,
        } => Merge { texts }.at(
            tx,
            root,
            field.as_str(),
            value,
            texts.contains(field),
            before,
        ),
    }
}

// The editor writes an empty marks array to clear marks. The store
// reads unmarked text without that key. Keep the explicit removal on
// the actual write, but ignore this spelling difference for alignment.
fn same_block(a: &Json, b: &Json) -> bool {
    if a == b {
        return true;
    }
    if a.get(MARKS).is_none()
        && b.get(MARKS)
            .and_then(Json::as_array)
            .is_some_and(Vec::is_empty)
    {
        let mut plain = b.clone();
        if let Some(map) = plain.as_object_mut() {
            map.remove(MARKS);
        }
        return a == &plain;
    }
    false
}

/// Only one unambiguous insertion gap can be placed without deleting or
/// reinterpreting another writer's change. Follow the old right neighbour.
fn insert_blocks(
    tx: &mut Transaction<'_>,
    list: &ObjId,
    heads: &[automerge::ChangeHash],
    before: &[Json],
    after: &[Json],
) -> Result<(), automerge::AutomergeError> {
    use automerge::AutomergeError::Fail;
    let prefix = before
        .iter()
        .zip(after)
        .take_while(|(a, b)| same_block(a, b))
        .count();
    let suffix = before
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take_while(|(a, b)| same_block(a, b))
        .count();
    if prefix.checked_add(suffix) != Some(before.len()) {
        return Err(Fail);
    }
    let end = after.len().checked_sub(suffix).ok_or(Fail)?;
    let added = after.get(prefix..end).ok_or(Fail)?;
    let mut at = if prefix == before.len() {
        tx.length(list)
    } else {
        let (_, right) = tx.get_at(list, prefix, heads)?.ok_or(Fail)?;
        live_index(tx, list, &right).ok_or(Fail)?
    };
    let merge = Merge {
        texts: &["text".to_owned()],
    };
    for block in added {
        if !block.is_object() || block_id(block).is_some() {
            return Err(Fail);
        }
        tx.insert_object(list, at, ObjType::Map)?;
        merge.at(tx, list, at, block, false, None)?;
        at = at.checked_add(1).ok_or(Fail)?;
    }
    Ok(())
}

fn live_index(tx: &Transaction<'_>, list: &ObjId, anchor: &ObjId) -> Option<usize> {
    (0..tx.length(list)).find(|i| {
        tx.get(list, *i)
            .ok()
            .flatten()
            .is_some_and(|(_, obj)| &obj == anchor)
    })
}

/// A current observation permits intentional deletion and formatting. A
/// stale one permits only a uniquely anchored edit or insertion.
fn observed_rich(
    tx: &mut Transaction<'_>,
    root: &ObjId,
    field: &str,
    value: &Json,
    heads: &[String],
    gesture: bool,
) -> Result<(), automerge::AutomergeError> {
    use automerge::AutomergeError::Fail;
    let heads = heads
        .iter()
        .map(|h| h.parse().map_err(|_| Fail))
        .collect::<Result<Vec<automerge::ChangeHash>, _>>()?;
    let merge = Merge {
        texts: &["text".to_owned()],
    };
    // Transaction dependencies can also include an earlier local change after a remote edit.
    if tx.get_heads() == heads {
        return merge.at(tx, root, field, value, false, None);
    }
    if heads.is_empty() || heads.iter().any(|h| tx.get_change_by_hash(h).is_none()) {
        return Err(Fail);
    }
    let old = Look {
        doc: &*tx,
        heads: Some(&heads),
    };
    let (_, map) = old.get(root, field).ok_or(Fail)?;
    if tx.get(root, field)?.ok_or(Fail)?.1 != map {
        return Err(Fail);
    }
    let (_, list) = old.get(&map, "blocks").ok_or(Fail)?;
    if tx.get(&map, "blocks")?.ok_or(Fail)?.1 != list {
        return Err(Fail);
    }
    let mut base = old.json(&map);
    let mut wanted = value.clone();
    let before = base
        .as_object_mut()
        .and_then(|v| v.remove("blocks"))
        .ok_or(Fail)?;
    let after = wanted
        .as_object_mut()
        .and_then(|v| v.remove("blocks"))
        .ok_or(Fail)?;
    let (before, after) = (
        before.as_array().ok_or(Fail)?,
        after.as_array().ok_or(Fail)?,
    );
    if base != wanted {
        return Err(Fail);
    }
    if gesture && after.len() > before.len() {
        return insert_blocks(tx, &list, &heads, before, after);
    }
    if before.len() != after.len() {
        return Err(Fail);
    }
    let mut changed = before
        .iter()
        .zip(after)
        .enumerate()
        .filter(|(_, (a, b))| !same_block(a, b));
    let (at, (was, next)) = changed.next().ok_or(Fail)?;
    if changed.next().is_some() || was.get("id") != next.get("id") {
        return Err(Fail);
    }
    let (_, anchor) = old.get(&list, at).ok_or(Fail)?;
    let index = live_index(tx, &list, &anchor).ok_or(Fail)?;
    let live = Look {
        doc: &*tx,
        heads: None,
    }
    .json(&anchor);
    let text = was.get("text").and_then(Json::as_str).ok_or(Fail)?;
    let proposed = if live == *was {
        next.clone()
    } else {
        let mut check = was.clone();
        check
            .as_object_mut()
            .ok_or(Fail)?
            .insert("text".into(), next.get("text").cloned().ok_or(Fail)?);
        if !same_block(&check, next)
            || live.get("id") != was.get("id")
            || live.get("kind") != was.get("kind")
        {
            return Err(Fail);
        }
        rebase_words(&live, text, next).ok_or(Fail)?
    };
    merge.at(tx, &list, index, &proposed, false, Some(&live))
}

/// The store groups marks by key, while importers may list them in text order.
/// Permit only disjoint permutations within each channel. Keep the public sequence of
/// distinct link targets, even when none of the links overlap.
fn same_mark_ordering(a: &[Json], b: &[Json]) -> bool {
    fn links(marks: &[Json]) -> Vec<&str> {
        let mut seen = BTreeSet::new();
        marks
            .iter()
            .filter(|m| m["name"] == "link")
            .filter_map(|m| m["value"].as_str())
            .filter(|value| seen.insert(*value))
            .collect()
    }

    if a.len() != b.len() || links(a) != links(b) {
        return false;
    }
    // A fixed surrounding style can span the entire paragraph. Its precedence
    // relative to every reordered mark stays the same.
    let mut pairs = a.iter().zip(b);
    let Some(first) = pairs.clone().position(|(x, y)| x != y) else {
        return true;
    };
    let Some(last) = pairs.rposition(|(x, y)| x != y) else {
        return false;
    };
    let (Some(a), Some(b)) = (a.get(first..=last), b.get(first..=last)) else {
        return false;
    };
    // A comment can annotate a tracked insertion or deletion. They are read
    // independently. Never split competing styles or targets into separate sets.
    let annotations = a
        .iter()
        .all(|m| matches!(m["name"].as_str(), Some("comment" | "ins" | "del")));
    let channel = |m: &Json| usize::from(annotations && m["name"] == "comment");
    let key = |m: &&Json| (channel(m), m["start"].as_u64());
    let mut sorted: Vec<_> = a.iter().collect();
    sorted.sort_unstable_by_key(key);
    let mut right = [0; 2];
    for mark in &sorted {
        let (Some(start), Some(end)) = (mark["start"].as_u64(), mark["end"].as_u64()) else {
            return false;
        };
        let Some(edge) = right.get_mut(channel(mark)) else {
            return false;
        };
        if start < *edge || end <= start {
            return false;
        }
        *edge = end;
    }
    let mut expected: Vec<_> = b.iter().collect();
    expected.sort_unstable_by_key(key);
    sorted == expected
}

fn align_mark_order(live: &mut Json, base: &Json, field: &str) {
    let (Some(actual), Some(expected)) = (
        live.get_mut(field).and_then(Json::as_array_mut),
        base.get(field).and_then(Json::as_array),
    ) else {
        return;
    };
    for (block, prior) in actual.iter_mut().zip(expected) {
        if block == prior {
            continue;
        }
        if block.get("text").is_some_and(Json::is_string)
            && let Some(marks) = block.get_mut(MARKS).and_then(Json::as_array_mut)
            && let Some(old) = prior.get(MARKS).and_then(Json::as_array)
            && marks != old
            && same_mark_ordering(marks, old)
        {
            marks.clone_from(old);
        }
        align_mark_order(block, prior, "children");
    }
}

/// Compare inside the same transaction that performs the change.
fn merge_rich(
    tx: &mut Transaction<'_>,
    root: &ObjId,
    field: &str,
    before: Option<&Json>,
    value: &Json,
    append_from: Option<usize>,
) -> Result<(), automerge::AutomergeError> {
    use automerge::AutomergeError::Fail;
    let mut live = match tx.get(root, field)? {
        Some((automerge::Value::Object(ObjType::Map), map)) => Some(
            Look {
                doc: &*tx,
                heads: None,
            }
            .json(&map),
        ),
        None => None,
        _ => return Err(Fail),
    };
    let merge = Merge {
        texts: &["text".to_owned()],
    };
    if let (Some(actual), Some(base)) = (&mut live, before)
        && actual != base
    {
        align_mark_order(actual, base, "blocks");
    }
    if live.as_ref() == before {
        return merge.at(tx, root, field, value, false, live.as_ref());
    }
    // The caller only contributed these new blocks. Keep every
    // existing object and mark in place, even on an equal last line.
    if let Some(start) = append_from
        && let Some(extra) = value
            .get("blocks")
            .and_then(Json::as_array)
            .and_then(|blocks| blocks.get(start..))
            .filter(|blocks| !blocks.is_empty())
        && let Some((automerge::Value::Object(ObjType::Map), map)) = tx.get(root, field)?
        && let Some((automerge::Value::Object(ObjType::List), list)) = tx.get(&map, "blocks")?
    {
        for block in extra {
            let at = tx.length(&list);
            tx.insert_object(&list, at, ObjType::Map)?;
            merge.at(tx, &list, at, block, false, None)?;
        }
        return Ok(());
    }
    Err(Fail)
}

fn block_id(block: &Json) -> Option<&str> {
    block
        .get("id")
        .and_then(Json::as_str)
        .filter(|id| !id.is_empty())
}

/// Equal text at the same position can belong to a newly inserted paragraph.
fn check_unnamed_block(
    tx: &Transaction<'_>,
    list: &ObjId,
    at: usize,
    revision: &str,
) -> Result<(), automerge::AutomergeError> {
    use automerge::AutomergeError::Fail;
    let hash = revision.parse().map_err(|_| Fail)?;
    let (_, then) = tx.get_at(list, at, &[hash])?.ok_or(Fail)?;
    let (_, current) = tx.get(list, at)?.ok_or(Fail)?;
    if then != current {
        return Err(Fail);
    }
    Ok(())
}

/// Resolve a gesture only after entering the document's write transaction.
/// The app may have planned another edit against exactly the same old text.
#[allow(
    clippy::too_many_arguments,
    reason = "the wire gesture and its local read evidence"
)]
fn splice_blocks(
    tx: &mut Transaction<'_>,
    root: &ObjId,
    field: &str,
    total: usize,
    start: usize,
    before: &[String],
    after: &[Json],
    resolved: Option<&collab_types::store::wire::ResolvedPassage>,
) -> Result<(), automerge::AutomergeError> {
    use automerge::AutomergeError::Fail;
    let map = match tx.get(root, field)? {
        Some((automerge::Value::Object(ObjType::Map), id)) => id,
        None if total == 0 => tx.put_object(root, field, ObjType::Map)?,
        _ => return Err(Fail),
    };
    let list = match tx.get(&map, "blocks")? {
        Some((automerge::Value::Object(ObjType::List), id)) => id,
        None if total == 0 => tx.put_object(&map, "blocks", ObjType::List)?,
        _ => return Err(Fail),
    };
    if tx.length(&list) < total
        || after.is_empty()
        || (tx.length(&list) != total && before.is_empty())
    {
        return Err(Fail);
    }
    let end = start.checked_add(before.len()).ok_or(Fail)?;
    let look = Look {
        doc: &*tx,
        heads: None,
    };
    let Json::Array(live) = look.json(&list) else {
        return Err(Fail);
    };
    let range = live.get(start..end).ok_or(Fail)?;
    if after.first().and_then(block_id) != range.first().and_then(block_id)
        || after.iter().skip(1).any(|b| block_id(b).is_some())
    {
        return Err(Fail);
    }
    let mut replacement = after.to_vec();
    for (offset, (block, was)) in range.iter().zip(before).enumerate() {
        let original = resolved
            .map(|r| r.blocks.get(offset).ok_or(Fail))
            .transpose()?;
        let id = block_id(block);
        if let Some(original) = original {
            if block_id(original) != id
                || original.get("text").and_then(Json::as_str) != Some(was.as_str())
            {
                return Err(Fail);
            }
            if id.is_none() {
                let at = start.checked_add(offset).ok_or(Fail)?;
                let revision = resolved.and_then(|r| r.revision.as_deref()).ok_or(Fail)?;
                check_unnamed_block(tx, &list, at, revision)?;
            }
        }
        if let Some(id) = id {
            if live
                .iter()
                .filter(|b| block_id(b) == Some(id))
                .take(2)
                .count()
                != 1
            {
                return Err(Fail);
            }
        } else if original.is_none() && live.len() != total {
            return Err(Fail);
        }
        if let Some(original) = original
            && (block.get("id") != original.get("id")
                || block.get("kind") != original.get("kind")
                || block.get("attrs") != original.get("attrs")
                || block.get("children") != original.get("children"))
        {
            return Err(Fail);
        }
        if block.get("text").and_then(Json::as_str) == Some(was.as_str()) {
            if original.is_some_and(|original| block != original) {
                return Err(Fail);
            }
        } else {
            // A concurrent structural change has no unique alignment.
            let ([one], [_]) = (replacement.as_mut_slice(), range) else {
                return Err(Fail);
            };
            // A style change has no text splice to rebase. Treat concurrent
            // typing as a conflict instead of acknowledging a lost heading.
            if one.get("kind") != block.get("kind") || one.get("attrs") != block.get("attrs") {
                return Err(Fail);
            }
            *one = rebase_words(block, was, one).ok_or(Fail)?;
        }
    }
    let mut wanted = live.clone();
    wanted.splice(start..end, replacement);
    Merge {
        texts: &["text".to_owned()],
    }
    .list(tx, &list, &wanted, false, Some(&live))
}

/// Keep the latest paragraph and its marks. Move only the incoming splice.
/// Refuse destructive overlap instead of reporting a write that erases a peer.
fn rebase_words(live: &Json, was: &str, after: &Json) -> Option<Json> {
    let now = live.get("text")?.as_str()?;
    let written = after.get("text")?.as_str()?;
    let ours = tilo_actions::splice_between(was, written)?;
    let theirs = tilo_actions::splice_between(was, now)?;
    // A map can survive replacement of every word. Without a durable
    // paragraph id the old boundary no longer anchors a stale insertion.
    if block_id(live).is_none() && !was.is_empty() && theirs.delete == was.chars().count() {
        return None;
    }
    if ours.at < theirs.at.checked_add(theirs.delete)?
        && theirs.at < ours.at.checked_add(ours.delete)?
    {
        return None;
    }
    let mut block = live.clone();
    let changes = tilo_actions::rebased(&ours, &theirs);
    let [change] = changes.as_slice() else {
        return None;
    };
    let start = change.at;
    let end = start.checked_add(change.delete)?;
    let count = change.insert.chars().count();
    if let Some(marks) = block.get_mut("marks").and_then(Json::as_array_mut) {
        for mark in marks.iter_mut() {
            let from = usize::try_from(mark.get("start")?.as_u64()?).ok()?;
            let to = usize::try_from(mark.get("end")?.as_u64()?).ok()?;
            if to <= start {
                continue;
            }
            let from = if from >= end {
                from.checked_sub(change.delete)?.checked_add(count)?
            } else {
                from.min(start)
            };
            *mark.get_mut("start")? = Json::from(from);
            *mark.get_mut("end")? =
                Json::from(to.max(end).checked_sub(change.delete)?.checked_add(count)?);
        }
        marks.retain(|m| m.get("start") != m.get("end"));
    }
    *block.get_mut("text")? = Json::String(tilo_actions::merged(was, now, written));
    Some(block)
}

/// The key beside a text, in a map an [`Edit::Merge`] writes, whose list is that text's marks;
/// and the key a read of the map gives them under.
const MARKS: &str = "marks";

/// What parts a mark's name from its value in the name the document keeps it under. Two marks of
/// one name with different values (two comments, two links) are two marks that may cover the
/// same words, so each is kept under its name and value: `comment` valued `"a"` under
/// `comment` + this + `"a"` (its value as JSON). A mark valued `true` (bold, italic) is kept
/// under its name alone.
const MARK_VALUE: char = '\u{1f}';

/// The logical mark name a reader sees, without the value used to distinguish
/// overlapping marks in the stored document.
#[must_use]
pub fn mark_name(stored: &str) -> &str {
    stored
        .split_once(MARK_VALUE)
        .map_or(stored, |(name, _)| name)
}

/// The name the document keeps the mark `name` valued `value` under ([`MARK_VALUE`]).
fn mark_key(name: &str, value: &Json) -> String {
    if *value == Json::Bool(true) {
        name.to_owned()
    } else {
        format!("{name}{MARK_VALUE}{value}")
    }
}

/// How a mark meets what is typed at its edges: as the document model's formatting marks do. A
/// write says its own marks whole, so what it types at a mark's end is in the mark when the write
/// says so; what someone else types there while the mark is made stays outside it.
const EXPAND: automerge::marks::ExpandMark = automerge::marks::ExpandMark::After;

/// Bring the marks on `text` to be `wanted` (each `{start, end, name, value}`, in characters), by
/// marking and unmarking only the characters whose mark differs: a mark is anchored to the
/// characters it covers, and moves with them when someone types before it at the same time.
/// Each mark is kept under its name and value ([`MARK_VALUE`]), so marks of one name with
/// different values may cover the same words.
fn marks_to(
    tx: &mut Transaction<'_>,
    text: &ObjId,
    wanted: &[Json],
) -> Result<(), automerge::AutomergeError> {
    type Coverage = Vec<Option<ScalarValue>>;
    let len = tx.length(text);
    let mut names: std::collections::BTreeMap<String, (Coverage, Coverage)> =
        std::collections::BTreeMap::new();
    let mut cover = |name: &str, live: bool, start: usize, end: usize, value: ScalarValue| {
        let (have, want) = names
            .entry(name.to_owned())
            .or_insert_with(|| (vec![None; len], vec![None; len]));
        let side = if live { have } else { want };
        for at in side.iter_mut().take(end.min(len)).skip(start) {
            *at = Some(value.clone());
        }
    };
    for mark in tx.marks(text)? {
        if !matches!(mark.value(), ScalarValue::Null) {
            cover(
                mark.name(),
                true,
                mark.start,
                mark.end,
                mark.value().clone(),
            );
        }
    }
    for mark in wanted {
        let at = |key: &str| {
            mark.get(key)
                .and_then(Json::as_u64)
                .and_then(|at| usize::try_from(at).ok())
                .ok_or(automerge::AutomergeError::Fail)
        };
        let name = mark
            .get("name")
            .and_then(Json::as_str)
            .ok_or(automerge::AutomergeError::Fail)?;
        let Some(value @ (Json::Bool(_) | Json::Number(_) | Json::String(_))) = mark.get("value")
        else {
            return Err(automerge::AutomergeError::Fail);
        };
        cover(
            &mark_key(name, value),
            false,
            at("start")?,
            at("end")?,
            scalar_of(value),
        );
    }
    for (name, (have, want)) in names {
        let mut at = 0;
        while at < len {
            let differs = |i: &usize| have.get(*i) != want.get(*i);
            if !differs(&at) {
                at = at.saturating_add(1);
                continue;
            }
            let value = want.get(at).cloned().flatten();
            let start = at;
            while at < len && differs(&at) && want.get(at).cloned().flatten() == value {
                at = at.saturating_add(1);
            }
            match value {
                Some(value) => tx.mark(
                    text,
                    automerge::marks::Mark::new(name.clone(), value, start, at),
                    EXPAND,
                )?,
                None => tx.unmark(text, &name, start, at, EXPAND)?,
            }
        }
    }
    Ok(())
}

/// An [`Edit::Merge`]: what it holds as text.
struct Merge<'a> {
    texts: &'a [String],
}

impl Merge<'_> {
    /// Bring what `prop` of `obj` holds to read as `value`, writing only what differs: a map, a
    /// list or a text kept and changed in place, so a concurrent change to another part of it
    /// stays. `text` when a string there is held as text. `before` is what it reads as now,
    /// when that is known without reading it: a part that reads as it did is not read at all.
    fn at(
        &self,
        tx: &mut Transaction<'_>,
        obj: &ObjId,
        prop: impl Into<automerge::Prop>,
        value: &Json,
        text: bool,
        before: Option<&Json>,
    ) -> Result<(), automerge::AutomergeError> {
        if before == Some(value) {
            return Ok(());
        }
        let prop = prop.into();
        let held = tx.get(obj, prop.clone())?;
        let held_object = |kind: ObjType| match &held {
            Some((automerge::Value::Object(held), id)) if *held == kind => Some(id.clone()),
            _ => None,
        };
        match value {
            Json::Object(fields) => {
                let map = match held_object(ObjType::Map) {
                    Some(map) => map,
                    None => tx.put_object(obj, prop, ObjType::Map)?,
                };
                // The marks beside a text are that text's own marks, never a list of their own.
                let marked = fields.get(MARKS).zip(
                    fields
                        .iter()
                        .find(|(key, value)| self.texts.contains(key) && value.is_string())
                        .map(|(key, _)| key),
                );
                let gone: Vec<String> = tx
                    .keys(&map)
                    .filter(|key| {
                        !fields.contains_key(key) || (marked.is_some() && key.as_str() == MARKS)
                    })
                    .collect();
                for key in gone {
                    tx.delete(&map, key.as_str())?;
                }
                for (key, value) in fields {
                    if marked.is_some() && key.as_str() == MARKS {
                        continue;
                    }
                    self.at(
                        tx,
                        &map,
                        key.as_str(),
                        value,
                        self.texts.contains(key),
                        before.and_then(|before| before.get(key)),
                    )?;
                }
                if let Some((marks, key)) = marked
                    && let Some((automerge::Value::Object(ObjType::Text), text)) =
                        tx.get(&map, key.as_str())?
                {
                    let marks = marks.as_array().ok_or(automerge::AutomergeError::Fail)?;
                    marks_to(tx, &text, marks)?;
                }
                Ok(())
            }
            Json::Array(items) => {
                let list = match held_object(ObjType::List) {
                    Some(list) => list,
                    None => tx.put_object(obj, prop, ObjType::List)?,
                };
                self.list(tx, &list, items, text, before.and_then(Json::as_array))
            }
            Json::String(wanted) if text => {
                let object = match held_object(ObjType::Text) {
                    Some(object) => object,
                    None => tx.put_object(obj, prop, ObjType::Text)?,
                };
                let before = match before.and_then(Json::as_str) {
                    Some(before) => before.to_owned(),
                    None => tx.text(&object)?,
                };
                match tilo_actions::splice_between(&before, wanted) {
                    Some(splice) => {
                        let delete = isize::try_from(splice.delete)
                            .map_err(|_| automerge::AutomergeError::Fail)?;
                        tx.splice_text(&object, splice.at, delete, &splice.insert)
                    }
                    None => Ok(()),
                }
            }
            scalar => {
                let wanted = scalar_of(scalar);
                match &held {
                    Some((automerge::Value::Scalar(held), _)) if held.as_ref() == &wanted => Ok(()),
                    _ => tx.put(obj, prop, wanted),
                }
            }
        }
    }

    /// Bring the list `list` to hold `items`: the items at either end that read alike stay as
    /// they are, those between are changed in place one for one, and what is left over on
    /// either side is removed or inserted. A paragraph edited is that paragraph changed, never
    /// one removed and another inserted.
    fn list(
        &self,
        tx: &mut Transaction<'_>,
        list: &ObjId,
        items: &[Json],
        text: bool,
        before: Option<&Vec<Json>>,
    ) -> Result<(), automerge::AutomergeError> {
        let read;
        let live: &[Json] = if let Some(before) = before {
            before
        } else {
            let look = Look {
                doc: &*tx,
                heads: None,
            };
            read = match look.json(list) {
                Json::Array(live) => live,
                _ => Vec::new(),
            };
            &read
        };
        // A text with no marks reads back without its empty marks array.
        // Match both ends before pairing edits, or an insertion rewrites
        // every shifted paragraph and Undo deletes the new last object.
        let aligned = |live: &Json, wanted: &Json| {
            live == wanted
                || (wanted.get(MARKS).is_some()
                    && self
                        .texts
                        .iter()
                        .any(|key| wanted.get(key).is_some_and(Json::is_string))
                    && same_block(live, wanted))
        };
        let start = live
            .iter()
            .zip(items)
            .take_while(|(live, wanted)| aligned(live, wanted))
            .count();
        let (live_rest, wanted_rest) = (
            live.get(start..).unwrap_or_default(),
            items.get(start..).unwrap_or_default(),
        );
        let end = live_rest
            .iter()
            .rev()
            .zip(wanted_rest.iter().rev())
            .take_while(|(live, wanted)| aligned(live, wanted))
            .count();
        let live_gap = live_rest.len().saturating_sub(end);
        let wanted_gap = wanted_rest.get(..wanted_rest.len().saturating_sub(end));
        let wanted_gap = wanted_gap.unwrap_or_default();
        let paired = live_gap.min(wanted_gap.len());
        for (at, wanted) in (start..).zip(wanted_gap.iter().take(paired)) {
            self.at(tx, list, at, wanted, text, live.get(at))?;
        }
        let after = start.saturating_add(paired);
        for _ in paired..live_gap {
            tx.delete(list, after)?;
        }
        for (at, wanted) in (after..).zip(wanted_gap.iter().skip(paired)) {
            match wanted {
                Json::Object(_) => {
                    tx.insert_object(list, at, ObjType::Map)?;
                }
                Json::Array(_) => {
                    tx.insert_object(list, at, ObjType::List)?;
                }
                Json::String(_) if text => {
                    tx.insert_object(list, at, ObjType::Text)?;
                }
                scalar => {
                    tx.insert(list, at, scalar_of(scalar))?;
                    continue;
                }
            }
            self.at(tx, list, at, wanted, text, None)?;
        }
        Ok(())
    }
}

/// Puts `value` at `key` of the map `obj`: a scalar as itself, an object as a map, an array as a
/// list.
fn put_json(
    tx: &mut Transaction<'_>,
    obj: &ObjId,
    key: &str,
    value: &Json,
) -> Result<(), automerge::AutomergeError> {
    match value {
        Json::Object(fields) => {
            let map = tx.put_object(obj, key, ObjType::Map)?;
            for (name, value) in fields {
                put_json(tx, &map, name, value)?;
            }
            Ok(())
        }
        Json::Array(items) => {
            let list = tx.put_object(obj, key, ObjType::List)?;
            for (at, item) in items.iter().enumerate() {
                insert_json(tx, &list, at, item)?;
            }
            Ok(())
        }
        scalar => tx.put(obj, key, scalar_of(scalar)),
    }
}

fn insert_json(
    tx: &mut Transaction<'_>,
    list: &ObjId,
    at: usize,
    value: &Json,
) -> Result<(), automerge::AutomergeError> {
    match value {
        Json::Object(fields) => {
            let map = tx.insert_object(list, at, ObjType::Map)?;
            for (name, value) in fields {
                put_json(tx, &map, name, value)?;
            }
            Ok(())
        }
        Json::Array(items) => {
            let inner = tx.insert_object(list, at, ObjType::List)?;
            for (index, item) in items.iter().enumerate() {
                insert_json(tx, &inner, index, item)?;
            }
            Ok(())
        }
        scalar => tx.insert(list, at, scalar_of(scalar)),
    }
}

fn scalar_of(value: &Json) -> ScalarValue {
    match value {
        Json::Bool(flag) => ScalarValue::Boolean(*flag),
        Json::Number(number) => number.as_i64().map_or_else(
            || ScalarValue::F64(number.as_f64().unwrap_or_default()),
            ScalarValue::Int,
        ),
        Json::String(text) => ScalarValue::Str(text.as_str().into()),
        Json::Null | Json::Array(_) | Json::Object(_) => ScalarValue::Null,
    }
}

/// What the map `obj` of `doc` holds, as JSON.
pub(crate) fn json_of(doc: &automerge::Automerge, obj: &ObjId) -> Json {
    AsOf { doc, heads: None }.json(obj)
}

/// A document read as it stood at `heads`, or as it stands with none.
pub(crate) type AsOf<'a> = Look<'a, automerge::Automerge>;

/// A document, or a transaction writing one, read as it stood at `heads`, or as it stands with
/// none.
pub(crate) struct Look<'a, D: automerge::ReadDoc> {
    pub doc: &'a D,
    pub heads: Option<&'a [automerge::ChangeHash]>,
}

impl<D: automerge::ReadDoc> Look<'_, D> {
    pub(crate) fn get(
        &self,
        obj: &ObjId,
        prop: impl Into<automerge::Prop>,
    ) -> Option<(automerge::Value<'_>, ObjId)> {
        match self.heads {
            Some(heads) => self.doc.get_at(obj, prop, heads),
            None => self.doc.get(obj, prop),
        }
        .ok()
        .flatten()
    }

    pub(crate) fn keys(&self, obj: &ObjId) -> Vec<String> {
        match self.heads {
            Some(heads) => self.doc.keys_at(obj, heads).collect(),
            None => self.doc.keys(obj).collect(),
        }
    }

    pub(crate) fn length(&self, obj: &ObjId) -> usize {
        match self.heads {
            Some(heads) => self.doc.length_at(obj, heads),
            None => self.doc.length(obj),
        }
    }

    /// The marks on the text `obj`, each `{start, end, name, value}`, in the order they stand.
    fn marks(&self, obj: &ObjId) -> Vec<Json> {
        match self.heads {
            Some(heads) => self.doc.marks_at(obj, heads),
            None => self.doc.marks(obj),
        }
        .unwrap_or_default()
        .into_iter()
        .filter_map(|mark| {
            let value = match mark.value() {
                ScalarValue::Boolean(flag) => Json::Bool(*flag),
                ScalarValue::Int(number) => Json::from(*number),
                ScalarValue::Uint(number) => Json::from(*number),
                ScalarValue::F64(number) => Json::from(*number),
                ScalarValue::Str(text) => Json::String(text.to_string()),
                _ => return None,
            };
            let name = mark_name(mark.name());
            Some(serde_json::json!({
                "start": mark.start,
                "end": mark.end,
                "name": name,
                "value": value,
            }))
        })
        .collect()
    }

    pub(crate) fn text(&self, obj: &ObjId) -> String {
        match self.heads {
            Some(heads) => self.doc.text_at(obj, heads),
            None => self.doc.text(obj),
        }
        .unwrap_or_default()
    }

    /// The object `obj` as JSON: texts as strings, counters as numbers.
    pub(crate) fn json(&self, obj: &ObjId) -> Json {
        let value_of = |held: Option<(automerge::Value<'_>, ObjId)>| -> Json {
            match held {
                Some((automerge::Value::Object(_), inner)) => self.json(&inner),
                Some((automerge::Value::Scalar(scalar), _)) => match scalar.as_ref() {
                    ScalarValue::Str(text) => Json::String(text.to_string()),
                    ScalarValue::Int(number) => Json::from(*number),
                    ScalarValue::Uint(number) => Json::from(*number),
                    ScalarValue::F64(number) => Json::from(*number),
                    ScalarValue::Counter(counter) => Json::from(i64::from(counter)),
                    ScalarValue::Boolean(flag) => Json::Bool(*flag),
                    _ => Json::Null,
                },
                None => Json::Null,
            }
        };
        let value_at = |prop: automerge::Prop| value_of(self.get(obj, prop));
        match self.doc.object_type(obj) {
            Ok(ObjType::Text) => Json::String(self.text(obj)),
            Ok(ObjType::List) => Json::Array(
                (0..self.length(obj))
                    .map(|at| value_at(automerge::Prop::Seq(at)))
                    .collect(),
            ),
            Ok(ObjType::Map | ObjType::Table) => {
                let mut map = serde_json::Map::new();
                // A text's marks read beside it, as an [`Edit::Merge`] writes them.
                let mut marks = Vec::new();
                for key in self.keys(obj) {
                    let held = self.get(obj, key.as_str());
                    if marks.is_empty()
                        && let Some((automerge::Value::Object(ObjType::Text), text)) = &held
                    {
                        marks = self.marks(text);
                    }
                    map.insert(key, value_of(held));
                }
                if !marks.is_empty() {
                    map.insert(MARKS.to_owned(), Json::Array(marks));
                }
                Json::Object(map)
            }
            Err(_) => Json::Null,
        }
    }
}
