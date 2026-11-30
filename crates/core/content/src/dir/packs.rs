//! A directory store's small items, kept together: each batch of them is appended to one pack
//! file, with a record for each in the pack's index beside it, and both are flushed once for the
//! batch. A folder of ten thousand small files is two appends and two flushes, not ten thousand
//! files, renames and directory entries.
//!
//! `<root>/packs/<id>.pack` holds the items' bytes back to back; `<root>/packs/<id>.idx` holds
//! fixed-size records naming each item's address, where it sits in the pack, its length and when
//! it was last written, and later records that let an item go. A pack is only ever appended to,
//! by the one backend that made it, under the store's root write lock. Reading the index files
//! is how any backend learns what the packs hold: each from where it last read it, so a backend
//! reading the packs again after a write pays for what was written, never for what it read
//! before.
//!
//! An item counts as kept only once its bytes and its record are flushed. A crash may still leave
//! a record whose bytes never reached the disk, or a record cut short: the short one is passed
//! over as the index is read, and the other fails verification against its address as every read
//! of the store does, so it reads as absent and the next write of the same bytes keeps it again.
//!
//! An item let go of leaves its bytes in the pack until most of the pack is let go; the pack's
//! live items are then appended to the pack being written and the old pack removed.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The largest item kept in a pack; larger ones are files of their own, which a pack would only
/// copy.
pub(super) const PACKED_AT_MOST: usize = 1024 * 1024;

/// A pack this large is written no more: the next batch starts another, so the pack removed when
/// most of it is let go of stays small.
const ROLLS_AT: u64 = 256 * 1024 * 1024;

/// The directory under the store's root the packs are in.
pub(super) const PACKS_DIR: &str = "packs";

/// One record of a pack's index: the address (32 bytes), the offset, the length, when it was
/// written (milliseconds since the epoch) and what the record says, each a little-endian `u64`.
const RECORD: usize = 64;

/// The record keeps the item at the offset it names.
const KEPT: u64 = 1;
/// The record lets go of the item at the offset it names.
const GONE: u64 = 2;

/// Where an item a pack keeps is, and when it was last written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Packed {
    pub(super) pack: u64,
    pub(super) offset: u64,
    pub(super) len: u64,
    pub(super) written_ms: u64,
}

/// What the packs under one store's root keep.
pub(super) struct Packs {
    dir: PathBuf,
    entries: HashMap<String, Packed>,
    /// Each pack's length, and how many of its bytes are items still kept.
    sizes: HashMap<u64, (u64, u64)>,
    /// The items whose bytes this backend has found to hash to their address.
    verified: HashSet<(u64, u64)>,
    /// The pack this backend appends to.
    writing: Option<Writing>,
    /// The store's write generation the entries were read at, once they were read.
    read_at: Option<u64>,
    /// How far each pack's index was read, in whole records: the next read takes up there.
    read_to: HashMap<u64, u64>,
}

struct Writing {
    pack: u64,
    data: File,
    index: File,
    len: u64,
}

/// The pack a batch is being appended to, out of its [`Packs`] while it is written.
pub(super) struct Appending {
    writing: Writing,
    created: bool,
    dir: PathBuf,
}

impl Appending {
    /// Append `items`, each its address and bytes, to the pack, and flush them and their records
    /// before answering when `durable`. Where each one is now.
    ///
    /// # Errors
    ///
    /// The pack or its index could not be written or flushed: none of the items is kept.
    pub(super) fn write(
        &mut self,
        items: &[(&str, &[u8])],
        durable: bool,
        now_ms: u64,
    ) -> std::io::Result<Vec<Packed>> {
        let writing = &mut self.writing;
        let mut records = Vec::with_capacity(items.len().saturating_mul(RECORD));
        let mut placed = Vec::with_capacity(items.len());
        let mut offset = writing.len;
        // A batch's bytes reach the pack as they are, through a buffer of their own: a folder's
        // files are written once, never copied whole into one more allocation first.
        let mut data = std::io::BufWriter::with_capacity(1 << 20, &writing.data);
        for (hash, bytes) in items {
            let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            let packed = Packed {
                pack: writing.pack,
                offset,
                len,
                written_ms: now_ms,
            };
            records.extend_from_slice(&encode(hash, &packed, KEPT));
            data.write_all(bytes)?;
            offset = offset.saturating_add(len);
            placed.push(packed);
        }
        data.flush()?;
        drop(data);
        // The bytes before the records that name them, and both on the disk before the batch is
        // answered: a record whose bytes a crash lost fails verification and reads as absent.
        writing.index.write_all(&records)?;
        if durable {
            writing.data.sync_data()?;
            writing.index.sync_data()?;
            if self.created {
                tilo_files::native::atomic::sync_directory(&self.dir)?;
                self.created = false;
            }
        }
        writing.len = offset;
        Ok(placed)
    }
}

impl Packs {
    pub(super) fn new(root: &Path) -> Self {
        Self {
            dir: root.join(PACKS_DIR),
            entries: HashMap::new(),
            sizes: HashMap::new(),
            verified: HashSet::new(),
            writing: None,
            read_at: None,
            read_to: HashMap::new(),
        }
    }

    fn data_path(&self, pack: u64) -> PathBuf {
        self.dir.join(format!("{pack:016x}.pack"))
    }

    fn index_path(&self, pack: u64) -> PathBuf {
        self.dir.join(format!("{pack:016x}.idx"))
    }

    /// Whether the entries were read at the store's write generation `generation`.
    pub(super) fn read_at(&self, generation: Option<u64>) -> bool {
        generation.is_some() && self.read_at == generation
    }

    /// Read what each pack's index gained since it was last read, as the store's write
    /// generation `generation` left them. A pack removed since (compacted away by another
    /// backend) takes the items it kept with it, so the packs are then read whole again.
    ///
    /// # Errors
    ///
    /// The packs directory or an index could not be read.
    pub(super) fn load(&mut self, generation: Option<u64>) -> std::io::Result<()> {
        self.read_at = None;
        let listed = match std::fs::read_dir(&self.dir) {
            Ok(listed) => listed,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.forget_read();
                self.read_at = generation;
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let mut packs = HashSet::new();
        for entry in listed {
            let name = entry?.file_name();
            if let Some(pack) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".idx"))
                .and_then(|id| u64::from_str_radix(id, 16).ok())
            {
                packs.insert(pack);
            }
        }
        if self.sizes.keys().any(|pack| !packs.contains(pack)) {
            self.forget_read();
        }
        for pack in packs {
            let from = self.read_to.get(&pack).copied().unwrap_or(0);
            // The index before the pack's length: an item's bytes are written before the record
            // naming it, so every record read here names bytes the length counts.
            let records = match read_index(&self.index_path(pack), from) {
                Ok(records) => records,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let Ok(data_len) = std::fs::metadata(self.data_path(pack)).map(|meta| meta.len())
            else {
                continue;
            };
            self.sizes.entry(pack).or_insert((0, 0)).0 = data_len;
            // A record cut short by a crash, or still being appended, is the last one: what is
            // whole before it stands, and it is read once it is whole.
            let whole = records.len().saturating_sub(records.len() % RECORD);
            for record in records
                .get(..whole)
                .unwrap_or_default()
                .chunks_exact(RECORD)
            {
                let Some((hash, packed, what)) = decode(pack, record) else {
                    continue;
                };
                if packed.offset.saturating_add(packed.len) > data_len {
                    continue;
                }
                match what {
                    // Kept in two places, as when a crash tore the first and it was put again,
                    // the later write stands: only an item found intact is written again.
                    KEPT => {
                        let later = |kept: &Packed| {
                            (packed.written_ms, packed.pack, packed.offset)
                                >= (kept.written_ms, kept.pack, kept.offset)
                        };
                        if self.entries.get(&hash).is_none_or(later) {
                            self.keep(hash, packed);
                        }
                    }
                    GONE if self.entries.get(&hash).is_some_and(|kept| {
                        kept.pack == packed.pack && kept.offset == packed.offset
                    }) =>
                    {
                        self.let_go(&hash);
                    }
                    _ => {}
                }
            }
            self.read_to.insert(pack, from.saturating_add(whole as u64));
        }
        self.read_at = generation;
        Ok(())
    }

    /// Forget what the packs were read to hold, so the next [`Self::load`] reads them whole.
    fn forget_read(&mut self) {
        self.entries.clear();
        self.sizes.clear();
        self.read_to.clear();
    }

    /// Keep `hash` at `packed`, in place of wherever it was kept before.
    fn keep(&mut self, hash: String, packed: Packed) {
        if let Some(before) = self.entries.insert(hash, packed)
            && let Some((_, live)) = self.sizes.get_mut(&before.pack)
        {
            *live = live.saturating_sub(before.len);
        }
        let (_, live) = self.sizes.entry(packed.pack).or_insert((0, 0));
        *live = live.saturating_add(packed.len);
    }

    /// Let go of `hash`, wherever it is kept.
    fn let_go(&mut self, hash: &str) {
        if let Some(gone) = self.entries.remove(hash)
            && let Some((_, live)) = self.sizes.get_mut(&gone.pack)
        {
            *live = live.saturating_sub(gone.len);
        }
    }

    /// Note that this backend moved the store from write generation `from` to `to` with a change
    /// the packs already hold: read at `from`, they are as `to` left them.
    pub(super) fn moved(&mut self, from: Option<u64>, to: u64) {
        if from.is_some() && self.read_at == from {
            self.read_at = Some(to);
        }
    }

    /// Every item the packs keep, with its length.
    pub(super) fn kept(&self) -> impl Iterator<Item = (&String, u64)> {
        self.entries.iter().map(|(hash, packed)| (hash, packed.len))
    }

    pub(super) fn get(&self, hash: &str) -> Option<Packed> {
        self.entries.get(hash).copied()
    }

    /// Take the pack this backend appends to out of the packs, to write a batch to it without
    /// holding them ([`Appending::write`]): the one this backend writes, unless it is full or gone
    /// (another backend removed it), else a new one. Give it back with [`Self::appended`].
    ///
    /// # Errors
    ///
    /// No pack could be made.
    pub(super) fn begin(&mut self, durable: bool) -> std::io::Result<Appending> {
        let created = self.writable(durable)?;
        let writing = self
            .writing
            .take()
            .ok_or_else(|| std::io::Error::other("no pack is open to write"))?;
        Ok(Appending {
            writing,
            created,
            dir: self.dir.clone(),
        })
    }

    /// Give back the pack `appending` wrote `items` to, and keep them where it placed them; with
    /// `None`, it failed, and the next batch starts another pack, since what this one holds past
    /// its last whole batch is unknown.
    pub(super) fn appended(
        &mut self,
        appending: Appending,
        items: &[(&str, &[u8])],
        placed: Option<&[Packed]>,
    ) {
        let Some(placed) = placed else {
            self.writing = None;
            return;
        };
        let pack = appending.writing.pack;
        let size = self.sizes.entry(pack).or_insert((0, 0));
        size.0 = appending.writing.len;
        self.writing = Some(appending.writing);
        for ((hash, _), packed) in items.iter().zip(placed) {
            self.keep((*hash).to_owned(), *packed);
            self.verified.insert((packed.pack, packed.offset));
        }
    }

    /// [`Self::begin`], [`Appending::write`] and [`Self::appended`] at once, holding the packs
    /// throughout. Where each item is now.
    ///
    /// # Errors
    ///
    /// The pack or its index could not be written or flushed: none of the items is kept.
    fn append(
        &mut self,
        items: &[(&str, &[u8])],
        durable: bool,
        now_ms: u64,
    ) -> std::io::Result<Vec<Packed>> {
        let mut appending = self.begin(durable)?;
        let placed = appending.write(items, durable, now_ms);
        self.appended(appending, items, placed.as_deref().ok());
        placed
    }

    /// Make sure a pack is open to append to: the one this backend writes, unless it is full or
    /// gone (another backend removed it), else a new one. Whether a new pack was made, whose
    /// directory entry must be flushed with the batch.
    fn writable(&mut self, durable: bool) -> std::io::Result<bool> {
        if let Some(writing) = &self.writing
            && writing.len < ROLLS_AT
            && self.data_path(writing.pack).is_file()
        {
            return Ok(false);
        }
        self.writing = None;
        if !self.dir.is_dir() {
            std::fs::create_dir_all(&self.dir)?;
            if durable && let Some(root) = self.dir.parent() {
                tilo_files::native::atomic::sync_directory(root)?;
            }
        }
        let mut pack = tilo_clock::try_unix_now_ns().unwrap_or(1);
        loop {
            let opened = std::fs::OpenOptions::new()
                .append(true)
                .create_new(true)
                .open(self.data_path(pack));
            match opened {
                Ok(data) => {
                    let index = std::fs::OpenOptions::new()
                        .append(true)
                        .create(true)
                        .truncate(false)
                        .open(self.index_path(pack))?;
                    self.writing = Some(Writing {
                        pack,
                        data,
                        index,
                        len: 0,
                    });
                    self.sizes.insert(pack, (0, 0));
                    return Ok(true);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    pack = pack.wrapping_add(1);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Note that `hash`, which a pack keeps, was written again just now: what spares content
    /// written lately from a collection reads this. Not flushed: a crash leaves the earlier time.
    pub(super) fn written_now(&mut self, hash: &str, now_ms: u64) {
        let Some(packed) = self.entries.get_mut(hash) else {
            return;
        };
        packed.written_ms = now_ms;
        let packed = *packed;
        let _ = self.append_record(hash, &packed, KEPT);
    }

    fn append_record(&self, hash: &str, packed: &Packed, what: u64) -> std::io::Result<()> {
        std::fs::OpenOptions::new()
            .append(true)
            .open(self.index_path(packed.pack))?
            .write_all(&encode(hash, packed, what))
    }

    /// Let go of `hash`. Its length, when a pack kept it.
    ///
    /// # Errors
    ///
    /// The record letting go of it could not be written: it is kept still.
    pub(super) fn remove(&mut self, hash: &str) -> std::io::Result<Option<u64>> {
        let Some(packed) = self.entries.get(hash).copied() else {
            return Ok(None);
        };
        match self.append_record(hash, &packed, GONE) {
            Ok(()) => {}
            // Its pack is gone already, and the item with it.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        self.let_go(hash);
        self.verified.remove(&(packed.pack, packed.offset));
        Ok(Some(packed.len))
    }

    /// Remove every pack most of which was let go of, other than the one being written: its
    /// items still kept are appended to the pack being written, and flushed there when
    /// `durable`, before the old pack goes.
    ///
    /// # Errors
    ///
    /// A pack could not be read, written or removed.
    pub(super) fn compact(&mut self, durable: bool, now_ms: u64) -> std::io::Result<()> {
        let writing = self.writing.as_ref().map(|writing| writing.pack);
        let sparse: Vec<u64> = self
            .sizes
            .iter()
            .filter(|(pack, (len, live))| Some(**pack) != writing && live.saturating_mul(2) < *len)
            .map(|(pack, _)| *pack)
            .collect();
        for pack in sparse {
            let kept: Vec<(String, Packed)> = self
                .entries
                .iter()
                .filter(|(_, packed)| packed.pack == pack)
                .map(|(hash, packed)| (hash.clone(), *packed))
                .collect();
            let mut moved: Vec<(String, Vec<u8>)> = Vec::with_capacity(kept.len());
            for (hash, packed) in kept {
                let mut bytes = Vec::new();
                self.reader(&packed, 0)?.read_to_end(&mut bytes)?;
                // Bytes that do not hash to their address were never kept: they stay behind.
                if blake3::hash(&bytes).to_hex().as_str() == hash {
                    moved.push((hash, bytes));
                } else {
                    self.entries.remove(&hash);
                }
            }
            let items: Vec<(&str, &[u8])> = moved
                .iter()
                .map(|(hash, bytes)| (hash.as_str(), bytes.as_slice()))
                .collect();
            if !items.is_empty() {
                self.append(&items, durable, now_ms)?;
            }
            for path in [self.data_path(pack), self.index_path(pack)] {
                match std::fs::remove_file(path) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(error);
                    }
                    _ => {}
                }
            }
            self.sizes.remove(&pack);
            self.read_to.remove(&pack);
            self.verified.retain(|(verified, _)| *verified != pack);
        }
        Ok(())
    }

    /// The bytes of `packed` from `from` on.
    ///
    /// # Errors
    ///
    /// Its pack could not be opened or read.
    fn reader(&self, packed: &Packed, from: u64) -> std::io::Result<std::io::Take<File>> {
        read_from(&self.dir, packed, from)
    }

    /// Whether this backend found `packed`'s bytes to hash to its address.
    pub(super) fn is_verified(&self, packed: &Packed) -> bool {
        self.verified.contains(&(packed.pack, packed.offset))
    }

    /// Note that `packed`'s bytes hash to its address.
    pub(super) fn verified(&mut self, packed: &Packed) {
        self.verified.insert((packed.pack, packed.offset));
    }
}

/// The records of the index at `path` from byte `from` on.
fn read_index(path: &Path, from: u64) -> std::io::Result<Vec<u8>> {
    let mut index = File::open(path)?;
    index.seek(SeekFrom::Start(from))?;
    let mut records = Vec::new();
    index.read_to_end(&mut records)?;
    Ok(records)
}

/// The bytes of `packed`, kept in a pack under `dir`, from `from` on.
///
/// # Errors
///
/// Its pack could not be opened or read: a pack another backend removed is not found.
pub(super) fn read_from(
    dir: &Path,
    packed: &Packed,
    from: u64,
) -> std::io::Result<std::io::Take<File>> {
    let mut file = File::open(dir.join(format!("{:016x}.pack", packed.pack)))?;
    let from = from.min(packed.len);
    file.seek(SeekFrom::Start(packed.offset.saturating_add(from)))?;
    Ok(file.take(packed.len.saturating_sub(from)))
}

fn encode(hash: &str, packed: &Packed, what: u64) -> [u8; RECORD] {
    let mut record = [0_u8; RECORD];
    let (address, fields) = record.split_at_mut(32);
    for (at, byte) in address.iter_mut().enumerate() {
        *byte = hash
            .get(at.saturating_mul(2)..at.saturating_mul(2).saturating_add(2))
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .unwrap_or(0);
    }
    for (slot, value) in
        fields
            .chunks_exact_mut(8)
            .zip([packed.offset, packed.len, packed.written_ms, what])
    {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    record
}

fn decode(pack: u64, record: &[u8]) -> Option<(String, Packed, u64)> {
    let address = record.get(..32)?;
    let field = |at: usize| -> Option<u64> {
        let start = 32_usize.checked_add(at.checked_mul(8)?)?;
        Some(u64::from_le_bytes(
            record.get(start..start.checked_add(8)?)?.try_into().ok()?,
        ))
    };
    let mut hash = String::with_capacity(64);
    for byte in address {
        use std::fmt::Write as _;
        let _ = write!(hash, "{byte:02x}");
    }
    Some((
        hash,
        Packed {
            pack,
            offset: field(0)?,
            len: field(1)?,
            written_ms: field(2)?,
        },
        field(3)?,
    ))
}
