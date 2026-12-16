//! A workspace's governance as the parts one device changes: each part is a
//! digest over the document keys holding it, so a writer names what its change
//! touches and every receiver diffing the same batch reaches the same list.

use std::collections::BTreeMap;

use automerge::{AutoCommit, ObjId, ObjType, Prop, ROOT, ReadDoc, ScalarValue, Value};
use serde::{Deserialize, Serialize};
use tilo_action_policy::roles::governance;

/// The document key older builds kept the call policy under.
const MEDIA_KEY: &str = "media_policy_v1";
/// The document key holding the hosts serving a workspace.
const KEEPING_DEVICES_KEY: &str = "keeping_devices_v1";
/// The document key holding how many copies of a workspace its holders keep.
const COPIES_KEY: &str = crate::state::COPY_POLICY_KEY;
/// The document key holding what each of a workspace's calls allows.
const CALLS_KEY: &str = "calls_v1";
/// The document key holding the app versions a workspace runs.
const VERSIONS_KEY: &str = "app_versions_v1";
/// The document keys of the attestors a workspace trusts and the publisher
/// keys it refuses.
const TRUST_KEYS: [&str; 2] = ["package_attestors_v1", "package_revoked_v1"];
/// The document key of the registries a workspace fetches apps from.
const REGISTRIES_KEY: &str = "package_registries_v1";
/// The document keys holding what a workspace vouches for the record history it
/// published and the checkpoint it rests on: [`GovernanceRow::Checkpoints`], which only a
/// keeper's `SETTINGS` publishes.
pub(crate) const CHECKPOINT_KEYS: [&str; 3] = [
    "document_checkpoint_coverage_v2",
    "document_durability_receipts_v2",
    "native_checkpoint_root_v1",
];

/// One part of a workspace's governance, as one device's operation changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum GovernanceRow {
    /// The structural owner: never a change anyone writes.
    Owner,
    /// Invitation receipts and the invitation parts they share: what the
    /// membership log's admissions read.
    Membership,
    /// Device rows and the display names beside them.
    Identities,
    /// The workspace's name, its saved grant sets and its entry.
    Settings,
    /// The call policy older builds kept: calls are presence now, so nothing
    /// writes it, and it keeps its place so stored operations read the same.
    RetiredMedia,
    /// The app versions the workspace runs.
    Versions,
    /// The attestors whose signatures it accepts and the publisher keys it
    /// refuses.
    PackageTrust,
    /// The registries it fetches apps from.
    PackageRegistries,
    /// Checkpoint coverage, durability receipts and import floors.
    Checkpoints,
    /// The hosts serving the workspace.
    Hosts,
    /// The operation log itself: its growth is [`crate::members::growth`]'s.
    Log,
    /// The capabilities the workspace gives its apps' sandboxes.
    Sandbox,
    /// Where each document's history stood when a device was removed
    /// ([`crate::removals`]).
    Removals,
    /// What history of theirs a change that took someone's standing away
    /// kept ([`crate::standing`]): written with that change, by whoever may
    /// make it.
    Standing,
    /// What each of its calls allows: whether it was ended, what everyone in it may do, and
    /// whom it denies what.
    Calls,
}

impl GovernanceRow {
    const ALL: [Self; 15] = [
        Self::Owner,
        Self::Membership,
        Self::Identities,
        Self::Settings,
        Self::RetiredMedia,
        Self::Versions,
        Self::PackageTrust,
        Self::PackageRegistries,
        Self::Checkpoints,
        Self::Hosts,
        Self::Log,
        Self::Sandbox,
        Self::Removals,
        Self::Standing,
        Self::Calls,
    ];

    /// The digest of this part of `doc`: every value it holds, whatever shape
    /// a writer gave it, and in one order on every device.
    fn digest(self, doc: Option<&AutoCommit>) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        let Some(doc) = doc else {
            return *hasher.finalize().as_bytes();
        };
        let mut encoded = Vec::new();
        if self == Self::Log {
            for (key, bytes) in crate::members::replay::raw(doc) {
                encoded.extend_from_slice(key.as_bytes());
                encoded.push(0);
                encoded.extend_from_slice(&bytes);
                encoded.push(0xff);
            }
        } else {
            for key in self.keys() {
                encoded.extend_from_slice(key.as_bytes());
                encoded.push(0xff);
                if let Ok(Some((value, object))) = doc.get(ROOT, *key) {
                    encode(doc, &value, &object, &mut encoded);
                }
            }
        }
        hasher.update(&encoded);
        *hasher.finalize().as_bytes()
    }

    /// The document keys that hold this part, other than the operation log,
    /// which [`GovernanceRow::digest`] reads as the operations it holds.
    fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Owner => &["owner", crate::state::seed::FOUNDER],
            Self::Membership => &["invitation_receipts_v1", "invitation_parts_v1"],
            Self::Sandbox => &["sandbox"],
            Self::Identities => &["peers", "peer_identities_v1", crate::marks::FIELD_V1],
            Self::Settings => &["name", "presets_v1", "entry_v1"],
            Self::RetiredMedia => &[MEDIA_KEY],
            Self::Versions => &[VERSIONS_KEY],
            Self::PackageTrust => &TRUST_KEYS,
            Self::PackageRegistries => &[REGISTRIES_KEY],
            Self::Checkpoints => &CHECKPOINT_KEYS,
            Self::Hosts => &[KEEPING_DEVICES_KEY, COPIES_KEY],
            Self::Removals => &[crate::removals::FIELD_V1],
            Self::Standing => &[crate::standing::FIELD_V1],
            Self::Calls => &[CALLS_KEY],
            Self::Log => &[],
        }
    }

    /// The governance action that decides this part, when one action does.
    /// Parts whose change is decided by their own rule have none here
    /// ([`crate::workspace::membership`]).
    #[must_use]
    pub fn action(self) -> Option<&'static str> {
        match self {
            Self::RetiredMedia | Self::Checkpoints | Self::Hosts | Self::Removals => {
                Some(governance::SETTINGS)
            }
            Self::Versions | Self::PackageTrust | Self::PackageRegistries => {
                Some(governance::INSTALL_APP)
            }
            Self::Calls => Some(governance::CALL),
            Self::Owner
            | Self::Membership
            | Self::Identities
            | Self::Settings
            | Self::Log
            | Self::Sandbox
            | Self::Standing => None,
        }
    }
}

/// Every part of `doc`'s governance, each as a digest of what it holds.
#[must_use]
pub fn governance_rows(doc: Option<&AutoCommit>) -> BTreeMap<GovernanceRow, [u8; 32]> {
    GovernanceRow::ALL
        .into_iter()
        .map(|row| (row, row.digest(doc)))
        .collect()
}

/// The parts of `before`'s governance `after` changes, other than the operation
/// log and — unless `membership` — the membership rows that log projects.
#[must_use]
pub fn changed_rows(
    before: Option<&AutoCommit>,
    after: Option<&AutoCommit>,
    membership: bool,
) -> Vec<GovernanceRow> {
    let held = governance_rows(before);
    let written = governance_rows(after);
    held.into_iter()
        .filter(|(row, digest)| {
            *row != GovernanceRow::Log
                && (membership || *row != GovernanceRow::Membership)
                && written.get(row) != Some(digest)
        })
        .map(|(row, _)| row)
        .collect()
}

/// [`changed_rows`] of `after`, which is `before` with `changes` applied on
/// top of it.
///
/// A value of the document changes only where an operation of `changes`
/// wrote, so only the parts holding a key those operations name are compared,
/// and of a part's map only the entries they name. A change to a workspace of
/// hundreds then costs what it wrote rather than an encoding of every
/// member's row, twice. Where the operations do not say where they wrote
/// (an object this reading cannot place), every part is compared as
/// [`changed_rows`] compares it.
#[must_use]
pub fn changed_rows_by(
    before: &AutoCommit,
    after: &AutoCommit,
    changes: &[automerge::Change],
    membership: bool,
) -> Vec<GovernanceRow> {
    let Some(touched) = touched(after, changes) else {
        return changed_rows(Some(before), Some(after), membership);
    };
    changed_rows_where(before, after, &touched, membership)
}

/// [`changed_rows_by`] where the changes wrote `touched`, as [`touched`] reads it.
pub(crate) fn changed_rows_where(
    before: &AutoCommit,
    after: &AutoCommit,
    touched: &BTreeMap<String, Wrote>,
    membership: bool,
) -> Vec<GovernanceRow> {
    GovernanceRow::ALL
        .into_iter()
        .filter(|row| {
            *row != GovernanceRow::Log
                && (membership || *row != GovernanceRow::Membership)
                && row.keys().iter().any(|key| {
                    touched
                        .get(*key)
                        .is_some_and(|wrote| differs(before, after, key, wrote))
                })
        })
        .collect()
}

/// The parts `changes` wrote to at all, read against `after`, the
/// document holding them, whether or not the batch they are part of leaves
/// those parts changed. `None` when an operation names an object that cannot
/// be placed under a key.
pub(crate) fn written_rows(
    after: &AutoCommit,
    changes: &[automerge::Change],
) -> Option<Vec<GovernanceRow>> {
    let touched = touched(after, changes)?;
    Some(
        GovernanceRow::ALL
            .into_iter()
            .filter(|row| {
                *row != GovernanceRow::Log
                    && row.keys().iter().any(|key| touched.contains_key(*key))
            })
            .collect(),
    )
}

/// How many changes back from its heads [`written_since`] reads a document.
const WRITTEN_SINCE_STEPS: usize = 8;

/// The document keys the changes `doc` holds beyond `heads` wrote under, as [`touched`] names
/// them: read back from the newest change through its parents, a few at most, so a document a few
/// changes of its own past `heads` costs those changes. `None` when `heads` is not reached in
/// those changes, or the changes do not say where they wrote.
pub(crate) fn written_since(
    doc: &AutoCommit,
    heads: &[automerge::ChangeHash],
) -> Option<BTreeMap<String, Wrote>> {
    let later = changes_back_to(doc, WRITTEN_SINCE_STEPS, |at| {
        at.len() == heads.len() && at.iter().all(|hash| heads.contains(hash))
    })?;
    touched(doc, &later)
}

/// The changes `doc` holds beyond the first heads `reached` accepts, read back from its newest
/// change through its parents, at most `steps` of them: `None` when no state within them is
/// reached. A merge's dependencies name more than the state they reach, so each step's heads are
/// the frontier's changes no other of them descends from ([`state_heads`]), and the walk reads the
/// change graph alone: the changes found are built in one pass, which costs the document, not the
/// change.
pub(crate) fn changes_back_to(
    doc: &AutoCommit,
    steps: usize,
    reached: impl Fn(&[automerge::ChangeHash]) -> bool,
) -> Option<Vec<automerge::Change>> {
    let held = doc.committed_document();
    let mut at = held.get_heads();
    for _ in 0..=steps {
        let heads = state_heads(held, &at, steps);
        if reached(&heads) {
            return Some(held.get_changes(&heads));
        }
        let mut next: Vec<automerge::ChangeHash> = at
            .iter()
            .filter_map(|hash| held.get_change_meta_by_hash(hash))
            .flat_map(|meta| meta.deps)
            .collect();
        next.sort_unstable();
        next.dedup();
        if next.is_empty() {
            return None;
        }
        at = next;
    }
    None
}

/// The heads of the state a `frontier` of changes reaches: those of its changes no other
/// descends from, read back at most `steps` changes. A merge's dependencies name more than the
/// state's heads when one change is an ancestor of another.
fn state_heads(
    held: &automerge::Automerge,
    frontier: &[automerge::ChangeHash],
    steps: usize,
) -> Vec<automerge::ChangeHash> {
    frontier
        .iter()
        .copied()
        .filter(|candidate| {
            !frontier
                .iter()
                .any(|other| other != candidate && descends_from(held, *other, *candidate, steps))
        })
        .collect()
}

/// Whether `from` is `ancestor`, or descends from it, at most `steps` changes back.
fn descends_from(
    held: &automerge::Automerge,
    from: automerge::ChangeHash,
    ancestor: automerge::ChangeHash,
    steps: usize,
) -> bool {
    let mut at = vec![from];
    for _ in 0..steps {
        let mut next = Vec::new();
        for hash in &at {
            let Some(meta) = held.get_change_meta_by_hash(hash) else {
                return false;
            };
            if meta.deps.contains(&ancestor) {
                return true;
            }
            next.extend(meta.deps);
        }
        if next.is_empty() {
            return false;
        }
        at = next;
    }
    false
}

/// Whether `touched` names nothing but checkpoint coverage, durable receipts and the checks a
/// key holder keeps of the checkpoints it read: rows no judgement of who may write reads.
pub(crate) fn only_coverage(touched: &BTreeMap<String, Wrote>) -> bool {
    touched.keys().all(|key| {
        key == crate::coverage::FIELD_V2
            || key == crate::durability::FIELD_V2
            || key == crate::CHECKPOINT_CHECKS_KEY
    })
}

/// Whether `changes` write a key of the workspace's root object that begins with `prefix`, read
/// where `touched` placed them or, when an operation named no object it could place, from the
/// changes themselves.
pub(crate) fn writes_under(
    touched: Option<&BTreeMap<String, Wrote>>,
    changes: &[automerge::Change],
    prefix: &str,
) -> bool {
    use automerge::legacy::{Key, ObjectId};
    if let Some(touched) = touched {
        return touched.keys().any(|key| key.starts_with(prefix));
    }
    changes.iter().any(|change| {
        change.decode().operations.iter().any(|op| {
            matches!(
                (&op.obj, &op.key),
                (ObjectId::Root, Key::Map(key)) if key.starts_with(prefix)
            )
        })
    })
}

/// Where operations wrote under one document key.
#[derive(Debug)]
pub(crate) enum Wrote {
    /// The key's value as a whole: the key itself, or something nested
    /// deeper than its map's entries.
    Whole,
    /// These entries of the map the key holds.
    Entries(std::collections::BTreeSet<String>),
}

/// The document key an object lies under, and where: `Some(None)` directly (its entries are that
/// key's map's), `Some(Some(row))` as the row `row` of that map, and `None` deeper.
type Placed = (String, Option<Option<String>>);

/// Where each object the operations of a batch name lies in the document holding them, by its
/// id: placed once however many of the batch's changes name it.
pub(crate) type Places = BTreeMap<(u64, Vec<u8>), Option<Placed>>;

/// One change's writes, decoded once: the document keys it writes as a whole (the key itself,
/// or something nested deeper than an entry), and the entries it writes under the maps of rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct Written {
    /// The keys written as a whole.
    pub whole: std::collections::BTreeSet<String>,
    /// The maps of rows whose map a change makes at the key, writing no entry with it.
    pub made: std::collections::BTreeSet<String>,
    /// The entries written under the maps of rows, by key.
    pub entries: BTreeMap<String, std::collections::BTreeSet<String>>,
}

impl Written {
    /// The keys written, as [`Wrote`] names where.
    pub(crate) fn keys(&self) -> BTreeMap<String, Wrote> {
        let mut keys: BTreeMap<String, Wrote> = self
            .entries
            .iter()
            .map(|(key, entries)| (key.clone(), Wrote::Entries(entries.clone())))
            .collect();
        for key in self.whole.iter().chain(&self.made) {
            keys.insert(key.clone(), Wrote::Whole);
        }
        keys
    }

    /// The entries written under `key`, or `None` when the key itself, or something below an
    /// entry, was written: then the key is compared whole.
    pub(crate) fn entries_of(&self, key: &str) -> Option<std::collections::BTreeSet<String>> {
        if self.whole.contains(key) {
            return None;
        }
        Some(self.entries.get(key).cloned().unwrap_or_default())
    }

    /// Fold `other`'s writes in: a key written whole stays whole.
    pub(crate) fn merge(&mut self, other: &Self) {
        for key in &other.whole {
            self.whole.insert(key.clone());
            self.made.remove(key);
            self.entries.remove(key);
        }
        for key in &other.made {
            if !self.whole.contains(key) {
                self.made.insert(key.clone());
            }
        }
        for (key, entries) in &other.entries {
            if self.whole.contains(key) {
                continue;
            }
            self.entries
                .entry(key.clone())
                .or_default()
                .extend(entries.iter().cloned());
        }
    }

    fn whole_key(&mut self, key: String) {
        // A device's marks are read into its row ([`crate::marks`]): rewriting them rewrites
        // every row.
        if key == crate::marks::FIELD_V1 {
            self.whole_key("peer_identities_v1".to_owned());
        }
        self.entries.remove(&key);
        self.made.remove(&key);
        self.whole.insert(key);
    }

    fn made_map(&mut self, key: String) {
        if !self.whole.contains(&key) {
            self.made.insert(key);
        }
    }

    fn entry(&mut self, key: &str, entry: String) {
        // A mark against a device is read into its row ([`crate::marks`]): writing it writes
        // that row.
        if key == crate::marks::FIELD_V1
            && let Some(device) = crate::marks::device_of(&entry)
        {
            self.entry("peer_identities_v1", device.to_owned());
        }
        if self.whole.contains(key) {
            return;
        }
        self.entries
            .entry(key.to_owned())
            .or_default()
            .insert(entry);
    }
}

/// One change's operations placed in `after`, the document holding them: the keys and entries
/// they write. `None` when an operation names an object that cannot be placed under a key.
pub(crate) fn written_ops(
    after: &AutoCommit,
    placed: &mut Places,
    operations: &[automerge::legacy::Op],
) -> Option<Written> {
    use automerge::legacy::{Key, ObjectId};
    // Where each object an operation names lies: the document key it is held
    // under, and whether directly (its entries are that key's map's) or
    // deeper. Placed through its own parents, never by reading every key of
    // the document, whose operation log grows with every admission.
    let mut place = |id: &automerge::legacy::OpId| -> Option<Placed> {
        placed
            .entry((id.0, id.1.to_bytes().to_vec()))
            .or_insert_with(|| {
                let (object, _) = after.import(&format!("{}@{}", id.0, id.1)).ok()?;
                let parents: Vec<_> = after.parents(&object).ok()?.collect();
                let top = parents.last()?;
                let Prop::Map(key) = &top.prop else {
                    return None;
                };
                // The key's own entries are what an operation on its map writes; one on a row map
                // one level under it writes that row, which is compared whole. Deeper, the key is
                // compared whole.
                let row = match parents.as_slice() {
                    [_] => Some(None),
                    [row, _] => match &row.prop {
                        Prop::Map(row) => Some(Some(row.clone())),
                        Prop::Seq(_) => None,
                    },
                    _ => None,
                };
                Some((key.clone(), row))
            })
            .clone()
    };
    let mut written = Written::default();
    for op in operations {
        match (&op.obj, &op.key) {
            (ObjectId::Root, Key::Map(key)) => {
                if matches!(
                    op.action,
                    automerge::legacy::OpType::Make(automerge::ObjType::Map)
                ) {
                    written.made_map(key.to_string());
                } else {
                    written.whole_key(key.to_string());
                }
            }
            (ObjectId::Root, Key::Seq(_)) => return None,
            (ObjectId::Id(id), key) => {
                let (root, row) = place(id)?;
                match (row, key) {
                    (Some(Some(row)), _) => written.entry(&root, row),
                    (Some(None), Key::Map(entry)) => written.entry(&root, entry.to_string()),
                    // A list's element, or something nested deeper: the
                    // key it lies under, rewritten whole.
                    _ => written.whole_key(root),
                }
            }
        }
    }
    Some(written)
}

/// The document keys `changes` wrote under, each with where, read against
/// `after`, the document holding them. `None` when an operation names an
/// object that cannot be placed under a key.
pub(crate) fn touched(
    after: &AutoCommit,
    changes: &[automerge::Change],
) -> Option<BTreeMap<String, Wrote>> {
    Some(written_of(after, changes)?.keys())
}

/// [`touched`] over the writes of every change, folded into one.
pub(crate) fn written_of(after: &AutoCommit, changes: &[automerge::Change]) -> Option<Written> {
    let mut places = Places::default();
    let mut all = Written::default();
    for change in changes {
        all.merge(&written_ops(
            after,
            &mut places,
            &change.decode().operations,
        )?);
    }
    Some(all)
}

/// The entries of the map under `key` that `changes` themselves write, read against `after`.
/// `None` when they write the key itself (other than making its map) or something below an
/// entry: then the key is compared whole. A change that makes the map writes no entry with it,
/// and the entries another change adds are that change's, so a check over one device's changes
/// reads that device's rows alone.
pub(crate) fn entries_written(
    after: &AutoCommit,
    changes: &[automerge::Change],
    key: &str,
) -> Option<std::collections::BTreeSet<String>> {
    written_of(after, changes)?.entries_of(key)
}

/// Whether what `wrote` names under `key` reads differently in `before` and
/// `after`, encoded as [`GovernanceRow::digest`] encodes it.
fn differs(before: &AutoCommit, after: &AutoCommit, key: &str, wrote: &Wrote) -> bool {
    let at = |doc: &AutoCommit, object: &ObjId, prop: Prop| {
        let mut encoded = Vec::new();
        if let Ok(Some((value, child))) = doc.get(object, prop) {
            encoded.push(1);
            encode(doc, &value, &child, &mut encoded);
        }
        encoded
    };
    let map = |doc: &AutoCommit| match doc.get(ROOT, key) {
        Ok(Some((Value::Object(ObjType::Map | ObjType::Table), object))) => Some(object),
        _ => None,
    };
    match (wrote, map(before), map(after)) {
        (Wrote::Entries(entries), Some(held), Some(written)) if held == written => {
            entries.iter().any(|entry| {
                at(before, &held, Prop::Map(entry.clone()))
                    != at(after, &written, Prop::Map(entry.clone()))
            })
        }
        _ => {
            at(before, &ROOT, Prop::Map(key.to_owned()))
                != at(after, &ROOT, Prop::Map(key.to_owned()))
        }
    }
}

/// `value` at `object`, as bytes that are the same on every device holding it.
fn encode(doc: &AutoCommit, value: &Value<'_>, object: &ObjId, out: &mut Vec<u8>) {
    match value {
        Value::Object(ObjType::Map | ObjType::Table) => {
            out.push(1);
            let mut keys: Vec<String> = doc.keys(object).collect();
            keys.sort();
            for key in keys {
                out.extend_from_slice(key.as_bytes());
                out.push(0);
                if let Ok(Some((value, child))) = doc.get(object, key.as_str()) {
                    encode(doc, &value, &child, out);
                }
            }
        }
        Value::Object(ObjType::List) => {
            out.push(2);
            for index in 0..doc.length(object) {
                out.push(0);
                if let Ok(Some((value, child))) = doc.get(object, Prop::Seq(index)) {
                    encode(doc, &value, &child, out);
                }
            }
        }
        Value::Object(ObjType::Text) => {
            out.push(3);
            if let Ok(text) = doc.text(object) {
                out.extend_from_slice(text.as_bytes());
            }
        }
        Value::Scalar(scalar) => {
            out.push(4);
            match scalar.as_ref() {
                ScalarValue::Bytes(bytes) => {
                    out.push(0);
                    out.extend_from_slice(bytes);
                }
                ScalarValue::Str(text) => {
                    out.push(1);
                    out.extend_from_slice(text.as_bytes());
                }
                ScalarValue::Boolean(flag) => {
                    out.push(2);
                    out.push(u8::from(*flag));
                }
                other => {
                    out.push(3);
                    out.extend_from_slice(format!("{other:?}").as_bytes());
                }
            }
        }
    }
}
