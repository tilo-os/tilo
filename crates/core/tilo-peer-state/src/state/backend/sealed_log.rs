//! A record's sealed writes in admission order.
//!
//! Every admission decides in a copy of the state, and a busy record's history holds thousands of
//! writes: it is kept in shared chunks, so a copy costs a pointer per chunk and a write copies at
//! most the chunk it joins, not the whole history.
//!
//! A full chunk is settled: no write joins it again, so it is kept as its encoding alone, the
//! bytes the durable copy of the history stores and shares, with what tells each of its writes
//! apart ([`Written`]). A write of it is decoded when it is read. Only the chunk writes still join
//! holds its writes decoded: a write held decoded costs several times its encoding, and a history
//! held both ways cost a record's every write twice over for as long as it was held.
use super::super::{Route, StretchDigest, err};
use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

/// Writes one shared chunk of a [`SealedLog`] holds.
const SEALED_CHUNK: usize = 64;

/// A record's sealed writes in admission order ([`self`]).
#[derive(Clone, Default)]
pub(crate) struct SealedLog {
    /// The chunks in order, every one but the last settled.
    chunks: Vec<Arc<SealedChunk>>,
    /// The write admitted first, decoded: what leads the history is read on every write.
    first: Option<Arc<collab_types::SignedOp>>,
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
    /// Whether any write it holds is sealed under the document's own content key: kept as the
    /// writes join, as [`Self::before_reader_sets`] is.
    document_keys: bool,
}

/// What tells a write of a sealed history apart from every other: its writer, its sequence, its
/// kind, the artifact it writes and its signature. Kept for each write of a settled chunk, whose writes are otherwise
/// held only as their encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Written {
    pub(crate) author: [u8; 32],
    pub(crate) seq: u64,
    pub(crate) kind: collab_types::OpKind,
    pub(crate) artifact: collab_types::ArtifactId,
    pub(crate) signature: collab_types::crypto::Signature,
}

impl Written {
    pub(crate) fn of(op: &collab_types::SignedOp) -> Self {
        Self {
            author: *op.author.as_bytes(),
            seq: op.seq,
            kind: op.kind,
            artifact: op.artifact,
            signature: op.signature,
        }
    }
}

/// A full chunk often has one author writing one artifact. In that case the signatures
/// already in its immutable encoding and the sequence numbers distinguish its writes.
/// Mixed chunks keep the full descriptions.
enum Index {
    Same {
        author: [u8; 32],
        artifact: collab_types::ArtifactId,
        kind: collab_types::OpKind,
        entries: Box<[(u64, usize)]>,
    },
    Mixed(Box<[Written]>),
}

impl Index {
    #[expect(
        clippy::expect_used,
        reason = "each offset was verified against this immutable encoding when it was indexed"
    )]
    fn iter<'a>(&'a self, encoded: &'a [u8]) -> Box<dyn Iterator<Item = Written> + 'a> {
        match self {
            Self::Mixed(written) => Box::new(written.iter().copied()),
            Self::Same {
                author,
                artifact,
                kind,
                entries,
            } => Box::new(entries.iter().map(move |&(seq, offset)| {
                let signature = encoded
                    .get(offset..)
                    .and_then(|tail| tail.first_chunk())
                    .expect("a settled signature is present in its encoding");
                Written {
                    author: *author,
                    artifact: *artifact,
                    kind: *kind,
                    seq,
                    signature: collab_types::crypto::Signature(*signature),
                }
            })),
        }
    }
}

struct Encoding {
    bytes: Arc<[u8]>,
    // Built only for a full chunk. An open tail is read from its operations.
    index: Option<Arc<Index>>,
}

impl Encoding {
    fn of(ops: &[Arc<collab_types::SignedOp>]) -> Result<Self, String> {
        let common = ops.first().filter(|first| {
            ops.len() == SEALED_CHUNK
                && ops.iter().all(|op| {
                    (op.author, op.artifact, op.kind) == (first.author, first.artifact, first.kind)
                })
        });
        let mut entries = Vec::new();
        let bytes = encode_indexed(ops.iter().map(|op| &**op), |op, bytes| {
            // SignedOp ends in its raw signature today. Verify that for each write as
            // encoded, so even a different wire layout can use the full index below.
            if common.is_some()
                && let Some(prefix) = bytes.strip_suffix(op.signature.0.as_slice())
            {
                entries.push((op.seq, prefix.len()));
            }
        })?;
        let index = if ops.len() != SEALED_CHUNK {
            None
        } else if let Some(first) = common
            && entries.len() == ops.len()
        {
            Some(Index::Same {
                author: *first.author.as_bytes(),
                artifact: first.artifact,
                kind: first.kind,
                entries: entries.into(),
            })
        } else {
            Some(Index::Mixed(ops.iter().map(|op| Written::of(op)).collect()))
        };
        Ok(Self {
            bytes: bytes.into(),
            index: index.map(Arc::new),
        })
    }
}

enum SealedChunk {
    /// The last chunk, which writes still join: its writes as they are, each shared with every
    /// copy of the log, so a write joining a chunk a copy also holds copies none of the others.
    Open {
        ops: Vec<Arc<collab_types::SignedOp>>,
        /// The concatenated postcard encoding of `ops`, once asked for.
        encoded: OnceLock<Encoding>,
        /// The length and digest of that encoding, once asked for: what a durable hash folds
        /// in, taken without keeping the bytes.
        digest: OnceLock<StretchDigest>,
    },
    /// A full chunk: its writes as their concatenated postcard encoding, and what tells each
    /// apart.
    Settled {
        encoded: Arc<[u8]>,
        digest: StretchDigest,
        written: Arc<Index>,
    },
}

impl Clone for SealedChunk {
    /// A copy is only ever made to be changed, which only the open chunk is: it starts
    /// unencoded.
    fn clone(&self) -> Self {
        match self {
            Self::Open { ops, .. } => Self::open(ops.clone()),
            Self::Settled {
                encoded,
                digest,
                written,
            } => Self::Settled {
                encoded: Arc::clone(encoded),
                digest: *digest,
                written: written.clone(),
            },
        }
    }
}

/// The concatenated postcard encoding of `ops`.
fn encode<'a>(
    ops: impl IntoIterator<Item = &'a collab_types::SignedOp>,
) -> Result<Vec<u8>, String> {
    encode_indexed(ops, |_, _| {})
}

fn encode_indexed<'a>(
    ops: impl IntoIterator<Item = &'a collab_types::SignedOp>,
    mut index: impl FnMut(&collab_types::SignedOp, &[u8]),
) -> Result<Vec<u8>, String> {
    let mut encoded = Vec::new();
    for op in ops {
        encoded = postcard::to_extend(op, encoded).map_err(err)?;
        index(op, &encoded);
    }
    Ok(encoded)
}

/// The length and digest of `bytes`.
fn digest_of(bytes: &[u8]) -> StretchDigest {
    (
        u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        *blake3::hash(bytes).as_bytes(),
    )
}

impl SealedChunk {
    fn open(ops: Vec<Arc<collab_types::SignedOp>>) -> Self {
        Self::Open {
            ops,
            encoded: OnceLock::new(),
            digest: OnceLock::new(),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Open { ops, .. } => ops.len(),
            Self::Settled { .. } => SEALED_CHUNK,
        }
    }

    /// This chunk settled: kept as its encoding, the one a durable copy took already when it
    /// did. A chunk whose writes do not encode stays open, and the durable copy refuses it.
    fn settled(&self) -> Option<Self> {
        let Self::Open {
            ops,
            encoded,
            digest,
        } = self
        else {
            return None;
        };
        let encoding = if let Some(encoding) = encoded.get() {
            encoding
        } else {
            let made = Encoding::of(ops).ok()?;
            encoded.get_or_init(|| made)
        };
        Some(Self::Settled {
            digest: digest
                .get()
                .copied()
                .unwrap_or_else(|| digest_of(&encoding.bytes)),
            encoded: Arc::clone(&encoding.bytes),
            written: encoding.index.clone()?,
        })
    }

    /// The writes, decoded where the chunk keeps them encoded.
    fn ops(&self) -> ChunkOps<'_> {
        match self {
            Self::Open { ops, .. } => ChunkOps::Open(ops.iter()),
            Self::Settled { encoded, .. } => ChunkOps::Settled(encoded),
        }
    }

    /// What tells each write apart.
    fn written(&self) -> Box<dyn Iterator<Item = Written> + '_> {
        match self {
            Self::Open { ops, .. } => Box::new(ops.iter().map(|op| Written::of(op))),
            Self::Settled {
                encoded, written, ..
            } => written.iter(encoded),
        }
    }

    /// The chunk's encoding, made once per state of it.
    fn encoded(&self) -> Result<Arc<[u8]>, String> {
        match self {
            Self::Settled { encoded, .. } => Ok(Arc::clone(encoded)),
            Self::Open {
                ops,
                encoded,
                digest,
            } => {
                if let Some(encoded) = encoded.get() {
                    return Ok(Arc::clone(&encoded.bytes));
                }
                let made = Encoding::of(ops)?;
                let _ = digest.set(digest_of(&made.bytes));
                Ok(Arc::clone(&encoded.get_or_init(|| made).bytes))
            }
        }
    }

    /// The length and digest of the chunk's encoding, taken without keeping the bytes.
    fn digest(&self) -> Result<StretchDigest, String> {
        match self {
            Self::Settled { digest, .. } => Ok(*digest),
            Self::Open { ops, digest, .. } => {
                if let Some(stretch) = digest.get() {
                    return Ok(*stretch);
                }
                let stretch = digest_of(&encode(ops.iter().map(|op| &**op))?);
                let _ = digest.set(stretch);
                Ok(stretch)
            }
        }
    }
}

/// The writes of one chunk in order: borrowed from an open one, decoded from a settled one.
enum ChunkOps<'a> {
    Open(std::slice::Iter<'a, Arc<collab_types::SignedOp>>),
    Settled(&'a [u8]),
}

impl<'a> Iterator for ChunkOps<'a> {
    type Item = Cow<'a, collab_types::SignedOp>;

    #[expect(
        clippy::panic,
        reason = "a settled chunk holds the bytes this log encoded itself: a write of them that \
                  no longer decodes is memory gone bad, and no read of the history can go on"
    )]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Open(ops) => ops.next().map(|op| Cow::Borrowed(&**op)),
            Self::Settled(rest) => {
                if rest.is_empty() {
                    return None;
                }
                let (op, after) = postcard::take_from_bytes::<collab_types::SignedOp>(rest)
                    .unwrap_or_else(|error| {
                        panic!("a settled chunk of a sealed history does not decode: {error}")
                    });
                *rest = after;
                Some(Cow::Owned(op))
            }
        }
    }
}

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
        super::super::sealed_within_bounds(self.set, self.writes())
    }
    /// Whether a write of `payload` bytes after the history keeps it within
    /// its bounds.
    pub(crate) fn takes(&self, payload: usize) -> bool {
        let (writes, bytes) = self.writes();
        writes < super::super::MAX_SEALED_OPS
            && bytes.saturating_add(payload) <= super::super::MAX_SEALED_BYTES
    }
    /// Whether the writes since the last compaction have used three quarters
    /// of their bound.
    pub(crate) fn due(&self) -> bool {
        let (writes, bytes) = self.writes();
        writes >= super::super::MAX_SEALED_OPS / 4 * 3
            || bytes >= super::super::MAX_SEALED_BYTES / 4 * 3
    }
    /// The writes in order, those of settled chunks decoded as they are read.
    pub(crate) fn iter(&self) -> impl Iterator<Item = Cow<'_, collab_types::SignedOp>> {
        self.chunks.iter().flat_map(|chunk| chunk.ops())
    }
    /// The writes from the `from`th on, in order: the settled chunks before it are skipped
    /// without decoding them.
    pub(crate) fn iter_from(
        &self,
        from: usize,
    ) -> impl Iterator<Item = Cow<'_, collab_types::SignedOp>> {
        let mut skipped = 0usize;
        let mut chunks = self.chunks.iter().peekable();
        while let Some(chunk) = chunks.next_if(|chunk| skipped.saturating_add(chunk.len()) <= from)
        {
            skipped = skipped.saturating_add(chunk.len());
        }
        chunks
            .flat_map(|chunk| chunk.ops())
            .skip(from.saturating_sub(skipped))
    }
    /// The `index`th write, decoded from its chunk alone.
    pub(crate) fn get(&self, index: usize) -> Option<Cow<'_, collab_types::SignedOp>> {
        self.iter_from(index).next()
    }
    /// What tells each write apart, in order, read without decoding any.
    pub(crate) fn written(&self) -> impl Iterator<Item = Written> + '_ {
        self.chunks.iter().flat_map(|chunk| chunk.written())
    }
    pub(crate) fn first(&self) -> Option<&collab_types::SignedOp> {
        self.first.as_deref()
    }
    /// The write admitted last.
    pub(crate) fn last(&self) -> Option<&collab_types::SignedOp> {
        match &**self.chunks.last()? {
            SealedChunk::Open { ops, .. } => ops.last().map(|op| &**op),
            SealedChunk::Settled { .. } => None,
        }
    }
    pub(crate) fn to_vec(&self) -> Vec<collab_types::SignedOp> {
        self.iter().map(Cow::into_owned).collect()
    }
    /// Whether the history holds `envelope`, this exact write.
    pub(crate) fn holds(&self, envelope: &collab_types::SignedOp) -> bool {
        self.written()
            .enumerate()
            .filter(|(_, written)| written.signature == envelope.signature)
            .any(|(at, _)| self.get(at).is_some_and(|held| *held == *envelope))
    }
    /// Whether any write held was sealed before reader sets
    /// ([`collab_types::sealed_before_reader_sets`]): a key holder seals its content again under
    /// the document's own scope, and a compaction is due for it.
    pub(crate) fn holds_before_reader_sets(&self) -> bool {
        self.before_reader_sets
    }
    /// Whether any write held is sealed under the document's own content key.
    pub(crate) fn holds_document_keys(&self) -> bool {
        self.document_keys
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
        self.document_keys |= op.encryption.is_some_and(|metadata| {
            matches!(
                metadata.scheme,
                collab_types::EncryptionScheme::DocumentContentKey { .. }
            )
        });
        self.bytes = self.bytes.saturating_add(op.payload.len());
        // Only a compaction leads a history, and only its segments follow it.
        if op.kind == collab_types::OpKind::Compaction && self.set.0 == self.len.saturating_sub(1) {
            self.set = (self.len, self.set.1.saturating_add(op.payload.len()));
        }
        if self.first.is_none() {
            self.first = Some(Arc::new(op.clone()));
        }
        if let Some(last) = self.chunks.last_mut() {
            if last.len() < SEALED_CHUNK
                && let SealedChunk::Open {
                    ops,
                    encoded,
                    digest,
                } = Arc::make_mut(last)
            {
                *encoded = OnceLock::new();
                *digest = OnceLock::new();
                ops.push(Arc::new(op));
                return;
            }
            // The chunk is full: no write joins it again.
            if let Some(settled) = last.settled() {
                *last = Arc::new(settled);
            }
        }
        self.chunks
            .push(Arc::new(SealedChunk::open(vec![Arc::new(op)])));
    }
    /// Writes one part of the runs a record keeps beside its sealed history holds.
    pub(in crate::state) const BESIDE_PART: usize = 64;

    /// The head of a document's entry of the durable sealed histories, `(route, count)` as
    /// postcard writes it. A restore tells the writes after it apart by what they are
    /// ([`super::super::sealed_history::restore`]): writes sealed before reader sets ahead of a
    /// compaction sealed since.
    pub(in crate::state) fn head_of(route: &Route, count: usize) -> Result<Vec<u8>, String> {
        postcard::to_allocvec(&(route, count)).map_err(err)
    }

    /// `ops` in parts of [`Self::BESIDE_PART`] writes each, encoded: the writes past the parts a
    /// run already holds.
    pub(in crate::state) fn encoded(
        ops: &[collab_types::SignedOp],
    ) -> Result<Vec<Arc<[u8]>>, String> {
        ops.chunks(Self::BESIDE_PART)
            .map(|chunk| encode(chunk).map(Arc::from))
            .collect()
    }

    /// The whole parts of `ops` past `covered`, encoded: what a run gained since its last part.
    pub(in crate::state) fn encoded_whole(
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
    pub(in crate::state) fn digests(
        ops: &[collab_types::SignedOp],
    ) -> Result<Vec<StretchDigest>, String> {
        ops.chunks(Self::BESIDE_PART)
            .map(|chunk| encode(chunk).map(|bytes| digest_of(&bytes)))
            .collect()
    }

    /// Append the parts of the writes held to `parts`.
    pub(super) fn append_encoded(&self, parts: &mut Vec<Arc<[u8]>>) -> Result<(), String> {
        for chunk in &self.chunks {
            parts.push(chunk.encoded()?);
        }
        Ok(())
    }

    /// Append the lengths and digests of the writes held to `digests`.
    pub(super) fn append_digests(&self, digests: &mut Vec<StretchDigest>) -> Result<(), String> {
        for chunk in &self.chunks {
            digests.push(chunk.digest()?);
        }
        Ok(())
    }

    /// The lengths and digests of [`Self::encode_parts`], taken without keeping the parts: a
    /// session that stores nothing hashes its records' histories instead of holding a second
    /// copy of every one.
    pub(in crate::state) fn digested_parts(
        &self,
        route: &Route,
    ) -> Result<Vec<StretchDigest>, String> {
        let mut digests = vec![digest_of(&Self::head_of(route, self.len)?)];
        self.append_digests(&mut digests)?;
        Ok(digests)
    }

    /// What `postcard` makes of `(route, every write held)`, in parts: the route and count, then
    /// each chunk, encoded once per state of it and the same allocation while it lasts. A write
    /// changes the last chunk alone.
    pub(in crate::state) fn encode_parts(&self, route: &Route) -> Result<Vec<Arc<[u8]>>, String> {
        let mut parts: Vec<Arc<[u8]>> = vec![Self::head_of(route, self.len)?.into()];
        self.append_encoded(&mut parts)?;
        Ok(parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(seq: u64) -> collab_types::SignedOp {
        collab_types::SignedOp::new_unsigned(
            vec![0; 10],
            collab_types::ArtifactId::new(),
            collab_types::Ed25519PublicKey::from_bytes([1; 32]),
            collab_types::AttestationId::new(),
            collab_types::OpKind::Change,
            web_time::SystemTime::UNIX_EPOCH,
            seq,
        )
    }

    /// A copy of a long sealed history shares its chunks; a write to the
    /// copy copies only the chunk it joins, and both read in order.
    #[test]
    fn a_sealed_log_copy_shares_its_chunks_and_keeps_order() {
        let log = SealedLog::of((1..=200).map(op).collect::<Vec<_>>(), |_| false);
        let mut copy = log.clone();
        copy.push(op(201), false);
        let shared = log
            .chunks
            .iter()
            .zip(&copy.chunks)
            .filter(|(a, b)| Arc::ptr_eq(a, b))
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

    /// The index returns the complete evidence for each write, including after a
    /// different author joins the chunk or two writes have nonconsecutive numbers.
    #[test]
    fn settled_descriptions_match_every_envelope() {
        let artifact = collab_types::ArtifactId::new();
        let mut ops: Vec<_> = (1..=u8::try_from(SEALED_CHUNK + 1).expect("fixture fits one byte"))
            .map(|n| {
                let mut write = op(u64::from(n) * 3);
                write.artifact = artifact;
                write.signature.0.fill(n);
                write.payload.resize(usize::from(n) * 7, n);
                write
            })
            .collect();
        for mixed in [false, true] {
            if mixed {
                ops[5].author = collab_types::Ed25519PublicKey::from_bytes([2; 32]);
            }
            let log = SealedLog::of(ops.clone(), |_| false);
            assert!(log.written().eq(ops.iter().map(Written::of)));
            assert!(log.holds(&ops[5]));
            let mut different = ops[5].clone();
            different.payload.push(1);
            assert!(!log.holds(&different));
        }
    }

    /// A full chunk is kept as the encoding its durable copy took, the same allocation, and
    /// reads back as the writes it was: a history is held once, not decoded beside its bytes.
    #[test]
    fn a_full_chunk_is_kept_as_its_durable_encoding() {
        let ops: Vec<_> = (1..=SEALED_CHUNK as u64).map(op).collect();
        let mut log = SealedLog::of(ops.clone(), |_| false);
        let mut parts = Vec::new();
        log.append_encoded(&mut parts).unwrap();
        log.push(op(SEALED_CHUNK as u64 + 1), false);
        let SealedChunk::Settled { encoded, .. } = &*log.chunks[0] else {
            panic!("a full chunk settles once a write starts the next")
        };
        assert!(
            Arc::ptr_eq(encoded, &parts[0]),
            "the durable encoding is kept, not a second one"
        );
        assert_eq!(log.to_vec()[..SEALED_CHUNK], ops[..]);
        assert_eq!(log.get(3).unwrap().seq, 4);
        assert_eq!(
            log.iter_from(SEALED_CHUNK - 1)
                .map(|op| op.seq)
                .collect::<Vec<_>>(),
            vec![SEALED_CHUNK as u64, SEALED_CHUNK as u64 + 1]
        );
        assert_eq!(log.first().unwrap().seq, 1);
        assert_eq!(log.last().unwrap().seq, SEALED_CHUNK as u64 + 1);
        assert!(log.holds(&ops[5]));
        assert!(!log.holds(&op(1_000)));
        assert_eq!(
            log.written().map(|written| written.seq).collect::<Vec<_>>(),
            (1..=SEALED_CHUNK as u64 + 1).collect::<Vec<_>>()
        );
    }
}
