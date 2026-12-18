//! The writes a record in the clear took in from other devices that no checkpoint of it covers
//! yet.
//!
//! A checkpoint of a record in the clear is the record as the device that makes it holds it, and
//! a device that receives the checkpoint from one of the owner's devices takes it as that write,
//! never decided again write by write: the writes it carries no longer have the envelopes that
//! named the governance each was written under. So a device keeps each write it takes in from
//! another device, as its author signed it, until a checkpoint covers it. When a change of the
//! governance cuts someone's standing ([`crate::standing`]), the device decides each such write of
//! theirs again, with the decision a receiver makes of the write
//! ([`StatePeer::authorize_document_as`]). A write that decision refuses leaves the record, with
//! every change built on it, as it would never have reached a device that took the cut first; a
//! checkpoint made after that carries none of it, and its coverage names none of it.
//!
//! What is kept here is not stored: a device that starts again keeps the writes it takes in from
//! then on.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use automerge::ChangeHash;
use collab_types::{Ed25519PublicKey, SignedOp};

use super::authority::{Authorized, Carried, Reading};
use super::{Route, StatePeer};

/// A write a record took in the clear from another device, and the changes it brought there.
pub(super) struct Uncovered {
    pub(super) write: SignedOp,
    pub(super) brought: Vec<ChangeHash>,
}

/// A record's uncovered writes, by author and number.
pub(super) type UncoveredWrites = crate::ordered::Ordered<([u8; 32], u64), Arc<Uncovered>>;

/// What deciding a record's uncovered writes again did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DecidedAgain {
    /// The writes decided again: those of whom the governance cut.
    pub(crate) decided: usize,
    /// The writes that left their records: the refused ones, and every one built on them.
    pub(crate) taken_out: usize,
}

/// `doc` without the changes `gone` names and every change built on them, which `gone` then
/// names too: `None` when `doc` holds none of them.
///
/// # Errors
/// The changes left no longer apply.
pub(super) fn without(
    doc: &automerge::AutoCommit,
    gone: &mut BTreeSet<ChangeHash>,
) -> Result<Option<automerge::AutoCommit>, String> {
    if !gone
        .iter()
        .any(|hash| automerge::ReadDoc::has_change(doc, hash))
    {
        return Ok(None);
    }
    let mut doc = doc.clone();
    let mut kept = Vec::new();
    for change in doc.get_changes(&[]) {
        if gone.contains(&change.hash()) || change.deps().iter().any(|dep| gone.contains(dep)) {
            gone.insert(change.hash());
        } else {
            kept.push(change);
        }
    }
    let mut rebuilt = automerge::AutoCommit::new();
    tilo_automerge::ApplyIncoming::apply_incoming(&mut rebuilt, kept)
        .map_err(|error| error.to_string())?;
    Ok(Some(rebuilt))
}

/// The changes `mutation`, a write in the clear, brings to `doc`: those it carries that `doc`
/// does not hold yet.
///
/// # Errors
/// The mutation carries no changes that read.
pub(super) fn brought(
    doc: &automerge::AutoCommit,
    mutation: &collab_types::DocumentMutation,
) -> Result<Vec<ChangeHash>, String> {
    let carried = match mutation {
        collab_types::DocumentMutation::Incremental(bytes) => {
            collab_admission::parse_changes(bytes).map_err(|error| error.to_string())?
        }
        collab_types::DocumentMutation::Snapshot(bytes) => automerge::AutoCommit::load(bytes)
            .map_err(|error| error.to_string())?
            .get_changes(&[]),
    };
    Ok(carried
        .iter()
        .map(automerge::Change::hash)
        .filter(|hash| !automerge::ReadDoc::has_change(doc, hash))
        .collect())
}

impl StatePeer {
    /// The cuts the governance holds, before a change of it is taken in, when a record here holds
    /// writes no checkpoint covers: what [`Self::decide_uncovered_again`] tells the cuts the change
    /// wrote by. `None` when no record holds any.
    ///
    /// # Errors
    /// The cuts do not read.
    pub(crate) fn cuts_before(&self) -> Result<Option<BTreeSet<String>>, String> {
        if self
            .core
            .documents
            .values()
            .all(|document| document.uncovered.len() == 0)
        {
            return Ok(None);
        }
        self.core
            .workspace_doc
            .as_deref()
            .map(crate::standing::written)
            .transpose()
            .map(|written| Some(written.unwrap_or_default()))
    }

    /// Decide again, now the governance holds cuts `before` did not, every write a record took
    /// in from someone they cut that no checkpoint covers, and take each it refuses out of its
    /// record ([`self`]).
    ///
    /// # Errors
    /// The cuts do not read, or a record left without a refused write does not apply.
    pub(crate) fn decide_uncovered_again(
        &mut self,
        before: Option<BTreeSet<String>>,
    ) -> Result<DecidedAgain, String> {
        let mut outcome = DecidedAgain::default();
        let (Some(before), Some(doc)) = (before, self.core.workspace_doc.as_deref()) else {
            return Ok(outcome);
        };
        let written = crate::standing::written(doc)?;
        let cut = crate::standing::subjects(written.difference(&before));
        if cut.is_empty() {
            return Ok(outcome);
        }
        let routes: Vec<Route> = self
            .core
            .documents
            .iter()
            .filter(|(_, document)| document.uncovered.len() > 0)
            .map(|(route, _)| route.clone())
            .collect();
        for route in routes {
            let Some(document) = self.core.documents.get(&route) else {
                continue;
            };
            let mut refused = BTreeSet::new();
            for (key, held) in document.uncovered.iter() {
                let (author, _) = key;
                let person = self
                    .core
                    .certificates
                    .get(author)
                    .map(|cert| cert.user_public_key);
                if !cut.contains(author) && person.is_none_or(|person| !cut.contains(&person)) {
                    continue;
                }
                outcome.decided = outcome.decided.saturating_add(1);
                // Decided as a receiver decides the write handed on from what a device kept: by
                // the governance it names and every cut since that does not keep it. Its surface
                // was decided when it was taken in.
                let decided = self.authorize_document_as(
                    author,
                    &route.app,
                    &route.record,
                    &held.write,
                    (&held.write, None),
                    held.write.timestamp,
                    Reading {
                        retained: true,
                        applied: true,
                        in_log: false,
                        base: None,
                        carried: Carried::AsItsOp,
                    },
                );
                if !matches!(decided, Ok(Authorized::Admit { .. })) {
                    refused.insert(*key);
                }
            }
            if !refused.is_empty() {
                let taken_out = self.take_out(&route, &refused)?;
                outcome.taken_out = outcome.taken_out.saturating_add(taken_out);
            }
        }
        Ok(outcome)
    }

    /// Take the uncovered writes `refused` of `route` out of its record, with every change built
    /// on them and every uncovered write those changes were: the record holds what it would
    /// without them, its writers' numbers fall back below the first of theirs that left, and no
    /// evidence of them stays, so one sent again is decided again. How many writes left.
    fn take_out(
        &mut self,
        route: &Route,
        refused: &BTreeSet<([u8; 32], u64)>,
    ) -> Result<usize, String> {
        let Some(document) = self.core.documents.get(route) else {
            return Ok(0);
        };
        let mut gone: BTreeSet<ChangeHash> = refused
            .iter()
            .filter_map(|key| document.uncovered.get(key))
            .flat_map(|held| held.brought.iter().copied())
            .collect();
        let rebuilt = without(&document.doc, &mut gone)?;
        let left: Vec<([u8; 32], u64)> = document
            .uncovered
            .iter()
            .filter(|(key, held)| {
                refused.contains(key) || held.brought.iter().any(|change| gone.contains(change))
            })
            .map(|(key, _)| *key)
            .collect();
        let mut first_left: BTreeMap<[u8; 32], u64> = BTreeMap::new();
        for (author, seq) in &left {
            let first = first_left.entry(*author).or_insert(*seq);
            *first = (*first).min(*seq);
            self.core
                .exact_admissions
                .withdraw(&crate::admission::AdmissionKey {
                    workspace: self.core.workspace.clone(),
                    app: route.app.clone(),
                    record: route.record.clone(),
                    author: *author,
                    sequence: *seq,
                })
                .map_err(|error| error.to_string())?;
        }
        let Some(document) = self.core.documents.get_mut(route) else {
            return Ok(0);
        };
        if let Some(rebuilt) = rebuilt {
            document.doc = rebuilt.into();
        }
        for key in &left {
            document.uncovered.remove(key);
        }
        for (author, first) in first_left {
            // Back below the first write of theirs that left, and named no more when none is
            // left below it: a checkpoint's coverage names their writes up to it.
            let floor = first.saturating_sub(1);
            let key = Ed25519PublicKey::from_bytes(author);
            if document
                .channel
                .last_seq_per_author
                .get(&key)
                .is_some_and(|last| *last >= first)
            {
                if floor == 0 {
                    document.channel.last_seq_per_author.remove(&key);
                } else {
                    document.channel.last_seq_per_author.insert(key, floor);
                }
            }
            let named = hex::encode(author);
            if document
                .covered
                .get(&named)
                .is_some_and(|covered| *covered >= first)
            {
                if floor == 0 {
                    document.covered.remove(&named);
                } else {
                    document.covered.insert(named, floor);
                }
            }
        }
        tracing::info!(
            route = ?route,
            left = left.len(),
            "writes a cut refuses left the record before a checkpoint carried them"
        );
        Ok(left.len())
    }
}
