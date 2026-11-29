//! The durable record of a replica, and restoring one from it.

use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use super::{
    AcceptedCheckpoint, CachedDocument, DecodedCheckpoint, DeviceCert, Document, Ed25519PublicKey,
    ExactAdmissions, InboundState, PeerCore, RevocationList, Route, Shared, StatePeer, SystemTime,
    backend, check_coverage_snapshot, err, held, now_ns, process_default,
};
use super::{DurableDocument, SealedHistory};
use crate::NeighbourMsg;

#[cfg(test)]
use automerge::transaction::Transactable as _;

/// The durable layout this build writes and reads. A change to what is
/// stored bumps this: a build refuses state of another version by name
/// rather than reading it as this one's, except the versions from 10 on,
/// which it brings up ([`brought_up`]).
pub const DURABLE_VERSION: u32 = 26;

/// The version before [`DURABLE_VERSION`]: this build's layout under another number, a piece's
/// bytes written as one byte string rather than a sequence, which changes no byte a state holds,
/// so a state of version 25 reads as this one's once relabelled ([`brought_up`]).
pub(super) const PREVIOUS: u32 = 25;

/// The oldest version before [`PREVIOUS`] that reads as this build's layout once its version is
/// relabelled and its exact admission index put in runs: version 24 differs from version 25 only
/// in how its exact admission index keeps its settled entries (one map where this build keeps
/// runs); version 23 differs from version 24
/// only in a message a waiting write may be; version 22 differs only in the reason an app may name that it runs not yet;
/// version 21 stores the same bytes; version 20 differs only in the message a waiting write may be, which this build
/// appends; version 19 stores the same bytes, naming the types its claims hold by the crates
/// they live in now; versions 18 and 17 add only content messages a build before them never
/// wrote, version 15 only a certificate marker, and version 14 only the mark a removed device's
/// governance row carries ([`brought_up`]).
pub(super) const RELABELLED: u32 = 14;

/// The version whose exact admission index first kept its settled entries in runs: a state of a
/// version before it comes up with the one map they were in as this build's one run
/// ([`exact_index_in_runs`]).
pub(super) const RUNS: u32 = 25;

/// `bytes`, a durable state, in this build's layout: versions 25 ([`PREVIOUS`]) to 14
/// ([`RELABELLED`]) relabelled, the exact admission index of a version before 25 made its one
/// run, any other as it is, for [`Durable::read`] to read or refuse.
///
/// Version 25 is this build's layout under another number: a piece's bytes are written as one
/// byte string rather than a sequence, which changes no byte a state holds. Version 24 differs
/// from version 25 only in its exact admission index, which keeps its settled
/// entries in one map ([`exact_index_in_runs`]). Version 23 differs from version 24 only in
/// what a write waiting to be sent may be: this build
/// appends the word that many pushed contents are kept
/// ([`NeighbourMsg::DocumentContentKeptMany`]), which version 23's builds refuse, and a message
/// version 23 wrote reads the same here. Version 22 is this build's layout under another number: an app may name the reason it runs
/// not yet ([`crate::workspace_membership::AppRelease::pending`]), which a version 22 build
/// refuses, and a state version 22 wrote reads the same here. Version 21 is this build's layout
/// under another number: a reader set that stays on its device names its documents apart, and
/// none of them is stored. Version 20 differs from this one only in what a write waiting to be sent may be: this build
/// appends the apps a workspace runs ([`NeighbourMsg::WorkspaceApps`]), which version 20's builds
/// refuse, and a message version 20 wrote reads the same here. Version 19 is this build's layout
/// under another number: the types its claims name moved below
/// the policy, which changes no byte a state holds. Version 18 differs from this one only in what
/// a certificate it keeps may name: this build's
/// may be an agent's grant naming its agent by its id, under a binary marker version 18's builds
/// refuse, and a certificate version 18 wrote reads the same here. Version 17 differs from
/// version 18 only in what a write waiting to be sent may be: version 18 appends the word that
/// pushed content is kept and that a member lets go of it, and a message version 17 wrote reads
/// the same. Version 16 differs from version 17 the same way, by the messages content is asked
/// for and answered with many at a time. Version 15 differs
/// from version 16 only in what a certificate it keeps may name: this build's may name a placed
/// device's records or a placement grant, under binary markers version 15's builds refuse, and a
/// certificate version 15 wrote reads the same here. Version 14 differs from version 15 only in
/// what a governance row may say of a device the workspace removed: version 15 marks the row,
/// and there is no other byte of itself to change. Versions 13 and 12 come up through
/// [`super::durable_before_call`], their writes kept, and versions 11 and 10 come up as version
/// 12 through [`super::durable_before_own_removal`] first.
pub(super) fn brought_up(bytes: &[u8]) -> Result<std::borrow::Cow<'_, [u8]>, String> {
    let (version, rest) = postcard::take_from_bytes::<u32>(bytes).map_err(err)?;
    if (RELABELLED..=PREVIOUS).contains(&version) {
        // This build's layout with its version relabelled: the messages, a
        // placed device's certificate and the mark a removed device's row
        // carries need no other change to read, and the bytes a version since
        // 14 wrote read as this build's. A version before 25 kept its exact
        // admission index's settled entries in one map, which comes up as this
        // build's one run; a version since then keeps them in runs already.
        let mut kept = postcard::to_allocvec(&DURABLE_VERSION).map_err(err)?;
        kept.extend_from_slice(rest);
        if version < RUNS {
            return exact_index_in_runs(kept).map(Into::into);
        }
        return Ok(kept.into());
    }
    if super::durable_before_own_removal::BEFORE_OWN_REMOVAL.contains(&version) {
        // Layouts 10 and 11, the released build's: written as layout 12 without the member's own
        // records, then brought up as it is.
        return super::durable_before_own_removal::brought_up(bytes, DURABLE_VERSION)
            .map(Into::into)
            .map_err(|error| {
                format!(
                    "this state is of durable layout {version} and does not read as it: {error}"
                )
            });
    }
    if super::durable_before_call::BEFORE_CALL.contains(&version) {
        // Layouts 12 and 13: their writes' claims name no call, and come up as this build's
        // ops with the signatures their authors made.
        return super::durable_before_call::brought_up(bytes, DURABLE_VERSION)
            .map(Into::into)
            .map_err(|error| {
                format!(
                    "this state is of durable layout {version} and does not read as it: {error}"
                )
            });
    }
    Ok(bytes.into())
}

/// `bytes`, a durable state of this build's layout but for its exact admission index, kept as
/// layouts before 25 kept it: its settled entries in one map. The same state with the index in
/// runs, its one map the one run. Bytes that do not read as a durable state are left as they
/// are, for [`Durable::read`] to refuse in its words.
fn exact_index_in_runs(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let Ok((durable, _)) = postcard::take_from_bytes::<Durable<'_>>(&bytes) else {
        return Ok(bytes);
    };
    let Some(exact) = durable.exact else {
        return Ok(bytes);
    };
    let std::borrow::Cow::Owned(runs) = crate::admission::index_of_one_settled_map(exact) else {
        return Ok(bytes);
    };
    // The index is the last field before the sealed writes, as its length and its bytes: put
    // the new ones in their place and leave every other byte as it was.
    let at = (exact.as_ptr() as usize).saturating_sub(bytes.as_ptr() as usize);
    let length = postcard::to_allocvec(&exact.len()).map_err(err)?;
    let end = at.saturating_add(exact.len());
    let (Some(before), Some(after)) = (
        at.checked_sub(length.len())
            .and_then(|start| bytes.get(..start)),
        bytes.get(end..),
    ) else {
        return Err("the exact admission index is not where its state holds it".into());
    };
    let mut kept = Vec::with_capacity(bytes.len().saturating_add(2));
    kept.extend_from_slice(before);
    kept.extend_from_slice(&postcard::to_allocvec(&runs.len()).map_err(err)?);
    kept.extend_from_slice(&runs);
    kept.extend_from_slice(after);
    Ok(kept)
}

/// A replica's durable state. `exact` is the exact admission index, present
/// once the replica selects exact admissions; `sealed` holds each encrypted
/// record's sealed writes, empty when no record has any.
#[derive(Serialize, Deserialize)]
pub struct Durable<'a> {
    pub(super) version: u32,
    pub(super) workspace: String,
    pub(super) owner: [u8; 32],
    pub(super) workspace_bytes: Option<Vec<u8>>,
    pub(super) documents: Vec<DurableDocument>,
    pub(super) receipts: BTreeMap<String, Vec<u8>>,
    pub(super) certificates: Vec<DeviceCert>,
    pub(super) revocations: Vec<tilo_user_identity::RevocationEntry>,
    pub(super) pending: VecDeque<([u8; 32], NeighbourMsg, bool)>,
    pub(super) pending_bytes: usize,
    #[serde(borrow)]
    pub(super) exact: Option<&'a [u8]>,
    pub(super) sealed: SealedHistory,
}

impl<'a> Durable<'a> {
    /// The durable state `bytes` hold, of `workspace`.
    pub(super) fn read(bytes: &'a [u8], workspace: &str) -> Result<Self, String> {
        let (version, _) = postcard::take_from_bytes::<u32>(bytes).map_err(err)?;
        if version != DURABLE_VERSION {
            return Err(if version < DURABLE_VERSION {
                format!(
                    "this state is from an older format (version {version}, and this build \
                     reads version {DURABLE_VERSION}): move the state directory aside, or start \
                     with an empty one"
                )
            } else {
                format!(
                    "this state is from a newer format (version {version}, and this build \
                     reads version {DURABLE_VERSION}): run a newer build, or move the state \
                     directory aside and start with an empty one"
                )
            });
        }
        // Bytes of this version that do not decode are of another layout that
        // called itself this version: said plainly, never as a decode's words
        // alone.
        let (durable, tail): (Self, _) = postcard::take_from_bytes(bytes).map_err(|error| {
            format!(
                "this state cannot be read by this build (it may be from another format): \
                 {error}. Move the state directory aside, or start with an empty one"
            )
        })?;
        if !tail.is_empty() {
            return Err("trailing bytes after durable state".into());
        }
        if let Some(named) = durable.migration_as_history() {
            return Err(format!(
                "this state cannot be read by this build: it holds {named}, whose claim names a \
                 storage migration as a history move, bytes of a layout before the step wrote \
                 its fields whole. Move the state directory aside, or start with an empty one"
            ));
        }
        if !durable.sealed.is_empty() && durable.exact.is_none() {
            return Err("sealed record history requires exact admissions".into());
        }
        if durable.workspace != workspace {
            return Err("durable admission namespace mismatch".into());
        }
        Ok(durable)
    }

    /// The first write this state holds whose claim names the record's storage migration as a
    /// history move ([`collab_types::claim::ClaimedAction::names_migration_as_history`]), named
    /// with its record, author and sequence number: bytes of a layout before the step's fields
    /// were written whole, which no build wrote and this one refuses by the record they name.
    fn migration_as_history(&self) -> Option<String> {
        for (_, message, _) in &self.pending {
            if let NeighbourMsg::AppDocument {
                app_id,
                document_id,
                envelope,
                ..
            } = message
                && envelope.migration_claimed_as_history().is_some()
            {
                return Some(format!(
                    "{app_id}/{document_id}, a waiting write by {} at {}",
                    hex::encode(envelope.author.as_bytes()),
                    envelope.seq
                ));
            }
        }
        for (route, ops) in &self.sealed {
            for op in ops {
                if op.migration_claimed_as_history().is_some() {
                    return Some(format!(
                        "{}/{}, a sealed write by {} at {}",
                        route.app,
                        route.record,
                        hex::encode(op.author.as_bytes()),
                        op.seq
                    ));
                }
            }
        }
        None
    }
}

/// A stretch of the durable encoding ([`StatePeer::durable_parts`]).
#[derive(Clone)]
pub(super) enum Piece {
    /// A part with bytes of its own.
    Part(std::sync::Arc<[u8]>),
    /// A document's changes since its base, in runs: one stretch, as a restored document holds
    /// them in one run.
    Since(Vec<std::sync::Arc<[u8]>>),
    /// The length and digest of a stretch whose bytes are not kept: what a session that stores
    /// nothing makes of its records' parts to hash them.
    Digested(u64, [u8; 32]),
}

/// Whether [`StatePeer::around_documents`] keeps the encoding's parts or only their digests.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Digests {
    /// Keep the parts: a store writes them.
    Kept,
    /// Keep only lengths and digests: nothing here is stored, so a session pays for a hash, not
    /// for a second copy of every record beside the replica it holds.
    Taken,
}

/// Each document of `documents` decoded, in their order: a few at a time, as a start with
/// many documents spends its time here and one decoded at a time made it wait for every part
/// in turn.
fn decode_documents(documents: &[DurableDocument]) -> Vec<Result<CachedDocument, String>> {
    /// Documents decoded at once: enough to keep the cores and the disks busy without
    /// holding a workspace's worth of decoders.
    #[cfg(not(target_arch = "wasm32"))]
    const AT_ONCE: usize = 4;
    // A wasm build has no threads to decode on: it decodes in this one.
    #[cfg(target_arch = "wasm32")]
    let workers = 1;
    #[cfg(not(target_arch = "wasm32"))]
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, AT_ONCE)
        .min(documents.len().max(1));
    if workers == 1 {
        return documents.iter().map(decode_document).collect();
    }
    #[cfg(target_arch = "wasm32")]
    {
        documents.iter().map(decode_document).collect()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let ready: std::sync::Mutex<Vec<Option<Result<CachedDocument, String>>>> =
            std::sync::Mutex::new(documents.iter().map(|_| None).collect());
        // The helpers decode for this thread's caller: a workspace restoring many documents
        // takes its turn at the shared workers as one caller, not as one per helper.
        let caller = tilo_automerge_isolate::Caller::current();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    caller.enter(|| {
                        loop {
                            let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(document) = documents.get(at) else {
                                break;
                            };
                            let decoded = decode_document(document);
                            let mut ready = ready
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if let Some(held) = ready.get_mut(at) {
                                *held = Some(decoded);
                            }
                        }
                    });
                });
            }
        });
        let ready = ready
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ready
            .into_iter()
            .map(|held| held.unwrap_or_else(|| Err("a document was not decoded".to_owned())))
            .collect()
    }
}

fn decode_document(document: &DurableDocument) -> Result<CachedDocument, String> {
    loaded(
        &document.bytes,
        &format!("{}/{}", document.route.app, document.route.record),
    )
}

/// `bytes`, a document as durable state kept it, loaded. One an earlier layout kept with a
/// waiting change that no longer applies beside its history loads without that change
/// ([`crate::cached_document::load_without_superseded_waiting`]), and says what it left out:
/// what it applied is all there, and it is written in this build's layout when next kept.
fn loaded(bytes: &[u8], what: &str) -> Result<CachedDocument, String> {
    let error = match tilo_automerge_isolate::load(bytes) {
        Ok(doc) => return Ok(CachedDocument::from(doc)),
        Err(error) => error.to_string(),
    };
    let (mut doc, left_out) = crate::cached_document::load_without_superseded_waiting(bytes)
        .map_err(|recovering| {
            format!("{error} (and without its superseded waiting changes: {recovering})")
        })?;
    for change in &left_out {
        tracing::warn!(
            document = what,
            actor = %change.actor_id(),
            seq = change.seq(),
            hash = %change.hash(),
            %error,
            "a stored document kept a waiting change of a history its own replaced; it opens without it"
        );
    }
    // Loaded again in isolation, as every stored document is.
    tilo_automerge_isolate::load(&doc.save())
        .map(CachedDocument::from)
        .map_err(err)
}

impl StatePeer {
    /// A coverage assertion alone is insufficient: bind it to the accepted exact checkpoint.
    pub fn durable_coverage(
        &self,
        app: &str,
        record: &str,
    ) -> Result<Option<crate::durability::DurableReceipt>, String> {
        Ok(self
            .durable_receipt_checkpoint(app, record)?
            .map(|(receipt, _)| receipt))
    }
    pub(super) fn durable_receipt_checkpoint(
        &self,
        app: &str,
        record: &str,
    ) -> Result<
        Option<(
            crate::durability::DurableReceipt,
            std::sync::Arc<DecodedCheckpoint>,
        )>,
        String,
    > {
        let Some(workspace) = self.core.workspace_doc.as_deref() else {
            return Ok(None);
        };
        let Some(receipt) = self.durable_receipt(app, record)? else {
            return Ok(None);
        };
        let coverage = &receipt.coverage;
        let Some(document) = self.core.documents.get(&Route {
            app: app.into(),
            record: record.into(),
        }) else {
            return Ok(None);
        };
        if document.encryption_required {
            return Ok(None);
        }
        let Some(snapshot) = document.covered_snapshot.as_ref() else {
            return Ok(None);
        };
        if crate::coverage::route_entry(workspace, &crate::coverage::route_key(app, record))?
            .as_ref()
            != Some(coverage)
        {
            return Ok(None);
        }
        let accepted = snapshot.decoded()?;
        if accepted.heads != coverage.heads
            || accepted.payload_hash != coverage.payload_hash
            || coverage
                .watermarks
                .iter()
                .any(|(author, seq)| document.covered.get(author).copied().unwrap_or(0) < *seq)
        {
            return Ok(None);
        }
        Ok(Some((receipt, accepted)))
    }
    /// The workspace's durable receipt for a route, as governance holds it:
    /// written by any key holder or store whose device this replica knows.
    pub(super) fn durable_receipt(
        &self,
        app: &str,
        record: &str,
    ) -> Result<Option<crate::durability::DurableReceipt>, String> {
        let Some(workspace) = self.core.workspace_doc.as_deref() else {
            return Ok(None);
        };
        let Some(receipt) =
            crate::durability::entries(workspace)?.remove(&crate::coverage::route_key(app, record))
        else {
            return Ok(None);
        };
        let coverage = &receipt.coverage;
        if coverage.workspace != self.core.workspace
            || coverage.app != app
            || coverage.record != record
            || !self.known_device(&coverage.author)
        {
            return Err("durable receipt authority/route mismatch".into());
        }
        Ok(Some(receipt))
    }
    /// Validate the receipt and current-head coverage against one decoded checkpoint.
    /// All authority, route, payload and watermark checks remain fresh per query.
    #[cfg(test)]
    pub fn durable_coverage_with_current(
        &self,
        app: &str,
        record: &str,
    ) -> Result<Option<(crate::durability::DurableReceipt, bool)>, String> {
        let Some((receipt, accepted)) = self.durable_receipt_checkpoint(app, record)? else {
            return Ok(None);
        };
        let document = self
            .core
            .documents
            .get(&Route {
                app: app.into(),
                record: record.into(),
            })
            .ok_or("missing record")?;
        let current = document
            .doc
            .base_heads()
            .iter()
            .all(|head| accepted.doc.has_change(head));
        Ok(Some((receipt, current)))
    }
    /// Whether the durable receipt for the record covers its current heads.
    #[cfg(test)]
    pub fn durable_covers_current(&self, app: &str, record: &str) -> Result<bool, String> {
        Ok(self
            .durable_coverage_with_current(app, record)?
            .is_some_and(|(_, current)| current))
    }
    /// A digest of [`Self::durable`]: of the length and digest of each of its stretches
    /// ([`Piece`]) in order, with its documents folded into a Merkle tree in their place
    /// ([`super::documents`]). A document's leaf digests its stretches, and those of its sealed
    /// history; only its lengths and digests are kept, per state of the document, because a
    /// session that stores nothing would otherwise hold a second copy of every document beside
    /// the replica it holds. A commit takes this digest for its receipt, and pays for the documents
    /// it changed: the tree takes again only their leaves.
    pub fn durable_hash(&self) -> Result<[u8; 32], String> {
        let (before, after) = self.around_documents(Digests::Taken)?;
        let root = self.core.documents.root(Self::leaf)?;
        fold_durable_hash(&before, root, &after)
    }

    /// The leaf of `route`'s document `entry` in the documents' tree: the lengths and digests of
    /// its part of the durable encoding and of its sealed history, made once per state of it.
    fn leaf(route: &Route, entry: &backend::StoredDocument) -> Result<[u8; 32], String> {
        let document = entry.digests(|| digest_document(route, entry))?;
        let sealed = entry.sealed_entry_digests(route)?;
        Ok(leaf_of(document, &sealed))
    }

    /// [`Self::durable_hash`] over the parts themselves, as a store would write them: the same
    /// digests, taken from the bytes, and every document's leaf taken again. What the digest path
    /// must answer.
    #[cfg(test)]
    pub(crate) fn durable_hash_of_kept_parts(&self) -> Result<[u8; 32], String> {
        fn stretch(piece: &Piece) -> super::StretchDigest {
            match piece {
                Piece::Part(part) => length_and_digest(part),
                Piece::Since(runs) => {
                    let mut digest = blake3::Hasher::new();
                    for run in runs {
                        digest.update(run);
                    }
                    (
                        u64::try_from(runs.iter().map(|run| run.len()).sum::<usize>())
                            .unwrap_or(u64::MAX),
                        *digest.finalize().as_bytes(),
                    )
                }
                Piece::Digested(len, digest) => (*len, *digest),
            }
        }
        let (before, after) = self.around_documents(Digests::Kept)?;
        let mut leaves = Vec::with_capacity(self.core.documents.len());
        for (route, entry) in &self.core.documents {
            let encoded = entry.encoded(route, || encode_document(route, entry))?;
            let document: Vec<_> = encoded.document.iter().map(stretch).collect();
            let sealed: Vec<_> = encoded
                .sealed
                .iter()
                .flatten()
                .map(|part| length_and_digest(part))
                .collect();
            leaves.push((route.clone(), leaf_of(&document, &sealed)));
        }
        let root = super::documents::root_of(leaves)?;
        let digested = |pieces: &[Piece]| -> Vec<Piece> {
            pieces
                .iter()
                .map(|piece| {
                    let (len, digest) = stretch(piece);
                    Piece::Digested(len, digest)
                })
                .collect()
        };
        fold_durable_hash(&digested(&before), root, &digested(&after))
    }

    /// The bytes of durable parts kept beside the replica: zero while nothing stores them.
    #[cfg(test)]
    pub(crate) fn kept_encoded_bytes(&self) -> usize {
        self.core
            .documents
            .values()
            .map(backend::StoredDocument::encoded_bytes)
            .sum()
    }

    /// Encode this peer's durable state.
    pub fn durable(&self) -> Result<Vec<u8>, String> {
        Ok(self.durable_layout()?.to_vec())
    }
    /// Append the workspace's document to `head`, the durable encoding's head,
    /// as postcard writes an `Option<&[u8]>`: its stored base a part of its
    /// own, the same allocation while the base lasts, then the runs of
    /// changes since it, each a part too ([`CachedDocument::stored`]).
    /// Answers the head to go on with.
    fn put_workspace_document(
        &self,
        mut head: Vec<u8>,
        parts: &mut Vec<Piece>,
        digests: Digests,
    ) -> Result<Vec<u8>, String> {
        fn put<T: Serialize + ?Sized>(value: &T, out: Vec<u8>) -> Result<Vec<u8>, String> {
            postcard::to_extend(value, out).map_err(err)
        }
        let Some(document) = self.core.workspace_doc.as_ref() else {
            return put(&0u8, head);
        };
        let layout = document.stored_layout();
        let since_len = layout.since_len;
        head = put(&1u8, head)?;
        head = put(&layout.base_len.saturating_add(since_len), head)?;
        match digests {
            Digests::Kept => {
                let (base, since, _) = document.stored();
                parts.push(Piece::Part(head.into()));
                parts.push(Piece::Part(base));
                parts.push(Piece::Since(since));
            }
            Digests::Taken => {
                parts.push(digested(&head));
                parts.push(Piece::Digested(layout.base_len as u64, layout.base_digest));
                parts.push(Piece::Digested(since_len as u64, layout.since_digest));
            }
        }
        Ok(Vec::new())
    }

    /// [`Self::durable`] in parts, in order: concatenated, they are its
    /// bytes, and [`Self::restore`] takes them so.
    pub fn durable_parts(&self) -> Result<Vec<std::sync::Arc<[u8]>>, String> {
        Ok(self.durable_layout()?.parts().cloned().collect())
    }

    /// [`Self::durable_parts`] as they lie: what a store that keeps them apart tells what changed
    /// by since it kept an earlier state's ([`DurableLayout::since`]).
    ///
    /// # Errors
    /// As [`Self::durable_parts`].
    pub fn durable_stretches(&self) -> Result<DurableLayout, String> {
        self.durable_layout().map(|parts| DurableLayout {
            parts,
            counts: std::sync::Arc::default(),
        })
    }

    /// [`Self::durable`] as its stretches before the documents, each
    /// document's, and those after them.
    ///
    /// A workspace's history is most of its state and hardly changes per
    /// write, yet re-encoding all of it made every change cost the whole
    /// history. So each document's part is encoded once per state of the
    /// document, made again only for the documents changed since it was last
    /// made, and the exact admission index's settled entries once per
    /// settling: a part nothing changed since an earlier call is the same
    /// allocation as then, the documents' parts are a map whose copies share
    /// what neither changed, and whoever stores the parts apart rewrites only
    /// what changed.
    pub(crate) fn durable_layout(&self) -> Result<DurableParts, String> {
        let (before, after) = self.around_documents(Digests::Kept)?;
        let documents = self.core.documents.parts(|route, entry| {
            let encoded = entry.encoded(route, || encode_document(route, entry))?;
            Ok(DocumentParts {
                document: flatten(&encoded.document),
                sealed: encoded
                    .sealed
                    .as_ref()
                    .map(|sealed| sealed.as_slice().into()),
            })
        })?;
        Ok(DurableParts {
            head: flatten(&before),
            documents,
            tail: flatten(&after),
        })
    }

    /// The stretches of [`Self::durable_parts`] before its documents, and those after them up to
    /// their sealed histories.
    fn around_documents(&self, digests: Digests) -> Result<(Vec<Piece>, Vec<Piece>), String> {
        fn put<T: Serialize + ?Sized>(value: &T, out: Vec<u8>) -> Result<Vec<u8>, String> {
            postcard::to_extend(value, out).map_err(err)
        }
        let sealed = self.core.documents.sealed_count();
        if sealed > 0 && !self.core.exact_selected {
            return Err("sealed record history requires exact admissions".into());
        }
        // The fields of `Durable`, in order.
        let mut parts: Vec<Piece> = Vec::new();
        let mut head = put(
            &(DURABLE_VERSION, &self.core.workspace, &self.core.owner),
            Vec::new(),
        )?;
        head = self.put_workspace_document(head, &mut parts, digests)?;
        head = put(&self.core.documents.len(), head)?;
        parts.push(match digests {
            Digests::Kept => Piece::Part(head.into()),
            Digests::Taken => digested(&head),
        });
        let mut after = Vec::new();
        let mut revocations = self.core.revocations.iter().collect::<Vec<_>>();
        revocations.sort_by_key(|entry| entry.revoked_device_public_key);
        let certificates = self
            .core
            .certificates
            .values()
            .map(AsRef::as_ref)
            .collect::<Vec<&DeviceCert>>();
        let mut tail = put(
            &(
                &*self.core.receipts,
                certificates,
                revocations,
                &self.core.pending,
                self.core.pending_bytes,
            ),
            Vec::new(),
        )?;
        tail = self.exact_into(tail, digests, &mut after)?;
        tail = put(&sealed, tail)?;
        after.push(match digests {
            Digests::Kept => Piece::Part(tail.into()),
            Digests::Taken => digested(&tail),
        });
        Ok((parts, after))
    }

    /// The exact admission index's stretches, appended to `tail`: its flag, its length and the
    /// count of its settled runs, each run, then what is left of the tail for the sealed writes
    /// after them.
    fn exact_into(
        &self,
        mut tail: Vec<u8>,
        digests: Digests,
        parts: &mut Vec<Piece>,
    ) -> Result<Vec<u8>, String> {
        fn put<T: Serialize + ?Sized>(value: &T, out: Vec<u8>) -> Result<Vec<u8>, String> {
            postcard::to_extend(value, out).map_err(err)
        }
        if !self.core.exact_selected {
            return put(&0u8, tail);
        }
        match digests {
            Digests::Kept => {
                let index = self.core.exact_admissions.encode_parts().map_err(err)?;
                tail = put(&1u8, tail)?;
                tail = put(
                    &index.len(|run| u64::try_from(run.len()).unwrap_or(u64::MAX)),
                    tail,
                )?;
                tail.extend_from_slice(&index.runs_count);
                parts.push(Piece::Part(tail.into()));
                parts.extend(index.runs.into_iter().map(Piece::Part));
                Ok(index.rest)
            }
            Digests::Taken => {
                let index = self.core.exact_admissions.digested_parts().map_err(err)?;
                tail = put(&1u8, tail)?;
                tail = put(&index.len(|run| run.0), tail)?;
                tail.extend_from_slice(&index.runs_count);
                parts.push(digested(&tail));
                parts.extend(
                    index
                        .runs
                        .into_iter()
                        .map(|(len, digest)| Piece::Digested(len, digest)),
                );
                Ok(index.rest)
            }
        }
    }

    /// The durable encoding as one `postcard` value, made whole each time:
    /// what [`Self::durable_parts`] must equal.
    #[cfg(test)]
    pub(crate) fn durable_whole(&self) -> Result<Vec<u8>, String> {
        let documents = self
            .core
            .documents
            .iter()
            .map(|(route, entry)| DurableDocument {
                route: route.clone(),
                bytes: {
                    let (base, since, _) = entry.doc.stored();
                    [&*base, &since.concat()].concat()
                },
                watermarks: entry
                    .channel
                    .last_seq_per_author
                    .iter()
                    .map(|(key, seq)| (*key.as_bytes(), *seq))
                    .collect(),
                encryption_required: entry.encryption_required,
                covered: entry.covered.clone(),
                covered_snapshot: entry
                    .covered_snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.0.bytes.clone()),
            })
            .collect();
        let sealed: SealedHistory = self
            .core
            .documents
            .iter()
            .filter(|(_, entry)| entry.stores_sealed())
            .map(|(route, entry)| (route.clone(), entry.sealed_entry_writes()))
            .collect();
        if !sealed.is_empty() && !self.core.exact_selected {
            return Err("sealed record history requires exact admissions".into());
        }
        let exact = self
            .core
            .exact_selected
            .then(|| self.core.exact_admissions.encode())
            .transpose()
            .map_err(err)?;
        postcard::to_allocvec(&Durable {
            version: DURABLE_VERSION,
            workspace: self.core.workspace.clone(),
            owner: self.core.owner,
            workspace_bytes: self.core.workspace_doc.as_ref().map(|doc| {
                let (base, since, _) = doc.stored();
                [&*base, &since.concat()].concat()
            }),
            documents,
            receipts: (*self.core.receipts).clone(),
            certificates: self
                .core
                .certificates
                .values()
                .map(|cert| cert.as_ref().clone())
                .collect(),
            revocations: {
                let mut entries = self.core.revocations.iter().cloned().collect::<Vec<_>>();
                entries.sort_by_key(|entry| entry.revoked_device_public_key);
                entries
            },
            pending: self.core.pending.clone(),
            pending_bytes: self.core.pending_bytes,
            exact: exact.as_deref(),
            sealed,
        })
        .map_err(err)
    }

    /// Restore a peer from durable state produced by [`StatePeer::durable`].
    /// The workspace's owner is the one its governance names, which the
    /// durable state carries; `owner_device` is the device this replica was
    /// made on or joined through ([`StatePeer::from_join`]).
    #[expect(
        clippy::needless_pass_by_value,
        reason = "public API: callers hand over the pinned revocation list"
    )]
    pub fn restore(
        bytes: &[u8],
        workspace: &str,
        owner_device: DeviceCert,
        roster: Vec<DeviceCert>,
        revocations: RevocationList,
        now: SystemTime,
    ) -> Result<Self, String> {
        let bytes = brought_up(bytes)?;
        let durable = Durable::read(&bytes, workspace)?;
        let owner = durable.owner;
        let exact_admissions = durable
            .exact
            .map(ExactAdmissions::decode)
            .transpose()
            .map_err(|error| format!("exact admissions: {error}"))?;
        let verified_certificates = backend::restore_certificate_roster(
            durable.certificates,
            roster,
            &owner_device,
            now_ns(now),
        )
        .map_err(err)?;
        let mut peer = Self {
            core: PeerCore {
                workspace: uuid::Uuid::parse_str(workspace).map_err(err)?.to_string(),
                owner,
                origin: owner_device.device_public_key,
                certificates: verified_certificates.into(),
                // A placed device proves itself again each time it links: its certificate is
                // short-lived and no part of the workspace's kept state.
                placed_devices: Shared::default(),
                revocations: RevocationList::new(),
                receipts: Shared::default(),
                workspace_doc: None,
                documents: super::documents::Documents::default(),
                pending: durable.pending,
                pending_bytes: durable.pending_bytes,
                exact_selected: exact_admissions.is_some(),
                exact_admissions: exact_admissions.unwrap_or_default(),
                approved: Shared::default(),
            },
            surfaces: process_default().0,
            app_surfaces: process_default().1,
            missed: held::Missed::default(),
            gathering: super::compaction_set::Gathering::default(),
            workspace_host: false,
            own_device: None,
            governance_now: None,
            copied: std::collections::BTreeMap::new(),
            action_stamp: None,
        };
        backend::validate_pending(&peer.core.pending, peer.core.pending_bytes).map_err(err)?;
        peer.core.revocations = backend::restore_revocation_union(
            durable.revocations,
            &revocations,
            &peer.core.certificates,
        )
        .map_err(err)?;
        peer.core.receipts = durable.receipts.into();
        peer.core.workspace_doc =
            restored_governance(durable.workspace_bytes.as_deref(), workspace, owner)?;
        // The workspace's documents are decoded side by side: a workspace keeps a chain of
        // documents, each with its history, and one decoded at a time made a start wait for
        // every part in turn.
        let decoded = decode_documents(&durable.documents);
        for (document, decoded) in durable.documents.into_iter().zip(decoded) {
            check_coverage_snapshot(
                peer.core.workspace_doc.as_deref(),
                &document.route,
                &document.covered,
                document.covered_snapshot.as_deref(),
            )?;
            let channel = InboundState {
                last_seq_per_author: document
                    .watermarks
                    .into_iter()
                    .map(|(key, seq)| (Ed25519PublicKey::from_bytes(key), seq))
                    .collect(),
                ..InboundState::default()
            };
            peer.core.documents.insert(
                document.route,
                Document {
                    doc: decoded?.stored_as(&document.bytes)?,
                    channel,
                    encryption_required: document.encryption_required,
                    covered: document.covered,
                    covered_snapshot: document.covered_snapshot.map(AcceptedCheckpoint::new),
                    sealed: backend::SealedLog::default(),
                    resealed: std::sync::Arc::default(),
                    checkpoint_writes: std::sync::Arc::default(),
                    beside: backend::Beside::default(),
                    quarantine: None,
                }
                .into(),
            );
        }
        peer.raise_floors_to_marks();
        // A record whose stored history its checks refuse is set aside, never read: the rest of
        // the workspace opens, and the record asks the workspace's devices for its history again
        // ([`super::quarantine`]).
        for (route, ops) in durable.sealed {
            if let Err(refused) = super::sealed_history::restore(&mut peer.core, &route, ops) {
                peer.quarantine(&route, refused)?;
            }
        }
        peer.check_exact_within_floors()?;
        Ok(peer)
    }

    /// Every write of an author a compaction folded is decided: the author's floor is at least
    /// its mark. A record whose floor fell below a mark took no write of that author again,
    /// each one numbered under writes it decided already; it comes back with its floor at the
    /// mark.
    pub(super) fn raise_floors_to_marks(&mut self) {
        let marks: Vec<(Route, [u8; 32], u64)> = self
            .core
            .exact_admissions
            .marks()
            .filter(|(writer, _)| writer.workspace == self.core.workspace)
            .map(|(writer, mark)| {
                (
                    Route {
                        app: writer.app.clone(),
                        record: writer.record.clone(),
                    },
                    writer.author,
                    mark,
                )
            })
            .collect();
        for (route, author, mark) in marks {
            if let Some(document) = self.core.documents.get_mut(&route) {
                let floor = document
                    .channel
                    .last_seq_per_author
                    .entry(Ed25519PublicKey::from_bytes(author))
                    .or_default();
                *floor = (*floor).max(mark);
            }
        }
    }

    /// Every exact entry and every compaction mark lies within its route's
    /// watermark. A sealed record whose evidence does not is set aside as one
    /// whose stored history is refused ([`super::quarantine`]); evidence
    /// beyond any other record, or naming no record held, refuses the state.
    fn check_exact_within_floors(&mut self) -> Result<(), String> {
        const BEYOND: &str = "exact admission evidence exceeds restored route/floor";
        let index = &self.core.exact_admissions;
        let keys: Vec<_> = index
            .iter()
            .map(|(key, _)| key.clone())
            .chain(index.marks().map(|(writer, mark)| writer.at(mark)))
            .collect();
        let mut beyond = std::collections::BTreeSet::new();
        for key in &keys {
            let route = Route {
                app: key.app.clone(),
                record: key.record.clone(),
            };
            let document = self.core.documents.get(&route);
            if key.workspace != self.core.workspace || document.is_none() {
                return Err(BEYOND.into());
            }
            let floor = document
                .and_then(|document| {
                    document
                        .channel
                        .last_seq_per_author
                        .get(&Ed25519PublicKey::from_bytes(key.author))
                })
                .copied();
            if floor.is_none_or(|floor| key.sequence > floor) {
                if !document.is_some_and(|document| document.encryption_required) {
                    return Err(BEYOND.into());
                }
                beyond.insert(route);
            }
        }
        for route in beyond {
            self.set_aside(&route, BEYOND);
        }
        Ok(())
    }
}

/// A record's part of the durable encoding: its `DurableDocument` in parts —
/// the route and the document's length; its stored base, the same allocation
/// while the base lasts; the runs of changes since the base, each the same
/// allocation while it lasts; the fields after the document — and its sealed
/// history, when it holds one.
fn encode_document(route: &Route, entry: &Document) -> Result<backend::EncodedDocument, String> {
    fn put<T: Serialize + ?Sized>(value: &T, out: Vec<u8>) -> Result<Vec<u8>, String> {
        postcard::to_extend(value, out).map_err(err)
    }
    let (base, since, _) = entry.doc.stored();
    let since_len = since.iter().map(|run| run.len()).sum::<usize>();
    let head = put(&(route, base.len().saturating_add(since_len)), Vec::new())?;
    let rest = put(
        &(
            entry
                .channel
                .last_seq_per_author
                .iter()
                .map(|(key, seq)| (*key.as_bytes(), *seq))
                .collect::<Vec<_>>(),
            entry.encryption_required,
            &entry.covered,
            entry
                .covered_snapshot
                .as_ref()
                .map(|snapshot| snapshot.0.bytes.as_slice()),
        ),
        Vec::new(),
    )?;
    let sealed = entry.sealed_entry(route)?;
    Ok(backend::EncodedDocument {
        route: route.clone(),
        document: vec![
            Piece::Part(head.into()),
            Piece::Part(base),
            Piece::Since(since),
            Piece::Part(rest.into()),
        ],
        sealed,
    })
}

/// The length and digest of `bytes`, as a piece a durable hash folds in without keeping them.
fn digested(bytes: &[u8]) -> Piece {
    let (len, digest) = length_and_digest(bytes);
    Piece::Digested(len, digest)
}

/// The parts `pieces` hold, in order.
fn flatten(pieces: &[Piece]) -> std::sync::Arc<[std::sync::Arc<[u8]>]> {
    pieces
        .iter()
        .flat_map(|piece| match piece {
            Piece::Part(part) => vec![std::sync::Arc::clone(part)],
            Piece::Since(since) => since.clone(),
            Piece::Digested(..) => Vec::new(),
        })
        .collect()
}

/// The fields of `Durable` after its documents and before its sealed histories.
type TailFields<'a> = (
    BTreeMap<String, Vec<u8>>,
    Vec<DeviceCert>,
    Vec<tilo_user_identity::RevocationEntry>,
    VecDeque<([u8; 32], NeighbourMsg, bool)>,
    usize,
    Option<&'a [u8]>,
);

/// Why a state of durable layout `version` does not read as that layout, as a person reads it.
fn unreadable(version: u32, error: &str) -> String {
    format!(
        "this state is of durable layout {version} and does not read as it: {error}. Move the \
         state directory aside, or start with an empty one"
    )
}

/// One document's part of a durable encoding: its `DurableDocument`, and its
/// entry of the sealed histories after every document, when it has one.
#[derive(Clone, Debug)]
pub(crate) struct DocumentParts {
    pub(crate) document: std::sync::Arc<[std::sync::Arc<[u8]>]>,
    pub(crate) sealed: Option<std::sync::Arc<[std::sync::Arc<[u8]>]>>,
}

impl DocumentParts {
    /// Whether `a` and `b` are one encoding no copy changed.
    pub(crate) fn same(a: &Self, b: &Self) -> bool {
        std::sync::Arc::ptr_eq(&a.document, &b.document)
            && match (&a.sealed, &b.sealed) {
                (None, None) => true,
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                _ => false,
            }
    }

    /// Whether `a` and `b` are the same bytes, however they are split.
    fn same_bytes(a: &Self, b: &Self) -> bool {
        same_bytes(&a.document, &b.document)
            && match (&a.sealed, &b.sealed) {
                (None, None) => true,
                (Some(a), Some(b)) => same_bytes(a, b),
                _ => false,
            }
    }
}

/// A replica's durable encoding ([`StatePeer::durable`]) as its stretches: those
/// before its documents, each document's, and those after them. Concatenated
/// in that order, each document's sealed history last, they are its bytes.
/// The documents are a map whose copies share what neither changed, so two
/// encodings tell what changed between them by what they no longer share.
#[derive(Clone, Debug, Default)]
pub(crate) struct DurableParts {
    pub(crate) head: std::sync::Arc<[std::sync::Arc<[u8]>]>,
    pub(crate) documents: crate::ordered::Ordered<Route, DocumentParts>,
    pub(crate) tail: std::sync::Arc<[std::sync::Arc<[u8]>]>,
}

impl DurableParts {
    /// The parts, in the order of the bytes.
    pub(crate) fn parts(&self) -> impl Iterator<Item = &std::sync::Arc<[u8]>> + '_ {
        self.head
            .iter()
            .chain(
                self.documents
                    .values()
                    .flat_map(|parts| parts.document.iter()),
            )
            .chain(self.tail.iter())
            .chain(
                self.documents
                    .values()
                    .flat_map(|parts| parts.sealed.iter().flat_map(|sealed| sealed.iter())),
            )
    }

    /// How many bytes they hold.
    pub(crate) fn len(&self) -> usize {
        self.parts().map(|part| part.len()).sum()
    }

    /// The bytes whole.
    pub(crate) fn to_vec(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.len());
        for part in self.parts() {
            bytes.extend_from_slice(part);
        }
        bytes
    }

    /// `bytes` as one stretch before no documents.
    pub(crate) fn whole(bytes: &[u8]) -> Self {
        Self {
            head: std::sync::Arc::from([std::sync::Arc::from(bytes)]),
            ..Self::default()
        }
    }

    /// The durable encoding `bytes` as its stretches, each one part.
    ///
    /// # Errors
    /// The bytes are not a durable encoding this build reads.
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, String> {
        let (version, _) = postcard::take_from_bytes::<u32>(bytes).map_err(err)?;
        if super::durable_before_own_removal::BEFORE_OWN_REMOVAL.contains(&version) {
            // A state of layout 10 or 11 is split as it was written: a journal its build appended
            // beside it is a delta of these stretches, and replays against them before the state
            // comes up whole.
            return super::durable_before_own_removal::ReaderSets::first_read(
                version,
                |reader_sets| Self::read_as(bytes, Some(reader_sets)),
            );
        }
        let bytes = brought_up(bytes)?;
        Self::read_as(&bytes, None)
    }

    /// [`Self::read`] of a state in this build's layout, as [`brought_up`] left it, or, with
    /// `before_own_removal`, of a state of layout 10 or 11 as it was written.
    fn read_as(
        bytes: &[u8],
        before_own_removal: Option<super::durable_before_own_removal::ReaderSets>,
    ) -> Result<Self, String> {
        fn take<'a, T: Deserialize<'a>>(rest: &mut &'a [u8]) -> Result<T, String> {
            let (value, after) = postcard::take_from_bytes(rest).map_err(|error| {
                format!(
                    "this state cannot be read by this build (it may be from another \
                     format): {error}. Move the state directory aside, or start with an \
                     empty one"
                )
            })?;
            *rest = after;
            Ok(value)
        }
        let at = |rest: &[u8]| bytes.len().saturating_sub(rest.len());
        let part = |from: usize, to: usize| -> std::sync::Arc<[u8]> {
            bytes.get(from..to).unwrap_or_default().into()
        };
        let mut rest = bytes;
        let version: u32 = take(&mut rest)?;
        let written = if before_own_removal.is_some() {
            super::durable_before_own_removal::BEFORE_OWN_REMOVAL.contains(&version)
        } else {
            version == DURABLE_VERSION
        };
        if !written {
            return Err(format!(
                "this state is of durable layout {version}, and this build reads layout \
                 {DURABLE_VERSION}. Move the state directory aside, or start with an empty one"
            ));
        }
        let (_workspace, _owner, _governance): (String, [u8; 32], Option<&[u8]>) = take(&mut rest)?;
        let count: usize = take(&mut rest)?;
        let head_end = at(rest);
        let mut documents = crate::ordered::Ordered::default();
        for _ in 0..count {
            let from = at(rest);
            let route = if before_own_removal.is_some() {
                let (route, after) = super::durable_before_own_removal::document(rest)
                    .map_err(|error| unreadable(version, &error))?;
                rest = after;
                route
            } else {
                take::<DurableDocument>(&mut rest)?.route
            };
            documents.insert(
                route,
                DocumentParts {
                    document: std::sync::Arc::from([part(from, at(rest))]),
                    sealed: None,
                },
            );
        }
        let tail_from = at(rest);
        if let Some(reader_sets) = before_own_removal {
            rest = super::durable_before_own_removal::after_waiting(rest, reader_sets)
                .map_err(|error| unreadable(version, &error))?;
        } else {
            let _fields: TailFields<'_> = take(&mut rest)?;
        }
        let sealed: usize = take(&mut rest)?;
        let tail = part(tail_from, at(rest));
        for _ in 0..sealed {
            let from = at(rest);
            // The sealed writes of a state of layout 10 or 11 are kept as their authors signed
            // them, with claims that name no call.
            let route = if before_own_removal.is_some() {
                take::<(Route, Vec<collab_types::before_call::SignedOpBeforeCall>)>(&mut rest)?.0
            } else {
                take::<(Route, Vec<collab_types::SignedOp>)>(&mut rest)?.0
            };
            let held: &mut DocumentParts = documents
                .get_mut(&route)
                .ok_or("a sealed history names a document the state does not hold")?;
            held.sealed = Some(std::sync::Arc::from([part(from, at(rest))]));
        }
        if !rest.is_empty() {
            return Err("trailing bytes after durable state".into());
        }
        Ok(Self {
            head: std::sync::Arc::from([part(0, head_end)]),
            documents,
            tail: std::sync::Arc::from([tail]),
        })
    }
}

/// A replica's durable parts ([`StatePeer::durable_stretches`]) as they lie: before its
/// documents, each document's, after them, and each document's sealed history. Copies share what
/// neither changed, so telling what changed between two of them costs what changed.
#[derive(Clone, Default)]
pub struct DurableLayout {
    parts: DurableParts,
    /// How many document and sealed parts each chunk of the documents holds, by the chunk's
    /// allocation: told once, and handed on to a later layout for the chunks it shares.
    counts: std::sync::Arc<std::sync::OnceLock<Vec<ChunkCount>>>,
}

/// A chunk of a layout's documents, by its allocation, and how many document and sealed parts it
/// holds.
#[derive(Clone, Copy)]
struct ChunkCount {
    chunk: usize,
    documents: usize,
    sealed: usize,
}

/// A run of a [`DurableLayout`]'s parts, against an earlier layout's: `len` of that layout's
/// parts from `from` on, or a part of its own.
#[derive(Debug)]
pub enum PartRun {
    Same { from: usize, len: usize },
    Part(std::sync::Arc<[u8]>),
}

/// What changed from one [`DurableLayout`] to another: the later one's parts in order, as runs,
/// and the earlier one's parts the later one holds no more.
#[derive(Debug, Default)]
pub struct LayoutChange {
    pub runs: Vec<PartRun>,
    pub gone: Vec<std::sync::Arc<[u8]>>,
}

impl LayoutChange {
    /// `len` parts of the earlier layout from `from` on, joined to the run before when it ends
    /// there.
    fn same(&mut self, from: usize, len: usize) {
        if len == 0 {
            return;
        }
        if let Some(PartRun::Same {
            from: was,
            len: held,
        }) = self.runs.last_mut()
            && was.saturating_add(*held) == from
        {
            *held = held.saturating_add(len);
            return;
        }
        self.runs.push(PartRun::Same { from, len });
    }

    /// `after`, the parts that stand where `before` stood from `at` on in the earlier layout: a
    /// part that is the allocation it was is a run of the earlier layout, any other its own.
    fn replaced(
        &mut self,
        at: usize,
        before: &[std::sync::Arc<[u8]>],
        after: &[std::sync::Arc<[u8]>],
    ) {
        for (n, part) in after.iter().enumerate() {
            if before
                .get(n)
                .is_some_and(|was| std::sync::Arc::ptr_eq(was, part))
            {
                self.same(at.saturating_add(n), 1);
            } else {
                self.runs.push(PartRun::Part(std::sync::Arc::clone(part)));
            }
        }
        self.gone.extend(
            before
                .iter()
                .filter(|was| !after.iter().any(|part| std::sync::Arc::ptr_eq(was, part)))
                .cloned(),
        );
    }
}

/// How many parts `parts` holds, its sealed history's with them.
fn part_count(parts: &DocumentParts) -> (usize, usize) {
    (
        parts.document.len(),
        parts.sealed.as_ref().map_or(0, |sealed| sealed.len()),
    )
}

/// The parts of `parts`' sealed history, none for a document without one or none at all.
fn sealed_parts(parts: Option<&DocumentParts>) -> &[std::sync::Arc<[u8]>] {
    parts
        .and_then(|parts| parts.sealed.as_deref())
        .unwrap_or_default()
}

impl DurableLayout {
    /// The parts, in the order of the bytes.
    pub fn parts(&self) -> impl Iterator<Item = &std::sync::Arc<[u8]>> + '_ {
        self.parts.parts()
    }

    /// How many parts each chunk of the documents holds, those of the chunks `before` shares
    /// with it as `before` told them.
    fn counts(&self, before: Option<&Self>) -> &[ChunkCount] {
        self.counts.get_or_init(|| {
            let known: std::collections::HashMap<usize, ChunkCount> = before
                .and_then(|before| before.counts.get())
                .map(|counts| counts.iter().map(|count| (count.chunk, *count)).collect())
                .unwrap_or_default();
            self.parts
                .documents
                .chunks()
                .iter()
                .map(|chunk| {
                    let at = std::sync::Arc::as_ptr(chunk) as usize;
                    known.get(&at).copied().unwrap_or_else(|| {
                        let (documents, sealed) =
                            chunk.iter().fold((0usize, 0usize), |(d, s), (_, parts)| {
                                let (document, sealed) = part_count(parts);
                                (d.saturating_add(document), s.saturating_add(sealed))
                            });
                        ChunkCount {
                            chunk: at,
                            documents,
                            sealed,
                        }
                    })
                })
                .collect()
        })
    }

    /// How many parts there are.
    #[must_use]
    pub fn count(&self) -> usize {
        let documents: usize = self
            .counts(None)
            .iter()
            .map(|count| count.documents.saturating_add(count.sealed))
            .sum();
        self.parts
            .head
            .len()
            .saturating_add(self.parts.tail.len())
            .saturating_add(documents)
    }

    /// This layout's parts as runs of `before`'s and parts of their own. The documents neither
    /// changed are skipped whole: what this costs is the documents that changed, and a count of
    /// the chunks of the others.
    #[must_use]
    pub fn since(&self, before: &Self) -> LayoutChange {
        let (old, new) = (&before.parts, &self.parts);
        let mut change = LayoutChange::default();
        change.replaced(0, &old.head, &new.head);
        let changed =
            crate::ordered::Ordered::changes(&old.documents, &new.documents, DocumentParts::same);
        // Where each changed document's parts lie in the earlier layout, or would: among its
        // documents, and among their sealed histories. Whole chunks before it are counted as
        // told; only a chunk one falls in is read.
        let mut at = Vec::with_capacity(changed.len());
        let (mut document_at, mut sealed_at) = (old.head.len(), 0usize);
        let mut keys = changed.iter().map(|change| change.key).peekable();
        let chunks = old.documents.chunks();
        for (index, (chunk, count)) in chunks.iter().zip(before.counts(None)).enumerate() {
            // A key at or past the next chunk's first falls in a later one.
            let next = chunks
                .get(index.saturating_add(1))
                .and_then(|next| next.first());
            if keys
                .peek()
                .is_some_and(|key| next.is_none_or(|(first, _)| *key < first))
            {
                for (key, parts) in chunk.iter() {
                    while keys.next_if(|next| *next <= key).is_some() {
                        at.push((document_at, sealed_at));
                    }
                    let (document, sealed) = part_count(parts);
                    document_at = document_at.saturating_add(document);
                    sealed_at = sealed_at.saturating_add(sealed);
                }
            } else {
                document_at = document_at.saturating_add(count.documents);
                sealed_at = sealed_at.saturating_add(count.sealed);
            }
        }
        at.extend(keys.map(|_| (document_at, sealed_at)));
        // The later layout's counts are told from these, for the change after it.
        let _ = self.counts(Some(before));
        let (documents_end, sealed_count) = (document_at, sealed_at);
        let none: &[std::sync::Arc<[u8]>] = &[];
        let mut cursor = old.head.len();
        for (moved, (document_at, _)) in changed.iter().zip(&at) {
            change.same(cursor, document_at.saturating_sub(cursor));
            let was = moved.before.map_or(none, |parts| &parts.document[..]);
            let now = moved.after.map_or(none, |parts| &parts.document[..]);
            change.replaced(*document_at, was, now);
            cursor = document_at.saturating_add(was.len());
        }
        change.same(cursor, documents_end.saturating_sub(cursor));
        change.replaced(documents_end, &old.tail, &new.tail);
        let sealed_from = documents_end.saturating_add(old.tail.len());
        let mut cursor = sealed_from;
        for (moved, (_, sealed_at)) in changed.iter().zip(&at) {
            let sealed_at = sealed_from.saturating_add(*sealed_at);
            change.same(cursor, sealed_at.saturating_sub(cursor));
            let was = sealed_parts(moved.before);
            change.replaced(sealed_at, was, sealed_parts(moved.after));
            cursor = sealed_at.saturating_add(was.len());
        }
        change.same(
            cursor,
            sealed_from
                .saturating_add(sealed_count)
                .saturating_sub(cursor),
        );
        change
    }
}

/// The same bytes, however they are split: what neither copy changed is not read.
impl PartialEq for DurableParts {
    fn eq(&self, other: &Self) -> bool {
        same_bytes(&self.head, &other.head)
            && same_bytes(&self.tail, &other.tail)
            && self.documents.len() == other.documents.len()
            && crate::ordered::Ordered::changes(&self.documents, &other.documents, |a, b| {
                DocumentParts::same(a, b) || DocumentParts::same_bytes(a, b)
            })
            .is_empty()
    }
}

/// Whether the parts `a` and `b` hold the same bytes, however they are split:
/// parts that are one allocation are not read.
pub(crate) fn same_bytes(a: &[std::sync::Arc<[u8]>], b: &[std::sync::Arc<[u8]>]) -> bool {
    if a.len() == b.len() && a.iter().zip(b).all(|(a, b)| std::sync::Arc::ptr_eq(a, b)) {
        return true;
    }
    let (mut ours, mut theirs) = (a.iter().map(|part| &**part), b.iter().map(|part| &**part));
    let (mut a, mut b): (&[u8], &[u8]) = (&[], &[]);
    loop {
        while a.is_empty() {
            match ours.next() {
                Some(next) => a = next,
                None => return b.is_empty() && theirs.all(<[u8]>::is_empty),
            }
        }
        while b.is_empty() {
            match theirs.next() {
                Some(next) => b = next,
                None => return false,
            }
        }
        let n = a.len().min(b.len());
        let (Some((a_now, a_next)), Some((b_now, b_next))) =
            (a.split_at_checked(n), b.split_at_checked(n))
        else {
            return false;
        };
        if a_now != b_now {
            return false;
        }
        (a, b) = (a_next, b_next);
    }
}

/// A document's leaf in the documents' tree: the lengths and digests of its part of the durable
/// encoding, then those of its sealed history.
fn leaf_of(document: &[super::StretchDigest], sealed: &[super::StretchDigest]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key("Tilo durable document v1");
    for stretches in [document, sealed] {
        hasher.update(&(stretches.len() as u64).to_le_bytes());
        for (len, digest) in stretches {
            hasher.update(&len.to_le_bytes());
            hasher.update(digest);
        }
    }
    *hasher.finalize().as_bytes()
}

/// The durable hash of the stretches `before` the documents, the documents' tree's `root`, and the
/// stretches `after` them.
fn fold_durable_hash(
    before: &[Piece],
    root: [u8; 32],
    after: &[Piece],
) -> Result<[u8; 32], String> {
    fn fold(hasher: &mut blake3::Hasher, pieces: &[Piece]) -> Result<(), String> {
        for piece in pieces {
            let Piece::Digested(len, digest) = piece else {
                return Err("a durable hash was taken from parts".to_owned());
            };
            hasher.update(&len.to_le_bytes());
            hasher.update(digest);
        }
        Ok(())
    }
    let mut hasher = blake3::Hasher::new_derive_key("Tilo durable state v2");
    fold(&mut hasher, before)?;
    hasher.update(&root);
    fold(&mut hasher, after)?;
    Ok(*hasher.finalize().as_bytes())
}

/// The length of `bytes` and its digest.
fn length_and_digest(bytes: &[u8]) -> super::StretchDigest {
    (
        u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        *blake3::hash(bytes).as_bytes(),
    )
}

/// [`encode_document`] as the lengths and digests of its parts, taken without keeping the
/// document's bytes: what a session that stores nothing folds into its durable hash.
fn digest_document(route: &Route, entry: &Document) -> Result<Vec<super::StretchDigest>, String> {
    fn put<T: Serialize + ?Sized>(value: &T, out: Vec<u8>) -> Result<Vec<u8>, String> {
        postcard::to_extend(value, out).map_err(err)
    }
    let layout = entry.doc.stored_layout();
    let head = put(
        &(route, layout.base_len.saturating_add(layout.since_len)),
        Vec::new(),
    )?;
    let rest = put(
        &(
            entry
                .channel
                .last_seq_per_author
                .iter()
                .map(|(key, seq)| (*key.as_bytes(), *seq))
                .collect::<Vec<_>>(),
            entry.encryption_required,
            &entry.covered,
            entry
                .covered_snapshot
                .as_ref()
                .map(|snapshot| snapshot.0.bytes.as_slice()),
        ),
        Vec::new(),
    )?;
    Ok(vec![
        length_and_digest(&head),
        (
            u64::try_from(layout.base_len).unwrap_or(u64::MAX),
            layout.base_digest,
        ),
        (
            u64::try_from(layout.since_len).unwrap_or(u64::MAX),
            layout.since_digest,
        ),
        length_and_digest(&rest),
    ])
}

/// The workspace document a peer kept, loaded in isolation so it stays in a
/// worker and the first inbound change does not pay a full rebuild.
fn restored_workspace(bytes: &[u8]) -> Result<CachedDocument, String> {
    loaded(bytes, "the workspace's member list").and_then(|doc| doc.stored_as(bytes))
}

/// `bytes`, the workspace's governance as durable state kept it, checked as
/// the governance of `owner`'s workspace: what names another owner is not
/// this workspace's.
fn restored_governance(
    bytes: Option<&[u8]>,
    workspace: &str,
    owner: [u8; 32],
) -> Result<Option<CachedDocument>, String> {
    let governance = bytes.map(restored_workspace).transpose()?;
    if let Some(doc) = governance.as_deref()
        && super::receiving::owner_named_by(doc, workspace) != Some(owner)
    {
        return Err("durable admission namespace mismatch".into());
    }
    Ok(governance)
}
