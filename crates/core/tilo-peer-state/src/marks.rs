//! What a workspace holds against a device beside the device's own row: the revocations naming
//! it, the removals that took it off the member list, and the readmissions that answered them.
//!
//! A device row is one value, and of two writes of it made at once the last writer's stands. A
//! mark kept in the row would be lost wherever the device's own write of its row (a renewal, say)
//! reached a copy before the mark did. So each mark is an entry of its own in [`FIELD_V1`], which
//! the workspace is founded with: keyed `<device>/<kind>/<id>`, written once and never rewritten
//! or deleted ([`kept`]), and read into the device's row by every reader of the rows. Every copy
//! then holds the same marks, in whichever order it took the writes.
//!
//! A device is removed while one of its removals is answered by no readmission. A readmission
//! names the removals it answers, so a removal made beside it stands.

use std::collections::{BTreeMap, BTreeSet};

use automerge::transaction::Transactable as _;
use automerge::{AutoCommit, ChangeHash, ObjId, ObjType, ROOT, ReadDoc, ScalarValue, Value};
use tilo_user_identity::RevocationEntry;

use crate::workspace::WorkspaceRefusal;

/// The document key of the marks.
pub(crate) const FIELD_V1: &str = "device_marks_v1";
/// The kinds of mark.
const REVOKED: &str = "revoked";
const REMOVED: &str = "removed";
const READMITTED: &str = "readmitted";

/// The marks a workspace holds against one device.
#[derive(Default)]
pub(crate) struct Marks {
    revocations: Vec<RevocationEntry>,
    /// Each removal, with the change that wrote it.
    removals: BTreeMap<String, Option<ChangeHash>>,
    answered: BTreeSet<String>,
    /// Whether a readmission was recorded: then the marks alone say whether it is removed.
    readmitted: bool,
}

impl Marks {
    fn add(&mut self, (kind, id): (&str, &str), bytes: &[u8], written: Option<ChangeHash>) {
        match kind {
            REVOKED => self.revocations.extend(revocation(bytes)),
            REMOVED => {
                self.removals.insert(id.to_owned(), written);
            }
            READMITTED => {
                self.readmitted = true;
                self.answered.extend(answered(bytes));
            }
            _ => {}
        }
    }

    /// The removals no readmission answered, each with the change that wrote it.
    pub(crate) fn unanswered(&self) -> impl Iterator<Item = (&String, &Option<ChangeHash>)> {
        self.removals
            .iter()
            .filter(|(id, _)| !self.answered.contains(*id))
    }

    /// `row` as these marks leave it: carrying every revocation, and removed while a removal
    /// stands unanswered.
    pub(crate) fn apply(&self, row: &mut crate::state::DeviceRow) {
        let held = row.revocations.len();
        for entry in &self.revocations {
            if !row.revocations.contains(entry) {
                row.revocations.push(entry.clone());
            }
        }
        if row.revocations.len() != held {
            tilo_user_identity::sort_revocations(&mut row.revocations);
        }
        if !self.removals.is_empty() || self.readmitted {
            row.removed = self.unanswered().next().is_some();
        }
    }

    fn is_empty(&self) -> bool {
        self.revocations.is_empty() && self.removals.is_empty() && !self.readmitted
    }
}

/// The marks `read` holds against each device, by its key: read once for a reading of every row.
pub(crate) fn all<R: crate::workspace::read::WorkspaceRead>(read: &R) -> BTreeMap<String, Marks> {
    use crate::workspace::read::{Selection, WorkspaceValue};
    let mut marks: BTreeMap<String, Marks> = BTreeMap::new();
    // Marks that do not read are none: the rows read as stored.
    let _ = read.visit_property(&ROOT, FIELD_V1, Selection::Winner, |value| {
        let WorkspaceValue::Object { object, .. } = value else {
            return Ok(());
        };
        read.visit_entries(&object, Selection::Winner, &mut |key, values| {
            if let (Some((device, kind, id)), [WorkspaceValue::Bytes(bytes)]) = (parts(key), values)
            {
                marks
                    .entry(device.to_owned())
                    .or_default()
                    .add((kind, id), bytes, None);
            }
            Ok::<(), std::convert::Infallible>(())
        })
        .map(drop)
    });
    marks
}

/// The marks `doc` holds against `device` (hex), as it stood at `heads` (now, with none).
pub(crate) fn of(doc: &AutoCommit, heads: Option<&[ChangeHash]>, device: &str) -> Marks {
    let mut marks = Marks::default();
    let map = match heads {
        Some(heads) => doc.get_at(ROOT, FIELD_V1, heads),
        None => doc.get(ROOT, FIELD_V1),
    };
    let Ok(Some((Value::Object(_), map))) = map else {
        return marks;
    };
    // Every key of the device's lies between `<device>/` and `<device>0`, `0` following `/`.
    let range = format!("{device}/")..format!("{device}0");
    let items = match heads {
        Some(heads) => doc.map_range_at(&map, range, heads),
        None => doc.map_range(&map, range),
    };
    for item in items {
        if let (
            Some((_, kind, id)),
            automerge::ValueRef::Scalar(automerge::ScalarValueRef::Bytes(bytes)),
        ) = (parts(&item.key), &item.value)
        {
            let written = (kind == REMOVED)
                .then(|| doc.hash_for_opid(&item.id()))
                .flatten();
            marks.add((kind, id), bytes, written);
        }
    }
    marks
}

/// `bytes`, `device`'s row as `doc` stores it, with the marks `doc` holds against it at `heads`
/// (now, with none). A row that does not decode is read as stored, and refused as such.
pub(crate) fn merged(
    doc: &AutoCommit,
    heads: Option<&[ChangeHash]>,
    device: &str,
    bytes: Vec<u8>,
) -> Vec<u8> {
    let marks = of(doc, heads, device);
    merged_with(&marks, bytes)
}

/// `bytes`, a device row, with `marks` read into it.
pub(crate) fn merged_with(marks: &Marks, bytes: Vec<u8>) -> Vec<u8> {
    if marks.is_empty() {
        return bytes;
    }
    let Ok(mut row) = crate::state::DeviceRow::decode(&bytes) else {
        return bytes;
    };
    marks.apply(&mut row);
    row.encode().unwrap_or(bytes)
}

/// The changes that wrote the removals of `device` that `doc` holds unanswered: what each had
/// seen is what the device wrote as a member.
pub(crate) fn removals(doc: &AutoCommit, device: &[u8; 32]) -> Vec<ChangeHash> {
    let marks = of(doc, None, &hex::encode(device));
    marks.unanswered().filter_map(|(_, hash)| *hash).collect()
}

/// Record `entry` against the device it revokes. Whether it was not recorded already.
///
/// # Errors
/// The document refuses the write.
pub(crate) fn revoke(doc: &mut AutoCommit, entry: &RevocationEntry) -> Result<bool, String> {
    let bytes = postcard::to_stdvec(entry).map_err(|error| error.to_string())?;
    let id = hex::encode(&blake3::hash(&bytes).as_bytes()[..16]);
    let key = format!(
        "{}/{REVOKED}/{id}",
        hex::encode(entry.revoked_device_public_key)
    );
    put(doc, &key, bytes)
}

/// Record a removal of `device`, named by where the writer stands.
///
/// # Errors
/// The document refuses the write.
pub(crate) fn remove(doc: &mut AutoCommit, device: &[u8; 32]) -> Result<bool, String> {
    let key = format!("{}/{REMOVED}/{}", hex::encode(device), here(doc, device));
    put(doc, &key, Vec::new())
}

/// Record a readmission of `device` answering every removal of it `doc` holds unanswered: the
/// removals it answers, which its operation signs.
///
/// # Errors
/// The document refuses the write.
pub(crate) fn readmit(doc: &mut AutoCommit, device: &[u8; 32]) -> Result<Vec<String>, String> {
    let marks = of(doc, None, &hex::encode(device));
    let answered: Vec<String> = marks.unanswered().map(|(id, _)| id.clone()).collect();
    let bytes = postcard::to_stdvec(&answered).map_err(|error| error.to_string())?;
    let key = format!("{}/{READMITTED}/{}", hex::encode(device), here(doc, device));
    put(doc, &key, bytes)?;
    Ok(answered)
}

/// A mark's id where `doc`'s writer stands for `device`: the same for two writers on one history,
/// so their marks are one.
fn here(doc: &AutoCommit, device: &[u8; 32]) -> String {
    here_at(&doc.base_heads(), device)
}

/// [`here`] for a writer standing at `heads`: the id a mark its change writes for `device` takes.
fn here_at(heads: &[ChangeHash], device: &[u8; 32]) -> String {
    let mut hasher = blake3::Hasher::new();
    for head in heads {
        hasher.update(&head.0);
    }
    hasher.update(device);
    hex::encode(&hasher.finalize().as_bytes()[..16])
}

fn put(doc: &mut AutoCommit, key: &str, bytes: Vec<u8>) -> Result<bool, String> {
    let error = |error: automerge::AutomergeError| error.to_string();
    // The map is the workspace's from its founding: a second one made beside it would hold the
    // marks written into it apart from the ones written into the first ([`founded_kept`]).
    let Some(map) = map_of(doc) else {
        return Err("the workspace was founded without its device marks".to_owned());
    };
    if doc.get(&map, key).map_err(error)?.is_some() {
        return Ok(false);
    }
    doc.put(&map, key, ScalarValue::Bytes(bytes))
        .map_err(error)?;
    Ok(true)
}

/// The marks map `doc` holds, when it holds one.
fn map_of(doc: &AutoCommit) -> Option<ObjId> {
    match doc.get(ROOT, FIELD_V1).ok().flatten()? {
        (Value::Object(_), map) => Some(map),
        _ => None,
    }
}

/// A mark's key as its device, kind and id.
fn parts(key: &str) -> Option<(&str, &str, &str)> {
    let (device, rest) = key.split_once('/')?;
    let (kind, id) = rest.split_once('/')?;
    Some((device, kind, id))
}

/// Whether `text` is `len` lower-case hex digits, as a mark's key writes a device and an id.
fn hex_of(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The device a mark's key names: whose row it is read into.
pub(crate) fn device_of(key: &str) -> Option<&str> {
    parts(key).map(|(device, _, _)| device)
}

/// Whether `candidate` keeps every mark of `before` where `touched` says the batch wrote them,
/// each with the value it held: no write takes a mark back or rewrites it.
///
/// # Errors
/// A mark of `before` is gone from `candidate`, or reads otherwise there.
pub(crate) fn kept(
    before: &AutoCommit,
    candidate: &AutoCommit,
    touched: &BTreeMap<String, crate::workspace::rows::Wrote>,
) -> Result<(), WorkspaceRefusal> {
    use crate::workspace::rows::Wrote;
    let map = map_of;
    let Some(held) = map(before) else {
        return Ok(());
    };
    let keys: Vec<String> = match touched.get(FIELD_V1) {
        None => return Ok(()),
        Some(Wrote::Entries(entries)) => entries.iter().cloned().collect(),
        Some(Wrote::Whole) => before.keys(&held).collect(),
    };
    let written = map(candidate);
    let value = |doc: &AutoCommit, map: &ObjId, key: &str| {
        doc.get(map, key)
            .ok()
            .flatten()
            .map(|(value, _)| value.to_owned())
    };
    for key in keys {
        let Some(was) = value(before, &held, &key) else {
            continue;
        };
        if written.as_ref().and_then(|map| value(candidate, map, &key)) != Some(was) {
            return Err(WorkspaceRefusal::Membership(
                "a mark the workspace holds against a device stays".to_owned(),
            ));
        }
    }
    Ok(())
}

/// Whether `candidate` holds its marks in the one map `before` holds them in: the map the
/// workspace was founded with, never deleted, made again or replaced, as a base too holds it once.
/// Two maps made at once would each hold the marks written into it, and a copy reading one of
/// them would lose what the other holds.
///
/// # Errors
/// The map is gone, made again or replaced, or `rebased`, a base holds it other than once.
pub(crate) fn founded_kept(
    before: &AutoCommit,
    candidate: &AutoCommit,
    rebased: bool,
) -> Result<(), WorkspaceRefusal> {
    let maps = |doc: &AutoCommit| -> Vec<(bool, ObjId)> {
        doc.get_all(ROOT, FIELD_V1)
            .unwrap_or_default()
            .into_iter()
            .map(|(value, map)| (matches!(value, Value::Object(ObjType::Map)), map))
            .collect()
    };
    let (held, holds) = (maps(before), maps(candidate));
    let kept = if rebased {
        held.is_empty() == holds.is_empty() && holds.iter().all(|(map, _)| *map) && holds.len() <= 1
    } else {
        held == holds
    };
    if kept {
        Ok(())
    } else {
        Err(WorkspaceRefusal::Membership(
            "the workspace's device marks stay in the map it was founded with".to_owned(),
        ))
    }
}

/// What judging a batch's marks asks of the workspace beside them.
pub(crate) struct Judge<'a> {
    /// Whether the signer of `change` may take a device of the person `person` out, as the
    /// change's own past held the workspace.
    pub may_remove: &'a dyn Fn(&automerge::Change, &[u8; 32]) -> bool,
    /// The devices (hex) the batch's own operations readmit, each with the removals that
    /// operation signs as answered.
    pub readmitted: &'a BTreeSet<(String, Vec<String>)>,
    /// Whether each mark is read where the change writing it was made, as in a batch; a base is
    /// one change with no past, and its readmissions are read against the removals it holds.
    pub own_past: bool,
}

/// Whether every mark `candidate` holds that `before` does not, where `touched` says the batch
/// wrote, is one its writer may write:
/// - a revocation is the device's own root's revocation of it, keyed by its own hash;
/// - a removal is empty, and written by a device of the removed device's person or of a person
///   who may remove members;
/// - a readmission goes with the batch's own readmission of the device, and answers every
///   removal of it unanswered where it was written, and nothing else: a removal it had not seen
///   stands.
///
/// Any other kind, a key that does not name a device and an id, or a value that is not bytes is
/// refused.
///
/// # Errors
/// The first mark its writer may not write.
pub(crate) fn judged(
    before: &AutoCommit,
    candidate: &AutoCommit,
    touched: &BTreeMap<String, crate::workspace::rows::Wrote>,
    judge: &Judge<'_>,
) -> Result<(), WorkspaceRefusal> {
    use crate::workspace::rows::Wrote;
    let refusal =
        |why: &str| WorkspaceRefusal::Membership(format!("a mark against a device {why}"));
    let refused = |why: &str| Err(refusal(why));
    let Some(map) = map_of(candidate) else {
        return Ok(());
    };
    let keys: Vec<String> = match touched.get(FIELD_V1) {
        None => return Ok(()),
        Some(Wrote::Entries(entries)) => entries.iter().cloned().collect(),
        Some(Wrote::Whole) => candidate.keys(&map).collect(),
    };
    let held = map_of(before);
    // Each device's certificate, read once for every mark against it: the batch costs its marks.
    let mut certificates: BTreeMap<String, Option<tilo_user_identity::DeviceCert>> =
        BTreeMap::new();
    for key in keys {
        let was = held
            .as_ref()
            .and_then(|held| before.get(held, key.as_str()).ok().flatten())
            .map(|(value, _)| value.to_owned());
        for (value, id) in candidate.get_all(&map, key.as_str()).unwrap_or_default() {
            // A mark `before` holds was judged as it was taken in.
            if was.as_ref() == Some(&value) {
                continue;
            }
            let Some((device, kind, mark)) =
                parts(&key).filter(|(device, _, mark)| hex_of(device, 64) && hex_of(mark, 32))
            else {
                return refused("names a device and an id");
            };
            let Value::Scalar(scalar) = &value else {
                return refused("is bytes");
            };
            let ScalarValue::Bytes(bytes) = scalar.as_ref() else {
                return refused("is bytes");
            };
            let change = candidate
                .hash_for_opid(&id)
                .and_then(|hash| ReadDoc::get_change_by_hash(candidate, &hash));
            let mut key_of = [0; 32];
            hex::decode_to_slice(device, &mut key_of).map_err(|_| refusal("names a device"))?;
            let certificate = certificates
                .entry(device.to_owned())
                .or_insert_with(|| certificate_of(candidate, device))
                .clone();
            // A removal and a readmission are keyed by where their writer stood, so one change
            // writes one of each against a device and no writer picks an id of its own. A base is
            // one change with no past.
            let placed = !judge.own_past
                || change
                    .as_ref()
                    .is_some_and(|change| placed(candidate, change, &key_of, mark));
            match kind {
                REVOKED => {
                    let entry = revocation(bytes);
                    let revokes = entry.zip(certificate).is_some_and(|(entry, certificate)| {
                        tilo_user_identity::revokes(&entry, &certificate)
                    });
                    if !revokes || hex::encode(&blake3::hash(bytes).as_bytes()[..16]) != mark {
                        return refused("is revoked only by its own root, keyed by the revocation");
                    }
                }
                REMOVED => {
                    let may =
                        change
                            .as_ref()
                            .zip(certificate)
                            .is_some_and(|(change, certificate)| {
                                (judge.may_remove)(change, &certificate.user_public_key)
                            });
                    if !bytes.is_empty() || !may {
                        return refused("is removed only by one who may take it out");
                    }
                    if !placed {
                        return refused("is keyed by where its writer stood");
                    }
                }
                READMITTED => {
                    let answered = answered(bytes);
                    let answers = answers(
                        candidate,
                        (change.as_ref(), judge.own_past),
                        (device, &key_of),
                        &answered,
                    );
                    let signed = judge
                        .readmitted
                        .contains(&(device.to_owned(), answered.clone()));
                    if !signed || answered.is_empty() || !answers {
                        return refused(
                            "is readmitted only by a readmission, answering the removals it saw",
                        );
                    }
                    if !placed {
                        return refused("is keyed by where its writer stood");
                    }
                }
                _ => return refused("is a revocation, a removal or a readmission"),
            }
        }
    }
    Ok(())
}

/// Whether a readmission of `device` answers what it answers: with `own_past`, exactly the
/// removals unanswered where `change` was written, by a readmission `change` itself carries; on a
/// base, which holds no past, only removals the base holds.
fn answers(
    candidate: &AutoCommit,
    (change, own_past): (Option<&automerge::Change>, bool),
    (device, key_of): (&str, &[u8; 32]),
    answered: &[String],
) -> bool {
    if own_past {
        // Where the readmission was written: a removal no copy held there is not one it answers.
        // It is the readmission its own change carries, by that change's signer: no other
        // change's readmission vouches for it.
        let past = change.map(|change| change.deps().to_vec());
        let marks = of(candidate, Some(past.as_deref().unwrap_or_default()), device);
        let unanswered: Vec<&String> = marks.unanswered().map(|(id, _)| id).collect();
        answered.iter().eq(unanswered)
            && change.is_some_and(|change| readmits(change, key_of, answered))
    } else {
        // A removal made after the readmission is one the base holds and the readmission's
        // operation does not sign as answered, so it stands.
        let marks = of(candidate, None, device);
        answered.iter().all(|id| marks.removals.contains_key(id))
    }
}

/// The revocation a mark of that kind holds.
fn revocation(bytes: &[u8]) -> Option<RevocationEntry> {
    tilo_failure::ignored!(
        "a revocation mark that does not decode revokes nothing",
        postcard::from_bytes(bytes).ok()
    )
}

/// The removals a readmission mark answers.
fn answered(bytes: &[u8]) -> Vec<String> {
    tilo_failure::ignored!(
        "a readmission that does not decode answers no removal",
        postcard::from_bytes::<Vec<String>>(bytes).ok()
    )
    .unwrap_or_default()
}

/// `device`'s certificate as `doc` lists it, its marks unread: what a mark against it is judged by.
fn certificate_of(doc: &AutoCommit, device: &str) -> Option<tilo_user_identity::DeviceCert> {
    match crate::workspace::winner_at(doc, "peer_identities_v1", device, None)? {
        ScalarValue::Bytes(bytes) => tilo_failure::ignored!(
            "a device row that does not decode lists no certificate a mark is judged by",
            crate::state::DeviceRow::decode(&bytes).ok()
        )
        .map(|row| row.device_cert),
        _ => None,
    }
}

/// Whether `change` carries a readmission of `device` answering `answered`, by its own signer.
fn readmits(change: &automerge::Change, device: &[u8; 32], answered: &[String]) -> bool {
    let signer = crate::workspace::signature::signer_of(change);
    crate::members::op::writes_of(change).is_ok_and(|writes| {
        writes.ops.iter().any(|(op, _)| {
            Some(op.author.device_public_key) == signer
                && matches!(&op.command, crate::members::MembershipOpCommand::Readmit {
                    device: readmitted, answered: listed, ..
                } if readmitted == device && listed.as_slice() == answered)
        })
    })
}

/// Whether `mark` is the id [`here`] gave `device` where `change`'s writer stood: its heads, which
/// the change depends on, and beside them its writer's own last change when that was not one.
fn placed(doc: &AutoCommit, change: &automerge::Change, device: &[u8; 32], mark: &str) -> bool {
    let deps = change.deps();
    let own = deps.iter().position(|dep| {
        ReadDoc::get_change_by_hash(doc, dep).is_some_and(|dep| {
            dep.actor_id() == change.actor_id() && Some(dep.seq()) == change.seq().checked_sub(1)
        })
    });
    let mut heads = deps.to_vec();
    if let Some(own) = own {
        heads.remove(own);
    }
    here_at(deps, device) == mark || here_at(&heads, device) == mark
}
