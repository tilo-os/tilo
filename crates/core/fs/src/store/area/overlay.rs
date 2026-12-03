//! The area's index as the commits since the last checkpoint left it, held in memory over the
//! index database.
//!
//! A commit is a frame added to the area's log ([`super::commit_log`]) and its writes recorded
//! here: a closed file's bytes are written to the disk once, into the log, and the database is
//! not touched. A checkpoint writes what a layer holds into the database in one transaction,
//! once for each key however often it was written meanwhile, and the log that held it goes.
//! Reads look here before they read the database: what a layer says of a key, including that
//! it is gone, is newer than what the database holds.
//!
//! An inline blob or an outboard a layer holds is not kept in memory a second time: the layer
//! notes where its bytes are in the log, and a read or the checkpoint reads them from there. A
//! copy of a thousand files costs the process their keys, not their bytes.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::sync::Arc;

use bytes::Bytes;
use tilo_files::native::FileAt as _;

use super::commit_log::Write;
use super::{
    AreaKey, CHUNKS, ChunkLocation, ENTRIES, INLINE, MEMBERS, ORIGINS, OUTBOARDS, PACKED,
    REFERENCE_TAGS, db_error,
};

/// An entry's chunk index: each chunk's hash, offset and length.
pub(super) type Members = Arc<[([u8; 32], u64, u32)]>;

/// An inline blob's or an outboard's bytes as a layer holds them.
#[derive(Clone)]
pub(super) enum Held {
    /// In a log, at this offset, this long.
    Logged { log: Arc<File>, at: u64, len: usize },
    /// In memory: a commit that has no log (an ephemeral area's), or one read back from the log
    /// as the area opened.
    Bytes(Bytes),
}

/// What the commits recorded since a checkpoint wrote, each key as they left it: `None` is a key
/// they removed.
#[derive(Default)]
pub(super) struct Overlay {
    /// The log this layer's commits are in, which its [`Held::Logged`] bytes are read from.
    pub(super) log: Option<Arc<File>>,
    pub(super) inline: HashMap<AreaKey, Option<Held>>,
    pub(super) outboards: HashMap<AreaKey, Option<Held>>,
    pub(super) references: HashMap<String, AreaKey>,
    pub(super) origins: HashMap<AreaKey, Option<String>>,
    pub(super) entries: HashMap<AreaKey, Option<Bytes>>,
    /// Where in which pack each entry's bytes are; `None` is an entry in a file of its own.
    pub(super) packed: HashMap<AreaKey, Option<(u64, u64)>>,
    /// The chunk index of each entry whose index was written or removed here: for those keys
    /// this, not the database, says where their chunks are.
    pub(super) members: HashMap<AreaKey, Option<Members>>,
    /// Where each chunk `members` lists is.
    chunks: HashMap<[u8; 32], Vec<ChunkLocation>>,
}

impl Held {
    /// The bytes held.
    ///
    /// # Errors
    /// The log could not be read.
    pub(super) fn bytes(&self) -> io::Result<Vec<u8>> {
        match self {
            Self::Bytes(bytes) => Ok(bytes.to_vec()),
            Self::Logged { log, at, len } => {
                let mut bytes = vec![0; *len];
                log.read_exact_at(&mut bytes, *at)?;
                Ok(bytes)
            }
        }
    }

    /// The bytes held, failing legibly rather than as a blob that is merely absent.
    #[expect(clippy::panic, reason = "the log holds the only copy")]
    pub(super) fn into_vec(self) -> Vec<u8> {
        match self.bytes() {
            Ok(bytes) => bytes,
            Err(error) => panic!("the area's log lost bytes it recorded: {error}"),
        }
    }
}

impl Overlay {
    /// A layer whose commits are in `log`.
    pub(super) fn logged_to(log: Option<Arc<File>>) -> Self {
        Self {
            log,
            ..Self::default()
        }
    }

    /// Record what `write` changes, its inline blobs' and outboards' bytes at `inline_at` and
    /// `outboard_at` in this layer's log, in the order the write lists them, or copied when the
    /// iterators have no more.
    pub(super) fn record(
        &mut self,
        write: &Write<'_>,
        inline_at: &mut impl Iterator<Item = u64>,
        outboard_at: &mut impl Iterator<Item = u64>,
    ) {
        match write {
            Write::Inline(blobs) => {
                for (key, bytes) in blobs {
                    let held = match (&self.log, inline_at.next()) {
                        (Some(log), Some(at)) => Held::Logged {
                            log: Arc::clone(log),
                            at,
                            len: bytes.len(),
                        },
                        _ => Held::Bytes(Bytes::copy_from_slice(bytes)),
                    };
                    self.inline.insert(*key, Some(held));
                }
            }
            Write::RemoveInline(key) => {
                self.inline.insert(*key, None);
            }
            Write::Outboard(key, data) => {
                let held = match (&self.log, outboard_at.next()) {
                    (Some(log), Some(at)) => Held::Logged {
                        log: Arc::clone(log),
                        at,
                        len: data.len(),
                    },
                    _ => Held::Bytes(Bytes::copy_from_slice(data)),
                };
                self.outboards.insert(*key, Some(held));
            }
            Write::Reference(tag, key) => {
                self.references.insert(tag.clone().into_owned(), *key);
            }
            Write::Chunks(key, chunks) => self.set_members(*key, Some(Arc::from(chunks.as_ref()))),
            Write::Origin(key, origin) => {
                self.origins.insert(*key, Some(origin.clone().into_owned()));
            }
            Write::Entries(states) => {
                for (key, state) in states {
                    self.entries
                        .insert(*key, Some(Bytes::copy_from_slice(state)));
                }
            }
            Write::Unpersist(key) => {
                self.entries.insert(*key, None);
                self.outboards.insert(*key, None);
                self.origins.insert(*key, None);
                self.set_members(*key, None);
                self.packed.insert(*key, None);
            }
            Write::Packed(key, at) => {
                self.packed.insert(*key, *at);
            }
            Write::Batch(writes) => {
                for write in writes {
                    self.record(write, inline_at, outboard_at);
                }
            }
        }
    }

    fn set_members(&mut self, key: AreaKey, members: Option<Members>) {
        if let Some(Some(old)) = self.members.get(&key) {
            for (hash, _, _) in old.iter() {
                if let Some(locations) = self.chunks.get_mut(hash) {
                    locations.retain(|location| location.key != key);
                    if locations.is_empty() {
                        self.chunks.remove(hash);
                    }
                }
            }
        }
        if let Some(members) = &members {
            for (hash, offset, len) in members.iter() {
                self.chunks.entry(*hash).or_default().push(ChunkLocation {
                    key,
                    offset: *offset,
                    len: *len,
                });
            }
        }
        self.members.insert(key, members);
    }

    /// Where chunk `hash` is, as the entries whose index this layer holds say.
    pub(super) fn chunk(&self, hash: &[u8; 32]) -> &[ChunkLocation] {
        self.chunks.get(hash).map_or(&[], Vec::as_slice)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.inline.is_empty()
            && self.outboards.is_empty()
            && self.references.is_empty()
            && self.origins.is_empty()
            && self.entries.is_empty()
            && self.packed.is_empty()
            && self.members.is_empty()
    }

    /// Write what this layer holds into the database in `txn`.
    pub(super) fn checkpoint(&self, txn: &redb::WriteTransaction) -> std::io::Result<()> {
        let mut table = txn.open_table(INLINE).map_err(db_error)?;
        for (key, held) in &self.inline {
            match held {
                Some(held) => {
                    let bytes = held.bytes()?;
                    drop(table.insert(*key, bytes.as_slice()).map_err(db_error)?);
                }
                None => drop(table.remove(*key).map_err(db_error)?),
            }
        }
        drop(table);
        let mut table = txn.open_table(OUTBOARDS).map_err(db_error)?;
        for (key, held) in &self.outboards {
            match held {
                Some(held) => {
                    let bytes = held.bytes()?;
                    drop(table.insert(*key, bytes.as_slice()).map_err(db_error)?);
                }
                None => drop(table.remove(*key).map_err(db_error)?),
            }
        }
        drop(table);
        let mut table = txn.open_table(REFERENCE_TAGS).map_err(db_error)?;
        for (tag, key) in &self.references {
            table.insert(tag.as_str(), *key).map_err(db_error)?;
        }
        drop(table);
        let mut table = txn.open_table(ORIGINS).map_err(db_error)?;
        for (key, origin) in &self.origins {
            match origin {
                Some(origin) => drop(table.insert(*key, origin.as_str()).map_err(db_error)?),
                None => drop(table.remove(*key).map_err(db_error)?),
            }
        }
        drop(table);
        let mut table = txn.open_table(ENTRIES).map_err(db_error)?;
        for (key, state) in &self.entries {
            match state {
                Some(state) => drop(table.insert(*key, state.as_ref()).map_err(db_error)?),
                None => drop(table.remove(*key).map_err(db_error)?),
            }
        }
        drop(table);
        let mut table = txn.open_table(PACKED).map_err(db_error)?;
        for (key, at) in &self.packed {
            match at {
                Some(at) => drop(table.insert(*key, *at).map_err(db_error)?),
                None => drop(table.remove(*key).map_err(db_error)?),
            }
        }
        drop(table);
        let mut members = txn.open_table(MEMBERS).map_err(db_error)?;
        let mut index = txn.open_multimap_table(CHUNKS).map_err(db_error)?;
        for (key, listed) in &self.members {
            // The locations the database held for the entry go before the ones this layer has.
            let old = members
                .remove(*key)
                .map_err(db_error)?
                .map(|old| old.value().to_vec());
            for member in old.iter().flat_map(|old| old.chunks_exact(76)) {
                let (hash, location) = member.split_at(32);
                if let (Ok(hash), Ok(location)) =
                    (<[u8; 32]>::try_from(hash), <[u8; 44]>::try_from(location))
                {
                    index.remove(hash, location).map_err(db_error)?;
                }
            }
            let Some(listed) = listed else { continue };
            let mut encoded = Vec::with_capacity(listed.len().saturating_mul(76));
            for (hash, offset, len) in listed.iter() {
                let location = ChunkLocation {
                    key: *key,
                    offset: *offset,
                    len: *len,
                }
                .encode();
                index.insert(*hash, location).map_err(db_error)?;
                encoded.extend_from_slice(hash);
                encoded.extend_from_slice(&location);
            }
            members.insert(*key, encoded.as_slice()).map_err(db_error)?;
        }
        Ok(())
    }
}

/// The layer commits are recorded in, and the one a checkpoint is writing into the database.
#[derive(Default)]
pub(super) struct Layers {
    pub(super) current: Overlay,
    /// The layer a checkpoint took, until the database holds it; one that failed stays here
    /// for the next checkpoint to write again.
    pub(super) checkpointing: Option<Arc<Overlay>>,
}

impl Layers {
    /// What the newest layer that knows of it says, if any does.
    pub(super) fn find<T>(&self, look: impl Fn(&Overlay) -> Option<T>) -> Option<T> {
        look(&self.current).or_else(|| self.checkpointing.as_deref().and_then(look))
    }

    /// Each layer, newest first.
    pub(super) fn each(&self) -> impl Iterator<Item = &Overlay> {
        std::iter::once(&self.current).chain(self.checkpointing.as_deref())
    }

    /// Whether a layer holds the chunk index of `key`, so the database's is not its index.
    pub(super) fn owns_members(&self, key: &AreaKey) -> bool {
        self.each().any(|layer| layer.members.contains_key(key))
    }
}
