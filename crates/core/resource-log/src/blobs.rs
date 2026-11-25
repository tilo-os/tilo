//! Blobs: the bytes of files, pictures and video, kept by their BLAKE3 hash outside the
//! log. A field names a blob by `(hash, length)`; the bytes move between devices as
//! verified ranges (BLAKE3 verified streaming, the format iroh-blobs uses), so a device
//! can take any range from any device that has it and check every 16 KiB as it arrives.
//!
//! A blob on disk is two files: its bytes, and its outboard, the BLAKE3 tree's inner
//! hashes (64 bytes per 16 KiB group, 0.4 % of the bytes). A blob a device holds only
//! part of also has a list of the ranges it holds. Adding a blob reads it once: the
//! bytes are copied and hashed in the same pass.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use bao_tree::io::outboard::PostOrderOutboard;
use bao_tree::io::sync::{decode_ranges, encode_ranges_validated, outboard_post_order};
use bao_tree::io::{round_up_to_chunks, round_up_to_chunks_groups};
use bao_tree::{BaoTree, BlockSize, ByteRanges, ChunkNum, ChunkRanges};

use crate::action::{Action, Edit};
use crate::id::Hash;
use crate::state::{Field, Resource};
use crate::value::{BlobRef, Value};

/// 16 KiB groups: one inner hash pair per group.
pub const BLOCK_SIZE: BlockSize = BlockSize::from_chunk_log(4);

/// Why a blob operation failed.
#[derive(Debug, thiserror::Error)]
pub enum BlobError {
    #[error("the blob is not here")]
    Missing,
    #[error("this device does not hold that range of the blob")]
    RangeMissing,
    #[error("the bytes do not match the blob's hash")]
    Corrupt,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// The ranges of a blob this device holds.
struct Held {
    len: u64,
    /// `None` when it holds all of it.
    part: Option<ChunkRanges>,
}

/// The blobs a device keeps, in one directory.
pub struct BlobStore {
    dir: PathBuf,
    held: HashMap<Hash, Held>,
    next_temp: u64,
}

impl BlobStore {
    /// Opens the store in `dir`, finding the blobs already there.
    pub fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut held = HashMap::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().is_none_or(|e| e != "obao") {
                continue;
            }
            let Some(hash) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(parse_hex)
            else {
                // A temporary file from an add that did not finish.
                fs::remove_file(&path)?;
                continue;
            };
            let data = path.with_extension("data");
            let len = fs::metadata(&data)?.len();
            let part = match fs::read(path.with_extension("have")) {
                Ok(bytes) => Some(ranges_from(
                    &postcard::from_bytes::<Vec<u64>>(&bytes).unwrap_or_default(),
                )),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(e),
            };
            held.insert(hash, Held { len, part });
        }
        Ok(Self {
            dir: dir.to_owned(),
            held,
            next_temp: 0,
        })
    }

    fn path(&self, hash: Hash, ext: &str) -> PathBuf {
        self.dir.join(format!("{}.{ext}", hex(hash)))
    }

    /// Adds `len` bytes from `data`, copying and hashing them in one pass.
    pub fn add(&mut self, data: impl Read, len: u64) -> Result<BlobRef, BlobError> {
        self.next_temp = self.next_temp.wrapping_add(1);
        let temp_data = self.dir.join(format!(
            "adding-{}-{}.part",
            std::process::id(),
            self.next_temp
        ));
        let temp_obao = temp_data.with_extension("partobao");
        let tree = BaoTree::new(len, BLOCK_SIZE);
        let root = {
            let mut copy = Tee {
                from: data.take(len),
                to: BufWriter::with_capacity(1 << 20, File::create(&temp_data)?),
                read: 0,
            };
            let mut obao = BufWriter::with_capacity(1 << 16, File::create(&temp_obao)?);
            let root = outboard_post_order(&mut copy, tree, &mut obao)?;
            if copy.read != len {
                drop(copy);
                let _ = fs::remove_file(&temp_data);
                let _ = fs::remove_file(&temp_obao);
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
            }
            copy.to
                .into_inner()
                .map_err(io::IntoInnerError::into_error)?
                .sync_data()?;
            obao.into_inner()
                .map_err(io::IntoInnerError::into_error)?
                .sync_data()?;
            root
        };
        let hash = Hash(*root.as_bytes());
        if self.has_all(hash) {
            fs::remove_file(&temp_data)?;
            fs::remove_file(&temp_obao)?;
        } else {
            fs::rename(&temp_obao, self.path(hash, "obao"))?;
            fs::rename(&temp_data, self.path(hash, "data"))?;
            let _ = fs::remove_file(self.path(hash, "have"));
            self.held.insert(hash, Held { len, part: None });
        }
        Ok(BlobRef { hash, len })
    }

    /// Adds a file's bytes.
    pub fn add_file(&mut self, path: &Path) -> Result<BlobRef, BlobError> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        self.add(io::BufReader::with_capacity(1 << 20, file), len)
    }

    pub fn has_all(&self, hash: Hash) -> bool {
        self.held.get(&hash).is_some_and(|h| h.part.is_none())
    }

    /// Whether this device holds every byte of `range` of the blob.
    pub fn has(&self, blob: BlobRef, range: Range<u64>) -> bool {
        let Some(held) = self.held.get(&blob.hash) else {
            return false;
        };
        match &held.part {
            None => true,
            Some(part) => {
                let wanted = chunks_of(range.start..range.end.min(held.len));
                wanted.is_subset(part)
            }
        }
    }

    /// The ranges of the blob this device does not hold yet, of `range`.
    pub fn missing(&self, blob: BlobRef, range: Range<u64>) -> ChunkRanges {
        let wanted = chunks_of(range.start..range.end.min(blob.len));
        match self.held.get(&blob.hash).map(|h| &h.part) {
            None => wanted,
            Some(None) => ChunkRanges::empty(),
            Some(Some(part)) => wanted.difference(part),
        }
    }

    /// The blobs here, and how much of each.
    pub fn blobs(&self) -> impl Iterator<Item = (BlobRef, bool)> + '_ {
        self.held.iter().map(|(hash, h)| {
            (
                BlobRef {
                    hash: *hash,
                    len: h.len,
                },
                h.part.is_none(),
            )
        })
    }

    /// Reads bytes this device holds.
    pub fn read(&self, blob: BlobRef, range: Range<u64>) -> Result<Vec<u8>, BlobError> {
        if !self.held.contains_key(&blob.hash) {
            return Err(BlobError::Missing);
        }
        if !self.has(blob, range.clone()) {
            return Err(BlobError::RangeMissing);
        }
        let end = range.end.min(blob.len);
        let mut out = vec![0_u8; usize::try_from(end.saturating_sub(range.start)).unwrap_or(0)];
        positioned_read(
            &File::open(self.path(blob.hash, "data"))?,
            range.start,
            &mut out,
        )?;
        Ok(out)
    }

    /// Encodes `ranges` of a blob for another device: the bytes and the hashes that
    /// prove them, checked against this device's copy on the way out.
    pub fn encode(
        &self,
        blob: BlobRef,
        ranges: &ChunkRanges,
        out: impl Write,
    ) -> Result<(), BlobError> {
        let held = self.held.get(&blob.hash).ok_or(BlobError::Missing)?;
        if let Some(part) = &held.part
            && !ranges_within(ranges, part, held.len)
        {
            return Err(BlobError::RangeMissing);
        }
        let data = File::open(self.path(blob.hash, "data"))?;
        let outboard = PostOrderOutboard {
            root: blake3::Hash::from_bytes(blob.hash.0),
            tree: BaoTree::new(held.len, BLOCK_SIZE),
            data: File::open(self.path(blob.hash, "obao"))?,
        };
        encode_ranges_validated(&data, &outboard, ranges, out).map_err(|e| match e {
            bao_tree::io::EncodeError::Io(e) => BlobError::Io(e),
            _ => BlobError::Corrupt,
        })
    }

    /// Takes ranges another device encoded, checking each group against the blob's hash
    /// before it counts as held.
    pub fn decode(
        &mut self,
        blob: BlobRef,
        ranges: &ChunkRanges,
        encoded: impl Read,
    ) -> Result<(), BlobError> {
        if self.has_all(blob.hash) {
            return Ok(());
        }
        let data_path = self.path(blob.hash, "data");
        let obao_path = self.path(blob.hash, "obao");
        let tree = BaoTree::new(blob.len, BLOCK_SIZE);
        if let std::collections::hash_map::Entry::Vacant(slot) = self.held.entry(blob.hash) {
            let data = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&data_path)?;
            data.set_len(blob.len)?;
            let obao = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&obao_path)?;
            obao.set_len(tree.outboard_size())?;
            slot.insert(Held {
                len: blob.len,
                part: Some(ChunkRanges::empty()),
            });
            self.save_part(blob.hash)?;
        }
        let target = OpenOptions::new().write(true).open(&data_path)?;
        let outboard = PostOrderOutboard {
            root: blake3::Hash::from_bytes(blob.hash.0),
            tree,
            data: OpenOptions::new().read(true).write(true).open(&obao_path)?,
        };
        decode_ranges(encoded, ranges, target, outboard).map_err(|e| match e {
            bao_tree::io::DecodeError::Io(e) => BlobError::Io(e),
            _ => BlobError::Corrupt,
        })?;
        let all = chunks_of(0..blob.len);
        if let Some(held) = self.held.get_mut(&blob.hash) {
            let part = held.part.take().unwrap_or_default() | ranges.clone();
            if all.is_subset(&part) {
                let _ = fs::remove_file(self.path(blob.hash, "have"));
            } else {
                held.part = Some(part);
                self.save_part(blob.hash)?;
            }
        }
        Ok(())
    }

    fn save_part(&self, hash: Hash) -> io::Result<()> {
        let Some(Some(part)) = self.held.get(&hash).map(|h| &h.part) else {
            return Ok(());
        };
        let list: Vec<u64> = part.boundaries().iter().map(|c| c.0).collect();
        let path = self.path(hash, "have");
        let temp = path.with_extension("have-new");
        fs::write(&temp, postcard::to_allocvec(&list).unwrap_or_default())?;
        fs::rename(temp, path)
    }

    /// Drops every blob not in `keep`.
    pub fn retain(&mut self, keep: &std::collections::BTreeSet<Hash>) -> io::Result<u64> {
        let drop: Vec<Hash> = self
            .held
            .keys()
            .filter(|h| !keep.contains(h))
            .copied()
            .collect();
        let mut freed = 0_u64;
        for hash in drop {
            if let Some(h) = self.held.remove(&hash) {
                freed = freed.saturating_add(h.len);
            }
            for ext in ["data", "obao", "have"] {
                let _ = fs::remove_file(self.path(hash, ext));
            }
        }
        Ok(freed)
    }
}

/// The chunk ranges covering a byte range, widened to whole 16 KiB groups: a group is
/// checked as one, so a device passes on only the groups it holds whole.
pub fn chunks_of(range: Range<u64>) -> ChunkRanges {
    if range.start >= range.end {
        return ChunkRanges::empty();
    }
    round_up_to_chunks_groups(round_up_to_chunks(&ByteRanges::from(range)), BLOCK_SIZE)
}

/// A range set as its boundaries, for sending.
pub fn boundaries(ranges: &ChunkRanges) -> Vec<u64> {
    ranges.boundaries().iter().map(|c| c.0).collect()
}

/// A range set from boundaries a peer sent.
pub fn from_boundaries(list: &[u64]) -> ChunkRanges {
    ranges_from(list)
}

/// The blobs a value names.
pub fn in_value(value: &Value, out: &mut Vec<BlobRef>) {
    match value {
        Value::Blob(b) => out.push(*b),
        Value::List(items) => items.iter().for_each(|v| in_value(v, out)),
        Value::Map(items) => items.values().for_each(|v| in_value(v, out)),
        _ => {}
    }
}

fn in_field(field: &Field, out: &mut Vec<BlobRef>) {
    match field {
        Field::Value(v) => in_value(v, out),
        Field::Set(items) => items.iter().for_each(|v| in_value(v, out)),
        Field::Counter(_) | Field::Text(_) => {}
    }
}

/// The blobs an action and its arguments name: the ones a device that stores the entry
/// needs too.
pub fn in_action(action: &Action, args: &Value, out: &mut Vec<BlobRef>) {
    in_value(args, out);
    match action {
        Action::Edit(Edit::Start { fields, .. } | Edit::Create { fields, .. }) => {
            for (_, f) in fields {
                in_field(f, out);
            }
        }
        Action::Edit(Edit::Set { value, .. } | Edit::Insert { value, .. }) => in_value(value, out),
        Action::Group(calls) => calls
            .iter()
            .for_each(|(_, a)| in_action(a, &Value::Null, out)),
        Action::Edit(_) | Action::Verb { .. } => {}
    }
}

/// The blobs a resource names now.
pub fn in_resource(resource: &Resource, out: &mut Vec<BlobRef>) {
    resource.fields.values().for_each(|f| in_field(f, out));
}

/// Every chunk of a blob.
pub fn all_chunks(blob: BlobRef) -> ChunkRanges {
    chunks_of(0..blob.len)
}

fn ranges_within(ranges: &ChunkRanges, part: &ChunkRanges, len: u64) -> bool {
    let clipped = ranges.clone() & chunks_of(0..len);
    clipped.is_subset(part)
}

/// A range set from its boundaries: start, end, start, end, … with a last start that
/// has no end running to the end of the blob.
fn ranges_from(boundaries: &[u64]) -> ChunkRanges {
    let mut out = ChunkRanges::empty();
    for pair in boundaries.chunks(2) {
        match pair {
            [start, end] => out |= ChunkRanges::from(ChunkNum(*start)..ChunkNum(*end)),
            [start] => out |= ChunkRanges::from(ChunkNum(*start)..),
            _ => {}
        }
    }
    out
}

fn positioned_read(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.read_exact_at(buf, offset)
}

fn hex(hash: Hash) -> String {
    hash.0.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn parse_hex(s: &str) -> Option<Hash> {
    if s.len() != 64 {
        return None;
    }
    let mut out = [0_u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        let at = i.checked_mul(2)?;
        *byte = u8::from_str_radix(s.get(at..at.checked_add(2)?)?, 16).ok()?;
    }
    Some(Hash(out))
}

/// Copies what it reads into a writer, so one pass both stores and hashes.
struct Tee<R, W> {
    from: R,
    to: W,
    read: u64,
}

impl<R: Read, W: Write> Read for Tee<R, W> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(buf)?;
        self.to.write_all(buf.get(..n).unwrap_or_default())?;
        self.read = self.read.saturating_add(n as u64);
        Ok(n)
    }
}
