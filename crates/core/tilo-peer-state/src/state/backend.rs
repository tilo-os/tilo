//! The peer's one in-memory representation.
use super::{
    AcceptedCheckpoint, BTreeMap, CachedDocument, DeviceCert, DeviceRow, ExactAdmissions,
    InboundState, NeighbourMsg, RedemptionReceipt, RevocationList, Role, Route, SystemTime,
    VecDeque, VerifiedCertificate, err, now_ns,
};
use crate::shared::Shared;
use std::sync::{Arc, OnceLock};
use tilo_lock::MutexRecover;
pub(super) mod access;
pub(super) mod identities;
pub(super) mod member;
mod pending;
pub(super) use pending::validate as validate_pending;
pub(super) mod revocations;
pub(super) use revocations::restore as restore_revocation_union;
mod roster;
pub(super) use roster::restore as restore_certificate_roster;

/// The encodings of the writes a record keeps beside its history ([`PeerDocument::resealed`]
/// and [`PeerDocument::checkpoint_writes`]), in parts of [`SealedLog::BESIDE_PART`] writes, as
/// the runs grow: a fold adds writes and the parts before it keep their bytes, so a publication
/// encodes only what it added. Each run's covered count is the writes its parts hold.
#[derive(Clone, Default)]
pub(super) struct Beside {
    pub(super) resealed: Arc<[Arc<[u8]>]>,
    pub(super) resealed_covered: usize,
    pub(super) checkpoint: Arc<[Arc<[u8]>]>,
    pub(super) checkpoint_covered: usize,
}

pub(super) struct PeerDocument {
    pub(super) doc: CachedDocument,
    pub(super) channel: InboundState,
    pub(super) encryption_required: bool,
    /// The highest write of each writer, by its hex key, that this record's
    /// content carries: the watermarks of a covered checkpoint, and every
    /// write admitted in the clear, which its own document holds.
    pub(super) covered: BTreeMap<String, u64>,
    pub(super) covered_snapshot: Option<AcceptedCheckpoint>,
    /// Sealed writes this replica admitted but holds no key to open, in
    /// admission order: the durable record of an encrypted document here.
    /// Restore validates every retained envelope before replay.
    pub(super) sealed: SealedLog,
    /// The writes of the record sealed before reader sets
    /// ([`collab_types::artifact_before_reader_sets`]) whose content a key holder has
    /// since sealed again under the record's own scope, in a compaction it signed: each kept as
    /// its author signed it, so who wrote what then stays provable. They are never history to
    /// replay or merge again; the compaction that took their place says which they are.
    pub(super) resealed: Arc<[collab_types::SignedOp]>,
    /// The writes the record's leading checkpoint stands in for, each as its author signed it, in
    /// the order they left its history: what a device with the record's keys checks the checkpoint
    /// against before it reads it, and reads in its place when the checkpoint holds anything else
    /// ([`super::checkpoints`]). They are dropped only once every device with the record's keys has
    /// checked the checkpoint before them, which then leads them; until then a checkpoint that
    /// folds this one keeps them too. Never history to replay or merge as writes of their own.
    pub(super) checkpoint_writes: Arc<[collab_types::SignedOp]>,
    /// The encodings of the two runs above, kept as they grow.
    pub(super) beside: Beside,
    /// The record's stored sealed history that its checks refused at restore, kept as it was
    /// stored and never read ([`super::quarantine`]); `None` for every record whose history
    /// restored.
    pub(super) quarantine: Option<Arc<super::quarantine::Quarantine>>,
}

impl PeerDocument {
    /// Replace the record's sealed history with `history`, which a compaction made: of the writes
    /// it folds away, those sealed before reader sets are kept as the record's originals
    /// ([`Self::resealed`]), never dropped. Every write it folds away is kept beside the new
    /// checkpoint ([`Self::checkpoint_writes`]): `checked` says whether every device with the
    /// record's keys checked the checkpoint the history led with, and only then do the
    /// writes kept before it go, that checkpoint leading what is kept from then on.
    pub(super) fn fold_sealed(
        &mut self,
        history: SealedLog,
        before_reader_sets: impl Fn(&collab_types::SignedOp) -> bool,
        checked: bool,
    ) -> Result<(), String> {
        let kept: std::collections::HashSet<[u8; 64]> =
            history.iter().map(|op| op.signature.0).collect();
        let folded: Vec<collab_types::SignedOp> = self
            .sealed
            .iter()
            .filter(|op| !kept.contains(&op.signature.0))
            .cloned()
            .collect();
        let originals: Vec<collab_types::SignedOp> = folded
            .iter()
            .filter(|op| before_reader_sets(op))
            .cloned()
            .collect();
        if !originals.is_empty() {
            self.resealed = self.resealed.iter().cloned().chain(originals).collect();
        }
        if !folded.is_empty() {
            let leads = folded
                .first()
                .is_some_and(super::checkpoints::is_checkpoint);
            // Whether the writes kept before lead what is kept now, or a checkpoint checked by
            // every device with the record's keys takes their place: then the encodings kept of
            // them are of another run, and go.
            let kept_before = !(leads && checked);
            if !kept_before {
                self.beside.checkpoint = Arc::default();
                self.beside.checkpoint_covered = 0;
            }
            self.checkpoint_writes = if leads && checked {
                folded.into()
            } else if leads && self.checkpoint_writes.is_empty() {
                // A checkpoint not every device with the record's keys checked leads what is kept
                // only as one they all did: it goes after the writes it folds, which are read in
                // its place.
                let (set, writes): (Vec<_>, Vec<_>) = folded.into_iter().partition(|op| {
                    op.kind == collab_types::OpKind::Compaction
                        && self
                            .sealed
                            .first()
                            .is_some_and(|first| first.author == op.author && first.seq == op.seq)
                });
                writes.into_iter().chain(set).collect()
            } else {
                self.checkpoint_writes
                    .iter()
                    .cloned()
                    .chain(folded)
                    .collect()
            };
        }
        self.sealed = history;
        self.extend_beside()
    }

    /// Encode the writes of [`Self::resealed`] and [`Self::checkpoint_writes`] the parts kept so
    /// far do not cover, in whole parts of [`SealedLog::BESIDE_PART`] writes: what a fold added,
    /// never the runs again.
    ///
    /// # Errors
    ///
    /// A write does not encode.
    pub(super) fn extend_beside(&mut self) -> Result<(), String> {
        let resealed = SealedLog::encoded_whole(&self.resealed, self.beside.resealed_covered)?;
        if !resealed.is_empty() {
            self.beside.resealed = self
                .beside
                .resealed
                .iter()
                .cloned()
                .chain(resealed)
                .collect();
            self.beside.resealed_covered = (self.resealed.len() / SealedLog::BESIDE_PART)
                .saturating_mul(SealedLog::BESIDE_PART);
        }
        let checkpoint =
            SealedLog::encoded_whole(&self.checkpoint_writes, self.beside.checkpoint_covered)?;
        if !checkpoint.is_empty() {
            self.beside.checkpoint = self
                .beside
                .checkpoint
                .iter()
                .cloned()
                .chain(checkpoint)
                .collect();
            self.beside.checkpoint_covered = (self.checkpoint_writes.len()
                / SealedLog::BESIDE_PART)
                .saturating_mul(SealedLog::BESIDE_PART);
        }
        Ok(())
    }

    /// The writes the record keeps beside its sealed history: its originals of writes sealed
    /// again, then the writes its checkpoint stands in for.
    pub(super) fn beside_len(&self) -> usize {
        self.resealed
            .len()
            .saturating_add(self.checkpoint_writes.len())
    }

    /// The parts the writes beside the history encode to: each run's whole parts kept, and what
    /// either run holds past them.
    ///
    /// # Errors
    ///
    /// A write does not encode.
    pub(super) fn beside_parts(&self) -> Result<Vec<Arc<[u8]>>, String> {
        let mut parts: Vec<Arc<[u8]>> = self.beside.resealed.iter().cloned().collect();
        parts.extend(SealedLog::encoded(
            self.resealed
                .get(self.beside.resealed_covered..)
                .unwrap_or_default(),
        )?);
        parts.extend(self.beside.checkpoint.iter().cloned());
        parts.extend(SealedLog::encoded(
            self.checkpoint_writes
                .get(self.beside.checkpoint_covered..)
                .unwrap_or_default(),
        )?);
        Ok(parts)
    }

    /// The lengths and digests of [`Self::beside_parts`], taken without keeping them: each run's
    /// parts kept, then that run's tail, in the order the parts are.
    ///
    /// # Errors
    ///
    /// A write does not encode.
    fn beside_digests(&self) -> Result<Vec<super::StretchDigest>, String> {
        let mut digests = Self::digests_of(&self.beside.resealed);
        digests.extend(SealedLog::digests(
            self.resealed
                .get(self.beside.resealed_covered..)
                .unwrap_or_default(),
        )?);
        digests.extend(Self::digests_of(&self.beside.checkpoint));
        digests.extend(SealedLog::digests(
            self.checkpoint_writes
                .get(self.beside.checkpoint_covered..)
                .unwrap_or_default(),
        )?);
        Ok(digests)
    }

    /// The lengths and digests of encoded parts kept.
    fn digests_of(parts: &[Arc<[u8]>]) -> Vec<super::StretchDigest> {
        parts
            .iter()
            .map(|part| {
                (
                    u64::try_from(part.len()).unwrap_or(u64::MAX),
                    *blake3::hash(part).as_bytes(),
                )
            })
            .collect()
    }

    /// Whether the record keeps anything of a sealed history: writes to replay, originals of
    /// writes sealed again, or the writes its checkpoint stands in for.
    pub(super) fn keeps_sealed(&self) -> bool {
        !self.sealed.is_empty() || !self.resealed.is_empty() || !self.checkpoint_writes.is_empty()
    }

    /// Whether the record has an entry in the durable sealed histories: a sealed history it keeps,
    /// or one set aside at restore, which is stored again as it was until the record's history
    /// comes back whole.
    pub(super) fn stores_sealed(&self) -> bool {
        self.keeps_sealed() || self.quarantine.is_some()
    }

    /// The record's entry of the durable sealed histories as `(route, writes)`, in parts
    /// ([`SealedLog::encode_parts`]), when it has one: the history set aside, while there is one.
    pub(super) fn sealed_entry(&self, route: &Route) -> Result<Option<Vec<Arc<[u8]>>>, String> {
        if let Some(quarantine) = &self.quarantine {
            return quarantine.history.encode_parts(route).map(Some);
        }
        if self.keeps_sealed() {
            let mut parts = vec![
                SealedLog::head_of(route, self.sealed.len().saturating_add(self.beside_len()))?
                    .into(),
            ];
            parts.extend(self.beside_parts()?);
            self.sealed.append_encoded(&mut parts)?;
            return Ok(Some(parts));
        }
        Ok(None)
    }

    /// The lengths and digests of [`Self::sealed_entry`].
    pub(super) fn sealed_entry_digests(
        &self,
        route: &Route,
    ) -> Result<Vec<super::StretchDigest>, String> {
        if let Some(quarantine) = &self.quarantine {
            return quarantine.history.digested_parts(route);
        }
        if self.keeps_sealed() {
            let head =
                SealedLog::head_of(route, self.sealed.len().saturating_add(self.beside_len()))?;
            let mut digests = vec![(
                u64::try_from(head.len()).unwrap_or(u64::MAX),
                *blake3::hash(&head).as_bytes(),
            )];
            digests.extend(self.beside_digests()?);
            self.sealed.append_digests(&mut digests)?;
            return Ok(digests);
        }
        Ok(Vec::new())
    }

    /// The writes of [`Self::sealed_entry`].
    #[cfg(test)]
    pub(super) fn sealed_entry_writes(&self) -> Vec<collab_types::SignedOp> {
        if let Some(quarantine) = &self.quarantine {
            return quarantine.history.to_vec();
        }
        let mut ops = self.kept_beside();
        ops.extend(self.sealed.iter().cloned());
        ops
    }

    /// What leads the record's entry of the durable sealed histories, before the history itself:
    /// its originals of writes sealed again, then the writes its checkpoint stands in for
    /// ([`super::sealed_history::restore`] tells them apart).
    pub(super) fn kept_beside(&self) -> Vec<collab_types::SignedOp> {
        self.resealed
            .iter()
            .chain(self.checkpoint_writes.iter())
            .cloned()
            .collect()
    }
}

/// A record's sealed writes in admission order. Every admission decides in
/// a copy of the state, and a busy record's history holds thousands of
/// writes: it is kept in shared chunks, so a copy costs a pointer per chunk
/// and a write copies at most the chunk it joins, not the whole history.
/// Each chunk keeps its encoding once made, so a durable copy of the history
/// encodes only the chunk a write joined.
#[derive(Clone, Default)]
pub(crate) struct SealedLog {
    chunks: Vec<Arc<SealedChunk>>,
    len: usize,
    /// The payload bytes of every write held.
    bytes: usize,
    /// The ops and payload bytes of the compaction set it starts with: its
    /// leading compaction and the segments it names.
    set: (usize, usize),
    /// Whether any write it holds was sealed before reader sets, that no key
    /// holder has sealed again under the document's own scope yet
    /// ([`collab_types::sealed_before_reader_sets`]): kept as the writes join,
    /// so asking costs no walk of the history.
    before_reader_sets: bool,
}

#[derive(Default)]
struct SealedChunk {
    ops: Vec<collab_types::SignedOp>,
    /// The concatenated postcard encoding of `ops`, once asked for.
    encoded: OnceLock<Arc<[u8]>>,
    /// The length and digest of that encoding, once asked for: what a durable hash folds in,
    /// taken without keeping the bytes.
    digest: OnceLock<(u64, [u8; 32])>,
}
impl Clone for SealedChunk {
    /// A copy is only ever made to be changed: it starts unencoded.
    fn clone(&self) -> Self {
        Self {
            ops: self.ops.clone(),
            encoded: OnceLock::new(),
            digest: OnceLock::new(),
        }
    }
}

/// Writes one shared chunk of a [`SealedLog`] holds.
const SEALED_CHUNK: usize = 64;

impl SealedLog {
    pub(crate) fn len(&self) -> usize {
        self.len
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// The payload bytes of every write held.
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }
    /// The writes held since the compaction set it starts with, and their
    /// payload bytes.
    pub(crate) fn writes(&self) -> (usize, usize) {
        (
            self.len.saturating_sub(self.set.0),
            self.bytes.saturating_sub(self.set.1),
        )
    }
    /// Whether the history is within its bounds: its compaction set within
    /// the set's, the writes after it within theirs.
    pub(crate) fn within_bounds(&self) -> bool {
        super::sealed_within_bounds(self.set, self.writes())
    }
    /// Whether a write of `payload` bytes after the history keeps it within
    /// its bounds.
    pub(crate) fn takes(&self, payload: usize) -> bool {
        let (writes, bytes) = self.writes();
        writes < super::MAX_SEALED_OPS && bytes.saturating_add(payload) <= super::MAX_SEALED_BYTES
    }
    /// Whether the writes since the last compaction have used three quarters
    /// of their bound.
    pub(crate) fn due(&self) -> bool {
        let (writes, bytes) = self.writes();
        writes >= super::MAX_SEALED_OPS / 4 * 3 || bytes >= super::MAX_SEALED_BYTES / 4 * 3
    }
    pub(crate) fn iter(&self) -> impl Iterator<Item = &collab_types::SignedOp> {
        self.chunks.iter().flat_map(|chunk| chunk.ops.iter())
    }
    pub(crate) fn first(&self) -> Option<&collab_types::SignedOp> {
        self.iter().next()
    }
    /// The write admitted last.
    pub(crate) fn last(&self) -> Option<&collab_types::SignedOp> {
        self.chunks.last()?.ops.last()
    }
    pub(crate) fn to_vec(&self) -> Vec<collab_types::SignedOp> {
        self.iter().cloned().collect()
    }
    /// Whether any write held was sealed before reader sets
    /// ([`collab_types::sealed_before_reader_sets`]): a key holder seals its content again under
    /// the document's own scope, and a compaction is due for it.
    pub(crate) fn holds_before_reader_sets(&self) -> bool {
        self.before_reader_sets
    }
    /// `ops` as a history, `before_reader_sets` deciding of each write whether it was sealed
    /// before reader sets: taken once, as the writes join.
    pub(crate) fn of(
        ops: Vec<collab_types::SignedOp>,
        before_reader_sets: impl Fn(&collab_types::SignedOp) -> bool,
    ) -> Self {
        let mut log = Self::default();
        for op in ops {
            let before = before_reader_sets(&op);
            log.push(op, before);
        }
        log
    }
    pub(crate) fn push(&mut self, op: collab_types::SignedOp, before_reader_sets: bool) {
        self.len = self.len.saturating_add(1);
        self.before_reader_sets |= before_reader_sets;
        self.bytes = self.bytes.saturating_add(op.payload.len());
        // Only a compaction leads a history, and only its segments follow it.
        if op.kind == collab_types::OpKind::Compaction && self.set.0 == self.len.saturating_sub(1) {
            self.set = (self.len, self.set.1.saturating_add(op.payload.len()));
        }
        match self.chunks.last_mut() {
            Some(chunk) if chunk.ops.len() < SEALED_CHUNK => {
                let chunk = Arc::make_mut(chunk);
                chunk.encoded = OnceLock::new();
                chunk.digest = OnceLock::new();
                chunk.ops.push(op);
            }
            _ => self.chunks.push(Arc::new(SealedChunk {
                ops: vec![op],
                encoded: OnceLock::new(),
                digest: OnceLock::new(),
            })),
        }
    }
    /// Writes one part of the runs a record keeps beside its sealed history holds.
    pub(super) const BESIDE_PART: usize = 64;

    /// The head of a document's entry of the durable sealed histories, `(route, count)` as
    /// postcard writes it. A restore tells the writes after it apart by what they are
    /// ([`super::sealed_history::restore`]): writes sealed before reader sets ahead of a
    /// compaction sealed since.
    pub(super) fn head_of(route: &Route, count: usize) -> Result<Vec<u8>, String> {
        postcard::to_allocvec(&(route, count)).map_err(err)
    }

    /// `ops` in parts of [`Self::BESIDE_PART`] writes each, encoded: the writes past the parts a
    /// run already holds.
    pub(super) fn encoded(ops: &[collab_types::SignedOp]) -> Result<Vec<Arc<[u8]>>, String> {
        ops.chunks(Self::BESIDE_PART)
            .map(|chunk| {
                let mut encoded = Vec::new();
                for op in chunk {
                    encoded = postcard::to_extend(op, encoded).map_err(err)?;
                }
                Ok(encoded.into())
            })
            .collect()
    }

    /// The whole parts of `ops` past `covered`, encoded: what a run gained since its last part.
    pub(super) fn encoded_whole(
        ops: &[collab_types::SignedOp],
        covered: usize,
    ) -> Result<Vec<Arc<[u8]>>, String> {
        let whole = (ops.len() / Self::BESIDE_PART).saturating_mul(Self::BESIDE_PART);
        if whole <= covered {
            return Ok(Vec::new());
        }
        Self::encoded(ops.get(covered..whole).unwrap_or_default())
    }

    /// The lengths and digests of [`Self::encoded`]'s parts.
    pub(super) fn digests(
        ops: &[collab_types::SignedOp],
    ) -> Result<Vec<super::StretchDigest>, String> {
        Self::encoded(ops).map(|parts| {
            parts
                .iter()
                .map(|part| {
                    (
                        u64::try_from(part.len()).unwrap_or(u64::MAX),
                        *blake3::hash(part).as_bytes(),
                    )
                })
                .collect()
        })
    }

    /// Append the parts of the writes held to `parts`.
    fn append_encoded(&self, parts: &mut Vec<Arc<[u8]>>) -> Result<(), String> {
        for chunk in &self.chunks {
            if let Some(encoded) = chunk.encoded.get() {
                parts.push(Arc::clone(encoded));
                continue;
            }
            let mut encoded = Vec::new();
            for op in &chunk.ops {
                encoded = postcard::to_extend(op, encoded).map_err(err)?;
            }
            let _ = chunk.digest.set((
                u64::try_from(encoded.len()).unwrap_or(u64::MAX),
                *blake3::hash(&encoded).as_bytes(),
            ));
            parts.push(Arc::clone(chunk.encoded.get_or_init(|| encoded.into())));
        }
        Ok(())
    }

    /// Append the lengths and digests of the writes held to `digests`.
    fn append_digests(&self, digests: &mut Vec<super::StretchDigest>) -> Result<(), String> {
        for chunk in &self.chunks {
            if let Some(stretch) = chunk.digest.get() {
                digests.push(*stretch);
                continue;
            }
            let mut encoded = Vec::new();
            for op in &chunk.ops {
                encoded = postcard::to_extend(op, encoded).map_err(err)?;
            }
            let stretch = (
                u64::try_from(encoded.len()).unwrap_or(u64::MAX),
                *blake3::hash(&encoded).as_bytes(),
            );
            let _ = chunk.digest.set(stretch);
            digests.push(stretch);
        }
        Ok(())
    }

    /// The lengths and digests of [`Self::encode_parts`], taken without keeping the parts: a
    /// session that stores nothing hashes its records' histories instead of holding a second
    /// copy of every one.
    pub(super) fn digested_parts(
        &self,
        route: &Route,
    ) -> Result<Vec<super::StretchDigest>, String> {
        let head = Self::head_of(route, self.len)?;
        let mut digests = vec![(
            u64::try_from(head.len()).unwrap_or(u64::MAX),
            *blake3::hash(&head).as_bytes(),
        )];
        self.append_digests(&mut digests)?;
        Ok(digests)
    }

    /// What `postcard` makes of `(route, every write held)`, in parts: the route and count, then
    /// each chunk, encoded once per state of it and the same allocation while it lasts. A write
    /// changes the last chunk alone.
    pub(super) fn encode_parts(&self, route: &Route) -> Result<Vec<Arc<[u8]>>, String> {
        let mut parts: Vec<Arc<[u8]>> = vec![Self::head_of(route, self.len)?.into()];
        self.append_encoded(&mut parts)?;
        Ok(parts)
    }
}

impl<'a> IntoIterator for &'a SealedLog {
    type Item = &'a collab_types::SignedOp;
    type IntoIter = Box<dyn Iterator<Item = &'a collab_types::SignedOp> + 'a>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}
/// A record as a peer keeps it: shared between copies of the peer until one
/// changes it, with its durable encoding made at most once per state of it.
/// Mutable access (`DerefMut`) detaches a shared copy and drops the
/// encoding, so no change outlives a stale one.
pub(super) struct StoredDocument {
    document: Arc<PeerDocument>,
    encoded: Arc<OnceLock<EncodedDocument>>,
    /// The lengths and digests of this record's part of a durable encoding, once asked: what
    /// [`StatePeer::durable_hash`] folds in, kept instead of the part itself, so a session that
    /// stores nothing holds one copy of each record, not two.
    digests: Arc<OnceLock<Vec<super::StretchDigest>>>,
}
/// A record's part of a durable peer encoding.
pub(super) struct EncodedDocument {
    pub(super) route: Route,
    /// Its `DurableDocument`, in stretches.
    pub(super) document: Vec<super::durable::Piece>,
    /// Its `(Route, Vec<SignedOp>)` sealed history entry, when it holds
    /// sealed writes, in parts ([`SealedLog::encode_parts`]).
    pub(super) sealed: Option<Vec<Arc<[u8]>>>,
}
impl Clone for StoredDocument {
    fn clone(&self) -> Self {
        Self {
            document: Arc::clone(&self.document),
            encoded: Arc::clone(&self.encoded),
            digests: Arc::clone(&self.digests),
        }
    }
}
impl From<PeerDocument> for StoredDocument {
    fn from(document: PeerDocument) -> Self {
        Self {
            document: Arc::new(document),
            encoded: Arc::default(),
            digests: Arc::default(),
        }
    }
}
impl std::ops::Deref for StoredDocument {
    type Target = PeerDocument;
    fn deref(&self) -> &PeerDocument {
        &self.document
    }
}
impl std::ops::DerefMut for StoredDocument {
    fn deref_mut(&mut self) -> &mut PeerDocument {
        self.encoded = Arc::default();
        self.digests = Arc::default();
        Arc::make_mut(&mut self.document)
    }
}
impl StoredDocument {
    /// Whether `a` and `b` are copies of one record state no copy changed.
    pub(super) fn ptr_eq(a: &Self, b: &Self) -> bool {
        Arc::ptr_eq(&a.document, &b.document)
    }
    /// Whether `a` and `b` are copies of one document state whose durable part
    /// nothing changed either: what is made of a document's part is made again
    /// for one that is not.
    pub(super) fn same(a: &Self, b: &Self) -> bool {
        Self::ptr_eq(a, b)
            && Arc::ptr_eq(&a.encoded, &b.encoded)
            && Arc::ptr_eq(&a.digests, &b.digests)
    }
    /// Install the sealed history a restore validated for this record, which
    /// the restore holds alone.
    pub(super) fn restore_sealed(
        &mut self,
        sealed: SealedLog,
        resealed: Arc<[collab_types::SignedOp]>,
        checkpoint_writes: Arc<[collab_types::SignedOp]>,
    ) -> Result<(), String> {
        self.encoded = Arc::default();
        self.digests = Arc::default();
        let document = Arc::get_mut(&mut self.document).ok_or("restored record is shared")?;
        document.sealed = sealed;
        document.resealed = resealed;
        document.checkpoint_writes = checkpoint_writes;
        document.beside = Beside::default();
        document.extend_beside()
    }
    /// The record's durable encoding as `encode` makes it for `route`,
    /// made once per state of the record.
    pub(super) fn encoded(
        &self,
        route: &Route,
        encode: impl FnOnce() -> Result<EncodedDocument, String>,
    ) -> Result<&EncodedDocument, String> {
        if let Some(encoded) = self.encoded.get() {
            return Ok(encoded);
        }
        let encoded = encode()?;
        debug_assert_eq!(&encoded.route, route);
        Ok(self.encoded.get_or_init(|| encoded))
    }

    /// The lengths and digests of the record's part of a durable encoding, as `digest` takes
    /// them for `route`: made once per state of the record, and no part kept.
    pub(super) fn digests(
        &self,
        digest: impl FnOnce() -> Result<Vec<super::StretchDigest>, String>,
    ) -> Result<&[super::StretchDigest], String> {
        if let Some(digests) = self.digests.get() {
            return Ok(digests);
        }
        let digests = digest()?;
        Ok(self.digests.get_or_init(|| digests))
    }

    /// The bytes a kept durable part holds, for accounting in tests.
    #[cfg(test)]
    pub(crate) fn encoded_bytes(&self) -> usize {
        self.encoded.get().map_or(0, |encoded| {
            encoded
                .document
                .iter()
                .map(|piece| match piece {
                    super::durable::Piece::Part(part) => part.len(),
                    super::durable::Piece::Since(runs) => runs.iter().map(|run| run.len()).sum(),
                    super::durable::Piece::Digested(..) => 0,
                })
                .sum()
        })
    }
}

impl Clone for PeerDocument {
    fn clone(&self) -> Self {
        Self {
            doc: self.doc.clone(),
            channel: self.channel.clone(),
            encryption_required: self.encryption_required,
            covered: self.covered.clone(),
            covered_snapshot: self.covered_snapshot.clone(),
            sealed: self.sealed.clone(),
            resealed: std::sync::Arc::clone(&self.resealed),
            checkpoint_writes: std::sync::Arc::clone(&self.checkpoint_writes),
            beside: self.beside.clone(),
            quarantine: self.quarantine.clone(),
        }
    }
}

pub(super) struct PeerCore {
    pub(super) workspace: String,
    /// The workspace owner's user root: every device it certifies may write as the owner.
    pub(super) owner: [u8; 32],
    /// The device this replica was made on or joined through. A device on
    /// an operating system Tilo does not control is held to the foreign
    /// bound in the workspace, except this one: a workspace made on such a device is
    /// administered from it.
    pub(super) origin: [u8; 32],
    pub(super) certificates: Shared<BTreeMap<[u8; 32], VerifiedCertificate>>,
    /// The devices placed for records of this workspace alone, each by the
    /// certificate it proved itself with
    /// ([`tilo_user_identity::DeviceCapabilities::records`]). None of them is
    /// in [`Self::certificates`], the workspace's roster or any list of its
    /// devices; what each may write and read is its certificate's alone.
    pub(super) placed_devices: Shared<BTreeMap<[u8; 32], VerifiedCertificate>>,
    pub(super) revocations: RevocationList,
    pub(super) receipts: Shared<BTreeMap<String, Vec<u8>>>,
    pub(super) workspace_doc: Option<CachedDocument>,
    pub(super) documents: super::documents::Documents,
    pub(super) pending: VecDeque<([u8; 32], NeighbourMsg, bool)>,
    pub(super) pending_bytes: usize,
    pub(super) exact_admissions: ExactAdmissions,
    pub(super) exact_selected: bool,
    /// The devices whose keys this copy's authorization may approve, read once for the frames
    /// that follow: walking every certificate of a workspace of hundreds for each frame cost
    /// it the size of its member list for every one of them.
    pub(super) approved: Shared<std::sync::Mutex<Option<Approving>>>,
    /// The base of the governance's history and the bytes it holds, once read: what each
    /// governance change weighs what was written since against ([`StatePeer::compaction_due`]),
    /// a change whose size grows with the workspace's records, built again by no write.
    pub(super) base_weight: Shared<std::sync::Mutex<Option<(automerge::ChangeHash, usize)>>>,
}
impl Clone for PeerCore {
    fn clone(&self) -> Self {
        Self {
            workspace: self.workspace.clone(),
            owner: self.owner,
            origin: self.origin,
            certificates: self.certificates.clone(),
            placed_devices: self.placed_devices.clone(),
            revocations: self.revocations.clone(),
            receipts: self.receipts.clone(),
            workspace_doc: self.workspace_doc.clone(),
            documents: self.documents.clone(),
            pending: self.pending.clone(),
            pending_bytes: self.pending_bytes,
            exact_admissions: self.exact_admissions.clone(),
            exact_selected: self.exact_selected,
            approved: self.approved.clone(),
            base_weight: self.base_weight.clone(),
        }
    }
}

/// The devices [`PeerCore::approving_devices`] read as able to contribute a grant, and the
/// authorization they were read on ([`StatePeer::approved_keys`]).
pub(super) struct Approving {
    workspace: String,
    governance: Option<CachedDocument>,
    certificates: Shared<BTreeMap<[u8; 32], VerifiedCertificate>>,
    revocations: Vec<tilo_user_identity::RevocationEntry>,
    devices: Arc<Vec<[u8; 32]>>,
}

impl Approving {
    /// Whether `core` holds the authorization this was read on: a change to what it read
    /// detaches the copy it is kept with.
    fn still_holds(&self, core: &PeerCore) -> bool {
        self.workspace == core.workspace
            && match (&self.governance, &core.workspace_doc) {
                (None, None) => true,
                (Some(read), Some(now)) => CachedDocument::same_state(read, now),
                _ => false,
            }
            && Shared::ptr_eq(&self.certificates, &core.certificates)
            && self.revocations == core.revocations_list()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CertificateLookupError {
    Missing,
    Validity(tilo_user_identity::DeviceCertError),
    Revoked,
    /// The device reaches another workspace alone
    /// ([`tilo_user_identity::DeviceCapabilities::workspace`]).
    OtherWorkspace,
}
impl std::fmt::Display for CertificateLookupError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => formatter.write_str("certified identity missing"),
            Self::Validity(error) => error.fmt(formatter),
            Self::Revoked => formatter.write_str("device revoked"),
            Self::OtherWorkspace => formatter.write_str("device reaches another workspace alone"),
        }
    }
}
impl PeerCore {
    /// The devices whose keys this copy's authorization approves, or may: each with a
    /// certificate naming an agent reaching this workspace, or a delegation its person's root
    /// signed. Every other device contributes no grant, whatever the time, so a workspace of
    /// hundreds is walked for its agents alone, once, however many frames it decides
    /// ([`StatePeer::approved_keys`]).
    pub(super) fn approving_devices(&self) -> Arc<Vec<[u8; 32]>> {
        let read = self.approved.lock_recover();
        if let Some(held) = read.as_ref()
            && held.still_holds(self)
        {
            return Arc::clone(&held.devices);
        }
        drop(read);
        let doc = self.workspace_doc.as_ref();
        let devices = self
            .certificates
            .iter()
            .filter(|(device, certificate)| {
                let agent = certificate
                    .capabilities
                    .agent
                    .as_ref()
                    .is_some_and(|scope| scope.reaches(&self.workspace));
                let delegated = doc
                    .and_then(|doc| doc.identities().get(&hex::encode(device)))
                    .is_some_and(|row| row.as_ref().is_ok_and(|row| row.delegate.is_some()));
                agent || delegated
            })
            .map(|(device, _)| *device)
            .collect::<Vec<_>>();
        let devices = Arc::new(devices);
        *self.approved.lock_recover() = Some(Approving {
            workspace: self.workspace.clone(),
            governance: self.workspace_doc.clone(),
            certificates: self.certificates.clone(),
            revocations: self.revocations_list(),
            devices: Arc::clone(&devices),
        });
        devices
    }

    /// The revocations this copy holds, by the device they revoke.
    pub(super) fn revocations_list(&self) -> Vec<tilo_user_identity::RevocationEntry> {
        let mut entries = self.revocations.iter().cloned().collect::<Vec<_>>();
        entries.sort_by_key(|entry| entry.revoked_device_public_key);
        entries
    }

    pub(super) fn certificate_typed(
        &self,
        source: &[u8; 32],
        now: SystemTime,
    ) -> Result<&DeviceCert, CertificateLookupError> {
        let certificate = self.certificate_held(source, now)?;
        if self
            .revocations
            .is_revoked(&certificate.user_public_key, source)
        {
            return Err(CertificateLookupError::Revoked);
        }
        Ok(certificate)
    }

    /// The certificate of `source`, a device placed for records of this
    /// workspace, and those records: valid at `now`, neither it nor the
    /// host's certificate that issued it (or the device that signed that
    /// host's placement grant) revoked by its person's root.
    pub(super) fn placed_certificate(
        &self,
        source: &[u8; 32],
        now: SystemTime,
    ) -> Result<(&DeviceCert, &tilo_user_identity::PlacedRecords), CertificateLookupError> {
        let certificate = self
            .placed_devices
            .get(source)
            .ok_or(CertificateLookupError::Missing)?
            .current_typed(now_ns(now))
            .map_err(CertificateLookupError::Validity)?;
        let records = certificate
            .capabilities
            .placed_in(&self.workspace)
            .ok_or(CertificateLookupError::OtherWorkspace)?;
        // Its own revocation, its host's, and that of the device that signed its host's grant,
        // whenever each was revoked: nothing a host placed outlives the host.
        if self.revocations.refuses(certificate) {
            return Err(CertificateLookupError::Revoked);
        }
        Ok((certificate, records))
    }

    /// [`Self::certificate_typed`] of a device whether or not its person
    /// removed it since: the certificate a write of its history is decided
    /// with ([`crate::removals`]). Never an answer to what the device may do
    /// now.
    ///
    /// A device its person's root confined to one workspace (a workspace's
    /// VM) holds no certificate in any other: every read, write, action and
    /// key this workspace would give it asks this, so it is refused here
    /// whatever its person may do.
    pub(super) fn certificate_held(
        &self,
        source: &[u8; 32],
        now: SystemTime,
    ) -> Result<&DeviceCert, CertificateLookupError> {
        let certificate = self
            .certificates
            .get(source)
            .ok_or(CertificateLookupError::Missing)?
            .current_typed(now_ns(now))
            .map_err(CertificateLookupError::Validity)?;
        if !certificate.capabilities.reaches_workspace(&self.workspace) {
            return Err(CertificateLookupError::OtherWorkspace);
        }
        // A device placed for records is no member's device, whatever roster lists it: it is
        // decided by its certificate alone ([`Self::placed_certificate`]).
        if certificate.capabilities.records.is_some() {
            return Err(CertificateLookupError::Missing);
        }
        Ok(certificate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TransportOrigin;
    use ed25519_dalek::SigningKey;
    #[test]
    fn typed_certificate_lookup_uses_real_current_roster() {
        let (mut peer, _, _, member, now) = crate::admission_tests::seeded();
        let source = member.device_public_key;
        assert_eq!(peer.core.certificate_typed(&source, now).unwrap(), &member);
        assert_eq!(
            peer.core.certificate_typed(&[77; 32], now),
            Err(CertificateLookupError::Missing)
        );
        let mut entry = tilo_user_identity::RevocationEntry {
            user_public_key: member.user_public_key,
            revoked_device_public_key: source,
            revoked_at_ns: 1,
            reason: tilo_user_identity::RevocationReason::Compromised,
            signature: [0; 64],
        };
        tilo_user_identity::sign_revocation_entry(&mut entry, &SigningKey::from_bytes(&[1; 32]))
            .unwrap();
        peer.receive_from(
            TransportOrigin::ServerDelta(peer.owner_certificates()[0].device_public_key),
            NeighbourMsg::IdentityHello {
                protocol: neighbour_wire::PEER_PROTOCOL_VERSION,
                cert: Box::new(peer.owner_certificates()[0].clone()),
                revocations: vec![entry],
            },
            now,
        )
        .unwrap();
        assert_eq!(
            peer.core.certificate_typed(&source, now),
            Err(CertificateLookupError::Revoked)
        );
    }

    /// A copy of a long sealed history shares its chunks; a write to the
    /// copy copies only the chunk it joins, and both read in order.
    #[test]
    fn a_sealed_log_copy_shares_its_chunks_and_keeps_order() {
        let op = |seq: u64| {
            collab_types::SignedOp::new_unsigned(
                vec![0; 10],
                collab_types::ArtifactId::new(),
                collab_types::Ed25519PublicKey::from_bytes([1; 32]),
                collab_types::AttestationId::new(),
                collab_types::OpKind::Change,
                web_time::SystemTime::UNIX_EPOCH,
                seq,
            )
        };
        let log = SealedLog::of((1..=200).map(op).collect::<Vec<_>>(), |_| false);
        let mut copy = log.clone();
        copy.push(op(201), false);
        let shared = log
            .chunks
            .iter()
            .zip(&copy.chunks)
            .filter(|(a, b)| std::sync::Arc::ptr_eq(a, b))
            .count();
        assert_eq!(
            shared,
            log.chunks.len() - 1,
            "only the last chunk is copied"
        );
        assert_eq!((log.len(), copy.len()), (200, 201));
        assert_eq!((log.bytes(), copy.bytes()), (2000, 2010));
        let seqs: Vec<u64> = copy.iter().map(|op| op.seq).collect();
        assert_eq!(seqs, (1..=201).collect::<Vec<_>>());
    }
}
