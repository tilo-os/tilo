//! Manifests: which chunks make up one file version, and their encoding.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::tier::ChunkTier;

pub const HEADER_MAGIC: [u8; 6] = *b"tilocf";
/// The manifest format this crate writes.
pub const FORMAT: u8 = 2;
const SEALED_FORMAT: u8 = 3;
/// Largest chunk any tier produces.
pub const MAX_CHUNK_LEN: u32 = 4 * 1024 * 1024;
const ENTRY: usize = 32;
const LENGTHS_PER_ENTRY: usize = ENTRY / 4;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ChunkRef {
    pub hash: [u8; 32],
    pub len: u32,
}

/// The group and epoch sealing a file version's chunks. Lengths in the
/// manifest describe clear file ranges. The content store hashes the sealed bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealedChunks {
    pub group: [u8; 16],
    pub epoch: u64,
    pub overhead: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    tier: ChunkTier,
    sealed: Option<SealedChunks>,
    chunks: Vec<ChunkRef>,
    ends: Vec<u64>,
    id: [u8; 32],
}

#[derive(Debug)]
pub enum DecodeError {
    Malformed(&'static str),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(why) => write!(f, "malformed manifest: {why}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Whether `bytes` carry a manifest header. Cheap: looks at the first entry
/// only.
pub fn is_manifest(bytes: &[u8]) -> bool {
    bytes.len().is_multiple_of(ENTRY) && begins_manifest(bytes)
}

/// Whether `bytes`, the first bytes of some content, begin a manifest of
/// either layout, sealed or clear: [`MANIFEST_PREFIX_LEN`] of them tell.
pub fn begins_manifest(bytes: &[u8]) -> bool {
    bytes.get(..HEADER_MAGIC.len()) == Some(&HEADER_MAGIC[..])
        && matches!(
            bytes.get(HEADER_MAGIC.len()),
            Some(&FORMAT | &SEALED_FORMAT)
        )
}

/// How many leading bytes [`begins_manifest`] reads.
pub const MANIFEST_PREFIX_LEN: usize = HEADER_MAGIC.len() + 1;

/// The bytes of the file whose content is `content`, as a workspace's tree names a file by the
/// hash of its manifest: the chunks the manifest lists, each read with `chunk` by its hash and
/// put together in order, or `content` itself when it is not a manifest (content kept whole).
/// `None` while a chunk is not here, or when the file is longer than `max` bytes.
pub fn whole(
    content: Vec<u8>,
    max: u64,
    chunk: impl FnMut(&[u8; 32]) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    whole_with(content, max, chunk, |_, _| None)
}

/// Assemble a file, opening sealed chunks through an authorized key holder.
pub fn whole_with(
    content: Vec<u8>,
    max: u64,
    mut chunk: impl FnMut(&[u8; 32]) -> Option<Vec<u8>>,
    mut open: impl FnMut(SealedChunks, &[u8]) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    if !is_manifest(&content) {
        return (content.len() as u64 <= max).then_some(content);
    }
    let manifest = Manifest::decode(&content).ok()?;
    if manifest.total_len() > max {
        return None;
    }
    let mut file = Vec::with_capacity(usize::try_from(manifest.total_len()).unwrap_or(0));
    for part in manifest.chunks() {
        let bytes = chunk(&part.hash)?;
        if bytes.len() as u64 != manifest.stored_len(part) {
            return None;
        }
        let bytes = match manifest.sealed() {
            Some(sealed) => open(sealed, &bytes)?,
            None => bytes,
        };
        if bytes.len() != part.len as usize {
            return None;
        }
        file.extend_from_slice(&bytes);
    }
    Some(file)
}

fn ends_of(chunks: &[ChunkRef]) -> Vec<u64> {
    let mut end = 0_u64;
    chunks
        .iter()
        .map(|c| {
            end = end.saturating_add(u64::from(c.len));
            end
        })
        .collect()
}

fn read_u64(bytes: &[u8], at: usize) -> Option<u64> {
    let raw = bytes.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(raw.try_into().ok()?))
}

impl Manifest {
    pub fn new(tier: ChunkTier, chunks: Vec<ChunkRef>) -> Self {
        Self::from_chunks(tier, chunks, None)
    }

    pub fn new_sealed(tier: ChunkTier, chunks: Vec<ChunkRef>, sealed: SealedChunks) -> Self {
        Self::from_chunks(tier, chunks, Some(sealed))
    }

    fn from_chunks(tier: ChunkTier, chunks: Vec<ChunkRef>, sealed: Option<SealedChunks>) -> Self {
        let ends = ends_of(&chunks);
        let mut m = Self {
            tier,
            sealed,
            chunks,
            ends,
            id: [0; 32],
        };
        m.id = *blake3::hash(&m.encode()).as_bytes();
        m
    }

    pub const fn tier(&self) -> ChunkTier {
        self.tier
    }

    pub const fn sealed(&self) -> Option<SealedChunks> {
        self.sealed
    }

    pub fn stored_len(&self, chunk: &ChunkRef) -> u64 {
        u64::from(chunk.len)
            .saturating_add(u64::from(self.sealed.map_or(0, |sealed| sealed.overhead)))
    }

    pub fn chunks(&self) -> &[ChunkRef] {
        &self.chunks
    }

    pub fn total_len(&self) -> u64 {
        self.ends.last().copied().unwrap_or(0)
    }

    /// The content id: BLAKE3 of [`Self::encode`].
    pub const fn id(&self) -> [u8; 32] {
        self.id
    }

    pub fn chunk_range(&self, index: usize) -> Option<Range<u64>> {
        let end = *self.ends.get(index)?;
        let start = index
            .checked_sub(1)
            .and_then(|previous| self.ends.get(previous))
            .copied()
            .unwrap_or(0);
        Some(start..end)
    }

    pub fn chunk_at(&self, offset: u64) -> Option<usize> {
        let index = self.ends.partition_point(|end| *end <= offset);
        (index < self.chunks.len()).then_some(index)
    }

    pub fn overlapping(
        &self,
        range: Range<u64>,
    ) -> impl Iterator<Item = (usize, u64, &ChunkRef)> + '_ {
        let first = self.ends.partition_point(|end| *end <= range.start);
        self.chunks
            .iter()
            .enumerate()
            .skip(first)
            .map(move |(index, chunk)| {
                let start = index
                    .checked_sub(1)
                    .and_then(|previous| self.ends.get(previous))
                    .copied()
                    .unwrap_or(0);
                (index, start, chunk)
            })
            .take_while(move |(_, start, _)| *start < range.end)
    }

    /// The position of chunk `index` in a `RangeSpecSeq` for a `GET` of the
    /// content id: 0 is the manifest itself, 1 the header entry.
    pub fn child_offset(index: usize) -> u64 {
        (index as u64).saturating_add(2)
    }

    pub fn encode(&self) -> Vec<u8> {
        let n = self.chunks.len();
        let length_entries = n.div_ceil(LENGTHS_PER_ENTRY);
        let headers = if self.sealed.is_some() { 2 } else { 1 };
        let entries = n.saturating_add(length_entries).saturating_add(headers);
        let mut out = Vec::with_capacity(entries.saturating_mul(ENTRY));
        out.extend_from_slice(&HEADER_MAGIC);
        out.push(if self.sealed.is_some() {
            SEALED_FORMAT
        } else {
            FORMAT
        });
        out.push(self.tier.code());
        out.extend_from_slice(&self.total_len().to_le_bytes());
        out.extend_from_slice(&(n as u64).to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        for chunk in &self.chunks {
            out.extend_from_slice(&chunk.hash);
        }
        for chunk in &self.chunks {
            out.extend_from_slice(&chunk.len.to_le_bytes());
        }
        // Leave the chunk positions identical to the clear format for the blob protocol.
        let trailer = if self.sealed.is_some() { ENTRY } else { 0 };
        out.resize(entries.saturating_mul(ENTRY).saturating_sub(trailer), 0);
        if let Some(sealed) = self.sealed {
            out.extend_from_slice(&sealed.group);
            out.extend_from_slice(&sealed.epoch.to_le_bytes());
            out.extend_from_slice(&sealed.overhead.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        use DecodeError::Malformed;
        if !is_manifest(bytes) {
            return Err(Malformed("no manifest header"));
        }
        let header = bytes.get(..ENTRY).ok_or(Malformed("no header"))?;
        let tier = header
            .get(7)
            .copied()
            .and_then(ChunkTier::from_code)
            .ok_or(Malformed("unknown tier"))?;
        let total_len = read_u64(header, 8).ok_or(Malformed("short header"))?;
        let count = read_u64(header, 16).ok_or(Malformed("short header"))?;
        let count = usize::try_from(count).map_err(|_| Malformed("chunk count"))?;
        if read_u64(header, 24) != Some(0) {
            return Err(Malformed("reserved header bytes are set"));
        }
        let sealed = if bytes.get(HEADER_MAGIC.len()) == Some(&SEALED_FORMAT) {
            let entry = bytes
                .len()
                .checked_sub(ENTRY)
                .filter(|start| *start >= ENTRY)
                .and_then(|start| bytes.get(start..))
                .ok_or(Malformed("missing sealed trailer"))?;
            let group = entry
                .get(..16)
                .and_then(|raw| raw.try_into().ok())
                .ok_or(Malformed("sealed group"))?;
            let epoch = read_u64(entry, 16).ok_or(Malformed("sealed epoch"))?;
            let overhead = entry
                .get(24..28)
                .and_then(|raw| raw.try_into().ok())
                .map(u32::from_le_bytes)
                .ok_or(Malformed("sealed overhead"))?;
            // A manifest of no chunks seals nothing: there are no stored bytes for its overhead
            // to describe, so an empty file's is 0. A manifest with chunks names the bytes its
            // sealing adds to each, which is never none.
            if overhead > 256
                || (overhead == 0 && count > 0)
                || entry.get(28..) != Some(&[0; 4])
            {
                return Err(Malformed("invalid sealed chunk layout"));
            }
            Some(SealedChunks {
                group,
                epoch,
                overhead,
            })
        } else {
            None
        };
        let headers = if sealed.is_some() { 2 } else { 1 };
        let entries = bytes.len() / ENTRY;
        let expected = count
            .checked_add(count.div_ceil(LENGTHS_PER_ENTRY))
            .and_then(|n| n.checked_add(headers))
            .ok_or(Malformed("chunk count"))?;
        if entries != expected {
            return Err(Malformed("entry count does not match the chunk count"));
        }
        let hashes_end = count
            .checked_add(1)
            .and_then(|n| n.checked_mul(ENTRY))
            .ok_or(Malformed("chunk count"))?;
        let hashes = bytes.get(ENTRY..hashes_end).ok_or(Malformed("short"))?;
        let lengths_end = bytes
            .len()
            .saturating_sub(if sealed.is_some() { ENTRY } else { 0 });
        let lengths = bytes
            .get(hashes_end..lengths_end)
            .ok_or(Malformed("short"))?;
        let mut chunks = Vec::with_capacity(count);
        let mut sum = 0_u64;
        for (hash, len) in hashes.chunks_exact(ENTRY).zip(lengths.chunks_exact(4)) {
            let hash: [u8; 32] = hash.try_into().map_err(|_| Malformed("hash"))?;
            let len = u32::from_le_bytes(len.try_into().map_err(|_| Malformed("length"))?);
            if len == 0 || len > MAX_CHUNK_LEN {
                return Err(Malformed("chunk length out of range"));
            }
            sum = sum.saturating_add(u64::from(len));
            chunks.push(ChunkRef { hash, len });
        }
        if chunks.len() != count {
            return Err(Malformed("short chunk list"));
        }
        let padding = lengths.get(count.saturating_mul(4)..).unwrap_or_default();
        if padding.iter().any(|b| *b != 0) {
            return Err(Malformed("length padding is set"));
        }
        if sum != total_len {
            return Err(Malformed("chunk lengths do not add up to the total"));
        }
        let ends = ends_of(&chunks);
        Ok(Self {
            tier,
            sealed,
            chunks,
            ends,
            id: *blake3::hash(bytes).as_bytes(),
        })
    }

    pub fn verify(&self, data: &[u8]) -> bool {
        if self.sealed.is_some() || data.len() as u64 != self.total_len() {
            return false;
        }
        self.chunks.iter().enumerate().all(|(index, chunk)| {
            self.chunk_range(index)
                .and_then(|r| {
                    data.get(usize::try_from(r.start).ok()?..usize::try_from(r.end).ok()?)
                })
                .is_some_and(|bytes| blake3::hash(bytes).as_bytes() == &chunk.hash)
        })
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    reason = "test fixtures use small, known sizes"
)]
mod tests {
    use super::*;

    fn chunk(n: u8, len: u32) -> ChunkRef {
        ChunkRef { hash: [n; 32], len }
    }

    #[test]
    fn round_trips_and_is_recognised() {
        for count in [1_usize, 7, 8, 9, 100] {
            let chunks: Vec<ChunkRef> = (0..count)
                .map(|i| chunk(u8::try_from(i % 250).unwrap() + 1, 1000 + i as u32))
                .collect();
            let m = Manifest::new(ChunkTier::Small, chunks);
            let bytes = m.encode();
            assert!(is_manifest(&bytes));
            assert_eq!(bytes.len() % 32, 0);
            let back = Manifest::decode(&bytes).unwrap();
            assert_eq!(back, m);
            assert_eq!(back.id(), *blake3::hash(&bytes).as_bytes());
            assert_eq!(back.tier(), ChunkTier::Small);
        }
    }

    /// A file of no chunks seals no bytes, so its overhead is 0: the writer of an empty file
    /// encodes that, and the device that hydrates it must read it. A manifest with chunks and no
    /// overhead describes stored bytes it does not name, and is still refused.
    #[test]
    fn a_sealed_manifest_of_no_chunks_reads() {
        let empty = Manifest::new_sealed(
            ChunkTier::Small,
            Vec::new(),
            SealedChunks {
                group: [3; 16],
                epoch: 1,
                overhead: 0,
            },
        );
        let bytes = empty.encode();
        assert!(is_manifest(&bytes));
        let back = Manifest::decode(&bytes).unwrap();
        assert_eq!(back, empty);
        assert_eq!(back.chunks(), []);
        assert_eq!(back.total_len(), 0);
        let would_lose = Manifest::new_sealed(
            ChunkTier::Small,
            vec![chunk(1, 10)],
            SealedChunks {
                group: [3; 16],
                epoch: 1,
                overhead: 0,
            },
        );
        assert!(
            Manifest::decode(&would_lose.encode()).is_err(),
            "a chunk with no overhead names no stored bytes"
        );
    }

    #[test]
    fn tampered_manifests_are_refused() {
        let m = Manifest::new(ChunkTier::Small, vec![chunk(1, 10), chunk(2, 20)]);
        let good = m.encode();
        let mut wrong_total = good.clone();
        wrong_total[8] ^= 1;
        assert!(Manifest::decode(&wrong_total).is_err());
        let mut padded = good.clone();
        let last = padded.len() - 1;
        padded[last] = 1;
        assert!(Manifest::decode(&padded).is_err());
        let mut zero_len = good.clone();
        zero_len[3 * 32..3 * 32 + 4].copy_from_slice(&0_u32.to_le_bytes());
        assert!(Manifest::decode(&zero_len).is_err());
        assert!(Manifest::decode(&good[..64]).is_err());
    }

    #[test]
    fn offsets_map_to_chunks() {
        let m = Manifest::new(
            ChunkTier::Small,
            vec![chunk(1, 10), chunk(2, 20), chunk(3, 5)],
        );
        assert_eq!(m.chunk_at(0), Some(0));
        assert_eq!(m.chunk_at(9), Some(0));
        assert_eq!(m.chunk_at(10), Some(1));
        assert_eq!(m.chunk_at(34), Some(2));
        assert_eq!(m.chunk_at(35), None);
        assert_eq!(m.chunk_range(1), Some(10..30));
        let hit: Vec<(usize, u64)> = m.overlapping(12..31).map(|(i, s, _)| (i, s)).collect();
        assert_eq!(hit, vec![(1, 10), (2, 30)]);
        assert_eq!(Manifest::child_offset(0), 2);
    }

    #[test]
    fn a_manifest_reads_whole_from_its_chunks_and_other_content_as_it_is() {
        let parts: [&[u8]; 3] = [b"first ", b"second ", b"third"];
        let chunks: Vec<ChunkRef> = parts
            .iter()
            .map(|part| ChunkRef {
                hash: *blake3::hash(part).as_bytes(),
                len: part.len() as u32,
            })
            .collect();
        let manifest = Manifest::new(ChunkTier::Small, chunks).encode();
        let read = |hash: &[u8; 32]| {
            parts
                .iter()
                .find(|part| blake3::hash(part).as_bytes() == hash)
                .map(|part| part.to_vec())
        };
        assert_eq!(
            whole(manifest.clone(), 100, read).unwrap(),
            b"first second third"
        );
        assert_eq!(
            whole(manifest.clone(), 10, read),
            None,
            "longer than asked for"
        );
        assert_eq!(whole(manifest, 100, |_| None), None, "a chunk not here yet");
        assert_eq!(
            whole(b"kept whole".to_vec(), 100, |_| None).unwrap(),
            b"kept whole"
        );
    }
}
