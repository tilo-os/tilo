//! Per-inode staging of FUSE writes.
//!
//! A stage holds what writers changed, not a copy of the file. Bytes that
//! were written (or later filled in) live in a backing: memory, or a sparse
//! file in the mount's stage directory once the stage grows past
//! [`MEMORY_STAGE_MAX`] or the mount's memory budget, so a large write never
//! has to fit in RAM while the small files a copy writes cost no file of their
//! own. Every other byte below the stage's length is the committed content
//! the stage was opened over (its base) at the same offset.
//!
//! Opening a stage, writing to it and truncating it therefore never read the
//! base, so they never wait on a peer. Only a read of a range nobody wrote
//! and the commit, which needs every byte, read the base, and only the
//! ranges that are still missing.
//!
//! Invariant: every byte below `len` that is not in `valid` lies below the
//! base's length. Truncation removes ranges; growing the stage (a write past
//! the end, or a larger `set_len`) marks the new bytes valid, and the backing
//! reads zeros there.

use std::io;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tilo_files::native::FileAt as _;

use iroh_blobs::Hash;

use bytes::Bytes;

use super::VersionSource;
use crate::content::RangeSet;
use crate::hydration::Hydrator;
use tilo_lock::MutexRecover as _;

/// File names of stage files, so a restart can remove what a crash left.
pub(super) const STAGE_FILE_PREFIX: &str = "stage-";

/// How large a stage with a stage directory grows in memory before its bytes move into a file
/// there: most files a copy writes are smaller, and a stage file's create, link and unlink cost
/// more than the file's bytes do.
pub(super) const MEMORY_STAGE_MAX: u64 = 256 * 1024;

/// One inode's stage, shared by every FUSE worker that touches the inode.
pub(super) type SharedStage = Arc<Stage>;

pub struct Stage {
    inner: Mutex<WriteStage>,
    /// The stage's length, readable while a commit holds the lock, so
    /// `stat` of a file being committed does not wait for the commit.
    len: AtomicU64,
}

impl Stage {
    /// Lock the stage. A poisoned stage still holds the bytes writers were
    /// acknowledged for, so it is used rather than dropped.
    pub(super) fn lock(&self) -> MutexGuard<'_, WriteStage> {
        self.inner.lock_recover()
    }

    pub(super) fn len(&self) -> u64 {
        self.len.load(Ordering::Acquire)
    }

    /// Publish the length of `stage`, this stage's locked contents, after a
    /// write or truncation changed it.
    pub(super) fn note_len(&self, stage: &WriteStage) {
        self.len.store(stage.len, Ordering::Release);
    }
}

/// The writes staged for one inode and the content they apply to.
pub struct WriteStage {
    backing: Backing,
    len: u64,
    valid: RangeSet,
    base: Option<Hash>,
    workspace: Option<collab_types::WorkspaceId>,
    /// Where a memory stage moves its bytes into a file once it outgrows memory; `None` for a
    /// file-backed stage and a mount that stages only in memory.
    spill: Option<std::path::PathBuf>,
    /// The stage's file is now a content entry: a commit moved it into the store. The stage's
    /// open file still reads the committed bytes, so reads answer from it, but a write must open
    /// a stage of its own rather than change bytes a version is named by.
    retired: bool,
}

/// Shared by all memory stages of one mount. Reservations include deferred
/// zero filling and stay charged until the backing drops: truncating a Vec
/// does not release its allocation. No inode or global map lock is needed.
#[derive(Default)]
pub(super) struct MemoryBudget {
    reserved: AtomicU64,
}

struct MemoryBacking {
    bytes: Vec<u8>,
    /// `bytes` moved into a `Bytes` and handed to a content store as the version it committed:
    /// the store and this stage share one buffer, so a read of the open file sees the committed
    /// bytes. Staging more bytes copies them back once.
    shared: Option<Bytes>,
    budget: Arc<MemoryBudget>,
    reserved: u64,
}

impl MemoryBacking {
    /// The backing's bytes.
    fn now(&self) -> &[u8] {
        self.shared.as_deref().unwrap_or(&self.bytes)
    }

    /// The bytes as shared, owned bytes: moved out of the stage the first time, a clone after a
    /// version was committed from them. The store keeps them without copying.
    fn share(&mut self) -> Bytes {
        if let Some(shared) = &self.shared {
            return shared.clone();
        }
        let shared = Bytes::from(std::mem::take(&mut self.bytes));
        self.shared = Some(shared.clone());
        shared
    }

    /// The bytes as a writable buffer again, copied back only when a store still holds them.
    fn writable(&mut self) {
        let Some(shared) = self.shared.take() else {
            return;
        };
        self.bytes = match shared.try_into_mut() {
            Ok(bytes) => Vec::from(bytes),
            Err(shared) => shared.to_vec(),
        };
    }

    fn reserve(&mut self, len: u64) -> io::Result<()> {
        super::check_staged_size(len).map_err(crate::errno::error)?;
        let growth = len.saturating_sub(self.reserved);
        if growth == 0 {
            return Ok(());
        }
        let mut total = self.budget.reserved.load(Ordering::Acquire);
        loop {
            super::check_staged_growth(total, growth).map_err(crate::errno::error)?;
            match self.budget.reserved.compare_exchange_weak(
                total,
                total.saturating_add(growth),
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.reserved = len;
                    return Ok(());
                }
                Err(current) => total = current,
            }
        }
    }

    fn resize(&mut self, len: u64) -> io::Result<()> {
        if self.shared.is_some() && self.now().len() as u64 == len {
            return Ok(());
        }
        self.writable();
        let old_reservation = self.reserved;
        self.reserve(len)?;
        let result = resize_bytes(&mut self.bytes, len);
        if result.is_err() {
            self.budget.reserved.fetch_sub(
                self.reserved.saturating_sub(old_reservation),
                Ordering::AcqRel,
            );
            self.reserved = old_reservation;
        }
        result
    }
}

impl Drop for MemoryBacking {
    fn drop(&mut self) {
        // Free before returning the reservation to concurrent writers.
        drop(std::mem::take(&mut self.bytes));
        drop(self.shared.take());
        self.budget
            .reserved
            .fetch_sub(self.reserved, Ordering::AcqRel);
    }
}

fn resize_bytes(bytes: &mut Vec<u8>, len: u64) -> io::Result<()> {
    let len = usize::try_from(len).map_err(|_| crate::errno::error(libc::EFBIG))?;
    if len > bytes.len() {
        bytes
            .try_reserve_exact(len.saturating_sub(bytes.len()))
            .map_err(|_| crate::errno::error(libc::ENOSPC))?;
    }
    bytes.resize(len, 0);
    Ok(())
}

enum Backing {
    /// Bytes at their file offsets; shorter than `len` when the tail is
    /// zeros or still the base's.
    Memory(MemoryBacking),
    /// A private, sparse file removed when the stage is dropped.
    File(tempfile::NamedTempFile),
}

impl WriteStage {
    pub(super) fn empty(budget: Arc<MemoryBudget>) -> Self {
        Self {
            backing: Backing::Memory(MemoryBacking {
                bytes: Vec::new(),
                shared: None,
                budget,
                reserved: 0,
            }),
            len: 0,
            valid: RangeSet::new(),
            base: None,
            workspace: None,
            spill: None,
            retired: false,
        }
    }

    /// A stage holding all of `bytes`: what a test starts a stage from.
    #[cfg(test)]
    pub(super) fn complete(
        bytes: &[u8],
        base: Option<Hash>,
        budget: Arc<MemoryBudget>,
    ) -> io::Result<Self> {
        let mut stage = Self::empty(budget);
        stage.write(0, bytes)?;
        stage.base = base;
        Ok(stage)
    }

    /// A stage over `base_len` bytes of committed content `base`, of which
    /// nothing is read yet. With `dir` the backing is a sparse file there once
    /// the stage is larger than [`MEMORY_STAGE_MAX`], and memory until then.
    ///
    /// # Errors
    ///
    /// Returns an error when the stage file cannot be created.
    pub(super) fn over(
        base: Option<Hash>,
        base_len: u64,
        dir: Option<&Path>,
        budget: Arc<MemoryBudget>,
    ) -> io::Result<Self> {
        let len = if base.is_some() { base_len } else { 0 };
        let (backing, spill) = match dir {
            Some(dir) if len > MEMORY_STAGE_MAX => {
                let file = tempfile::Builder::new()
                    .prefix(STAGE_FILE_PREFIX)
                    .tempfile_in(dir)?;
                // A new file is empty already: a new file's stage costs no truncate.
                if len > 0 {
                    file.as_file().set_len(len)?;
                }
                (Backing::File(file), None)
            }
            dir => (
                Backing::Memory(MemoryBacking {
                    bytes: Vec::new(),
                    shared: None,
                    budget,
                    reserved: 0,
                }),
                dir.map(Path::to_path_buf),
            ),
        };
        Ok(Self {
            backing,
            len,
            valid: RangeSet::new(),
            base,
            workspace: None,
            spill,
            retired: false,
        })
    }

    /// Make room for the stage to be `len` bytes long: a memory stage that may spill moves its
    /// bytes into a file in its stage directory once `len` is past [`MEMORY_STAGE_MAX`] or the
    /// mount's memory budget cannot hold it. A stage whose file cannot be made stays in memory,
    /// under the memory stages' limits.
    fn make_room(&mut self, len: u64) -> io::Result<()> {
        let Backing::Memory(memory) = &mut self.backing else {
            return Ok(());
        };
        let Some(dir) = self.spill.as_deref() else {
            return Ok(());
        };
        if len <= MEMORY_STAGE_MAX && memory.reserve(len).is_ok() {
            return Ok(());
        }
        let file = match tempfile::Builder::new()
            .prefix(STAGE_FILE_PREFIX)
            .tempfile_in(dir)
        {
            Ok(file) => file,
            Err(error) => {
                eprintln!("could not open a file-backed write stage ({error}); staging in memory");
                self.spill = None;
                return Ok(());
            }
        };
        file.as_file().write_all_at(memory.now(), 0)?;
        // Past what memory held, the stage reads zeros or the base's bytes, as a sparse file's
        // tail does.
        if self.len > memory.now().len() as u64 {
            file.as_file().set_len(self.len)?;
        }
        self.backing = Backing::File(file);
        self.spill = None;
        Ok(())
    }

    pub(super) fn with_workspace(mut self, workspace: Option<collab_types::WorkspaceId>) -> Self {
        self.workspace = workspace;
        self
    }

    pub(super) fn workspace(&self) -> Option<collab_types::WorkspaceId> {
        self.workspace
    }

    pub(super) fn shared(self) -> SharedStage {
        Arc::new(Stage {
            len: AtomicU64::new(self.len),
            inner: Mutex::new(self),
        })
    }

    #[cfg(test)]
    pub(super) const fn len(&self) -> u64 {
        self.len
    }

    pub(super) const fn base(&self) -> Option<Hash> {
        self.base
    }

    /// Whether the stage keeps its bytes in a file rather than in memory.
    pub(super) const fn is_file_backed(&self) -> bool {
        matches!(self.backing, Backing::File(_))
    }

    /// Whether this stage handed its file to the store as a content entry: it reads the committed
    /// bytes and a write opens a stage of its own.
    pub(super) const fn retired(&self) -> bool {
        self.retired
    }

    /// The stage's file is a content entry now; nothing may write it again.
    pub(super) const fn retire(&mut self) {
        self.retired = true;
    }

    /// Ranges below `len` that are still the base's.
    pub(super) fn gaps(&self) -> Vec<Range<u64>> {
        self.valid.missing(&(0..self.len))
    }

    fn gaps_in(&self, range: &Range<u64>) -> Vec<Range<u64>> {
        self.valid.missing(range)
    }

    /// Whether every byte is in the backing, so the stage can be committed.
    pub(super) fn is_complete(&self) -> bool {
        self.gaps().is_empty()
    }

    pub(super) fn write(&mut self, offset: u64, data: &[u8]) -> io::Result<()> {
        let end = offset
            .checked_add(data.len() as u64)
            .ok_or_else(|| crate::errno::error(libc::EINVAL))?;
        self.make_room(self.len.max(end))?;
        let previous_reservation = if let Backing::Memory(memory) = &mut self.backing {
            // Even a small write into a huge base eventually materializes the
            // whole memory stage at commit. Refuse it before allocating.
            let previous = memory.reserved;
            memory.reserve(self.len.max(end))?;
            Some(previous)
        } else {
            None
        };
        if let Err(error) = self.put(offset, data) {
            if let (Backing::Memory(memory), Some(previous)) =
                (&mut self.backing, previous_reservation)
            {
                memory
                    .budget
                    .reserved
                    .fetch_sub(memory.reserved.saturating_sub(previous), Ordering::AcqRel);
                memory.reserved = previous;
            }
            return Err(error);
        }
        if offset > self.len {
            // The hole between the old end and the write reads as zeros.
            self.valid.insert(self.len..offset);
        }
        self.valid.insert(offset..end);
        self.len = self.len.max(end);
        Ok(())
    }

    /// Append `data` at the stage's current end, which is the file's real
    /// length whether or not the writer knows it.
    pub(super) fn append(&mut self, data: &[u8]) -> io::Result<()> {
        let offset = self.len;
        self.write(offset, data)
    }

    /// Truncate or extend to `len` bytes; an extension reads as zeros.
    pub(super) fn set_len(&mut self, len: u64) -> io::Result<()> {
        self.make_room(len)?;
        if let Backing::Memory(memory) = &mut self.backing {
            memory.reserve(len)?;
        }
        if len < self.len {
            match &mut self.backing {
                Backing::Memory(memory) => {
                    memory.writable();
                    memory
                        .bytes
                        .truncate(usize::try_from(len).unwrap_or(usize::MAX));
                }
                Backing::File(file) => file.as_file().set_len(len)?,
            }
            self.valid.truncate(len);
        } else if len > self.len {
            if let Backing::File(file) = &self.backing {
                file.as_file().set_len(len)?;
            }
            self.valid.insert(self.len..len);
        }
        self.len = len;
        Ok(())
    }

    /// Store `bytes`, read from the base at `offset`, where the stage still
    /// lacks them. Ranges written or truncated away meanwhile are skipped.
    pub(super) fn fill(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        self.make_room(self.len)?;
        if let Backing::Memory(memory) = &mut self.backing {
            memory.reserve(self.len)?;
        }
        let end = offset.saturating_add(bytes.len() as u64).min(self.len);
        for gap in self.gaps_in(&(offset.min(end)..end)) {
            let from = usize::try_from(gap.start.saturating_sub(offset)).unwrap_or(usize::MAX);
            let to = usize::try_from(gap.end.saturating_sub(offset)).unwrap_or(usize::MAX);
            let part = bytes
                .get(from..to)
                .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            self.put(gap.start, part)?;
            self.valid.insert(gap);
        }
        Ok(())
    }

    fn put(&mut self, offset: u64, data: &[u8]) -> io::Result<()> {
        match &mut self.backing {
            Backing::Memory(memory) => {
                let start =
                    usize::try_from(offset).map_err(|_| crate::errno::error(libc::EINVAL))?;
                let end = start
                    .checked_add(data.len())
                    .ok_or_else(|| crate::errno::error(libc::EINVAL))?;
                // Bytes a commit shared with the store belong to it too: take them back, copying
                // them only when the store still holds them.
                memory.writable();
                // A hole before the write reads as zeros; the bytes the write covers are copied
                // as they are, never zeroed first and written over.
                if memory.bytes.len() < start {
                    memory.resize(start as u64)?;
                }
                let have = memory.bytes.len().saturating_sub(start).min(data.len());
                if have > 0 {
                    memory
                        .bytes
                        .get_mut(start..start.saturating_add(have))
                        .ok_or_else(|| crate::errno::error(libc::EINVAL))?
                        .copy_from_slice(data.get(..have).unwrap_or_default());
                }
                let rest = data.get(have..).unwrap_or_default();
                if !rest.is_empty() {
                    let additional = end.saturating_sub(memory.bytes.len());
                    memory
                        .bytes
                        .try_reserve_exact(additional)
                        .map_err(|_| crate::errno::error(libc::ENOSPC))?;
                    memory.bytes.extend_from_slice(rest);
                }
                Ok(())
            }
            Backing::File(file) => file.as_file().write_all_at(data, offset),
        }
    }

    /// The backing's bytes in `range` (clipped to `len`); gaps read as zeros
    /// and are the caller's to fill from the base.
    fn read_backing(&self, range: &Range<u64>) -> io::Result<Vec<u8>> {
        let end = range.end.min(self.len);
        let start = range.start.min(end);
        let want = usize::try_from(end.saturating_sub(start))
            .map_err(|_| crate::errno::error(libc::EINVAL))?;
        let mut out = Vec::new();
        resize_bytes(&mut out, want as u64)?;
        match &self.backing {
            Backing::Memory(memory) => {
                let bytes = memory.now();
                let from = usize::try_from(start)
                    .unwrap_or(usize::MAX)
                    .min(bytes.len());
                let to = from.saturating_add(want).min(bytes.len());
                if let (Some(src), Some(dst)) =
                    (bytes.get(from..to), out.get_mut(..to.saturating_sub(from)))
                {
                    dst.copy_from_slice(src);
                }
            }
            Backing::File(file) => {
                let mut done = 0_usize;
                while let Some(rest) = out.get_mut(done..).filter(|rest| !rest.is_empty()) {
                    // A file shorter than `len` reads as zeros past its end.
                    match file
                        .as_file()
                        .read_at(rest, start.saturating_add(done as u64))
                    {
                        Ok(0) => break,
                        Ok(n) => done = done.saturating_add(n),
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Ok(out)
    }

    /// Up to `size` bytes from `offset`: what the stage holds, with the ranges
    /// that are still the base's listed for the caller to read.
    pub(super) fn read(&self, offset: u64, size: u64) -> io::Result<StagedRead> {
        let end = offset.saturating_add(size).min(self.len);
        let start = offset.min(end);
        let bytes = self.read_backing(&(start..end))?;
        let gaps = self.gaps_in(&(start..end));
        if gaps.is_empty() {
            return Ok(StagedRead::Ready(bytes));
        }
        let base = self
            .base
            .ok_or_else(|| io::Error::other("staged file lacks bytes but has no base content"))?;
        Ok(StagedRead::Missing(MissingRanges {
            bytes,
            start,
            base,
            workspace: self.workspace,
            gaps,
        }))
    }

    /// The complete content as a version source; the stage must be complete. `adopt` lets the
    /// store take a file-backed stage's file as the content entry itself.
    pub(super) fn source(&mut self, adopt: bool) -> io::Result<VersionSource<'_>> {
        if !self.is_complete() {
            return Err(io::Error::other("staged file still lacks base content"));
        }
        let len = self.len;
        match &mut self.backing {
            Backing::Memory(memory) => {
                memory.resize(len)?;
                Ok(VersionSource::Bytes(memory.now()))
            }
            Backing::File(file) => {
                // Only a stage cut short or extended past its writes needs its file's length
                // set: a truncate of a file already that long still costs the filesystem a
                // transaction, once for every file a checkout closes.
                let file_len = file.as_file().metadata()?.len();
                if file_len != len {
                    file.as_file().set_len(len)?;
                }
                Ok(VersionSource::File {
                    path: file.path(),
                    manifest: None,
                    adopt,
                })
            }
        }
    }

    /// The complete content for a commit; the stage must be complete. A memory stage's bytes are
    /// handed over shared, so the store keeps the version's chunks as views of them and neither
    /// this stage nor the store copies the file again; the stage still reads them, and staging
    /// more bytes takes them back. A file-backed stage hands its file over as [`Self::source`]
    /// does, `adopt` letting the store take it as the content entry itself.
    pub(super) fn commit_source(&mut self, adopt: bool) -> io::Result<VersionSource<'_>> {
        if !self.is_complete() {
            return Err(io::Error::other("staged file still lacks base content"));
        }
        if self.is_file_backed() {
            return self.source(adopt);
        }
        let len = self.len;
        let Backing::Memory(memory) = &mut self.backing else {
            return Err(io::Error::other(
                "a stage without a backing cannot be committed",
            ));
        };
        memory.resize(len)?;
        Ok(VersionSource::Shared(memory.share()))
    }

    /// The complete content in one buffer: what a test reads a stage back as.
    ///
    /// # Errors
    ///
    /// As [`Self::source`], or when the file cannot be read.
    #[cfg(test)]
    pub(super) fn contiguous(&mut self) -> io::Result<std::borrow::Cow<'_, [u8]>> {
        match self.source(false)? {
            VersionSource::Bytes(bytes) => Ok(std::borrow::Cow::Borrowed(bytes)),
            VersionSource::Shared(bytes) => Ok(std::borrow::Cow::Owned(bytes.into())),
            VersionSource::File { path, .. } => std::fs::read(path).map(std::borrow::Cow::Owned),
        }
    }

    /// The blake3 hash of the complete content, read in bounded memory.
    ///
    /// # Errors
    ///
    /// As [`Self::source`], or when the file cannot be read.
    pub(super) fn digest(&mut self) -> io::Result<blake3::Hash> {
        match self.source(false)? {
            VersionSource::Bytes(bytes) => Ok(blake3::hash(bytes)),
            VersionSource::Shared(bytes) => Ok(blake3::hash(&bytes)),
            VersionSource::File { path, .. } => {
                crate::unsaved::file_digest(path).map(|(digest, _)| digest)
            }
        }
    }

    /// The first `size` bytes, which must be in the backing.
    pub(super) fn prefix(&self, size: u64) -> io::Result<Vec<u8>> {
        match self.read(0, size)? {
            StagedRead::Ready(bytes) => Ok(bytes),
            StagedRead::Missing(_) => Err(io::Error::other("staged prefix is incomplete")),
        }
    }
}

pub(super) enum StagedRead {
    /// Every byte was staged (or local base content).
    Ready(Vec<u8>),
    /// Some ranges must still be read from the base.
    Missing(MissingRanges),
}

/// A read of a stage whose bytes are partly the base's.
pub(super) struct MissingRanges {
    bytes: Vec<u8>,
    start: u64,
    base: Hash,
    workspace: Option<collab_types::WorkspaceId>,
    gaps: Vec<Range<u64>>,
}

impl MissingRanges {
    fn place(&mut self, gap: &Range<u64>, part: &[u8]) -> io::Result<()> {
        let from = usize::try_from(gap.start.saturating_sub(self.start)).unwrap_or(usize::MAX);
        let to = usize::try_from(gap.end.saturating_sub(self.start)).unwrap_or(usize::MAX);
        let dst = self
            .bytes
            .get_mut(from..to)
            .filter(|dst| dst.len() == part.len())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "committed content is shorter than the file it backs",
                )
            })?;
        dst.copy_from_slice(part);
        Ok(())
    }

    /// The bytes, when every missing range is local. Never touches the
    /// network; `Err(self)` when a range would have to come from a peer.
    pub(super) async fn finish_local(mut self, hydrator: &Hydrator) -> Result<Vec<u8>, Self> {
        let mut parts = Vec::with_capacity(self.gaps.len());
        for gap in &self.gaps {
            let len = gap.end.saturating_sub(gap.start);
            match hydrator
                .read_local_scoped(self.base, gap.start, len, self.workspace)
                .await
            {
                Some(part) => parts.push(part),
                None => return Err(self),
            }
        }
        let gaps = std::mem::take(&mut self.gaps);
        for (gap, part) in gaps.iter().zip(&parts) {
            if self.place(gap, part).is_err() {
                self.gaps = gaps;
                return Err(self);
            }
        }
        Ok(self.bytes)
    }

    /// The bytes, reading the missing ranges from the base (from a peer when
    /// they are not local).
    ///
    /// # Errors
    ///
    /// Returns an error when a range cannot be hydrated.
    pub(super) async fn finish(mut self, hydrator: &Hydrator) -> io::Result<Vec<u8>> {
        let gaps = std::mem::take(&mut self.gaps);
        for gap in &gaps {
            let len = gap.end.saturating_sub(gap.start);
            let part = hydrator
                .read_scoped(self.base, gap.start, len, self.workspace)
                .await
                .map_err(|error| io::Error::other(error.to_string()))?;
            self.place(gap, &part)?;
        }
        Ok(self.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_of(stage: &mut WriteStage) -> Vec<u8> {
        stage.contiguous().unwrap().into_owned()
    }

    tilo_test_env::scenario! {
        fn a_write_stage_is_budgeted_bounded_and_tracks_its_ranges;

        phase concurrent_memory_stages_share_one_budget_and_charge_document_copies;
        {
            let budget = Arc::new(MemoryBudget::default());
            let stages = std::thread::scope(|scope| {
                let workers: [_; 3] = std::array::from_fn(|_| {
                    let budget = Arc::clone(&budget);
                    scope.spawn(move || {
                        let mut stage = WriteStage::over(None, 0, None, budget).unwrap();
                        let result = stage.set_len(super::super::MAX_STAGED_FILE_BYTES);
                        (stage, result)
                    })
                });
                workers
                    .into_iter()
                    .map(|worker| worker.join().unwrap())
                    .collect::<Vec<_>>()
            });
            assert_eq!(
                stages.iter().filter(|(_, result)| result.is_ok()).count(),
                2
            );
            let failure = stages
                .iter()
                .find_map(|(_, result)| result.as_ref().err())
                .unwrap();
            assert_eq!(failure.raw_os_error(), Some(libc::ENOSPC));
            assert_eq!(
                budget.reserved.load(Ordering::Acquire),
                super::super::MAX_STAGED_TOTAL_BYTES
            );
            assert_eq!(
                WriteStage::complete(b"document export", None, Arc::clone(&budget))
                    .err()
                    .unwrap()
                    .raw_os_error(),
                Some(libc::ENOSPC),
            );
            drop(stages);
            assert_eq!(budget.reserved.load(Ordering::Acquire), 0);
            let mut document = WriteStage::complete(b"export", None, budget).unwrap();
            assert_eq!(bytes_of(&mut document), b"export");
        }

        phase filling_or_writing_a_huge_memory_base_fails_before_allocating;
        {
            let budget = Arc::new(MemoryBudget::default());
            let mut stage = WriteStage::over(
                Some(Hash::from([3; 32])),
                super::super::MAX_STAGED_FILE_BYTES.saturating_add(1),
                None,
                Arc::clone(&budget),
            )
            .unwrap();
            assert_eq!(
                stage.write(0, b"x").unwrap_err().raw_os_error(),
                Some(libc::EFBIG)
            );
            assert_eq!(
                stage.fill(0, b"x").unwrap_err().raw_os_error(),
                Some(libc::EFBIG)
            );
            assert_eq!(budget.reserved.load(Ordering::Acquire), 0);
            stage.set_len(1).unwrap();
            stage.fill(0, b"x").unwrap();
            assert_eq!(bytes_of(&mut stage), b"x");
        }

        phase a_stage_tracks_written_holes_truncation_and_base_ranges_in_both_backings;
        {
            let dir = tempfile::tempdir().unwrap();
            for file_backed in [false, true] {
                let base = Hash::from([3; 32]);
                let mut stage = WriteStage::over(
                    Some(base),
                    10,
                    file_backed.then(|| dir.path()),
                    Arc::new(MemoryBudget::default()),
                )
                .unwrap();
                assert!(!stage.is_file_backed(), "a small stage stays in memory");
                if file_backed {
                    // Spilled into its file before anything is written, the stage reads the
                    // same as one that stayed in memory.
                    stage.make_room(MEMORY_STAGE_MAX + 1).unwrap();
                    assert!(stage.is_file_backed());
                }
                assert_eq!(stage.gaps(), vec![0..10]);
                stage.write(4, b"ab").unwrap();
                assert_eq!(stage.gaps(), vec![0..4, 6..10]);
                // An append past the end leaves a zero hole that is not the base's.
                stage.write(12, b"Z").unwrap();
                assert_eq!(stage.len(), 13);
                assert_eq!(stage.gaps(), vec![0..4, 6..10]);
                // A truncation drops the base's tail for good; growing again reads zeros.
                stage.set_len(8).unwrap();
                stage.set_len(11).unwrap();
                assert_eq!(stage.gaps(), vec![0..4, 6..8]);
                let StagedRead::Missing(missing) = stage.read(0, 100).unwrap() else {
                    panic!("base ranges are missing");
                };
                assert_eq!(missing.gaps, vec![0..4, 6..8]);
                assert_eq!(missing.bytes.len(), 11);
                assert!(stage.source(false).is_err(), "an incomplete stage never commits");
                stage.write(0, b"W").unwrap();
                stage.fill(0, b"basebase").unwrap();
                assert!(stage.is_complete());
                assert_eq!(bytes_of(&mut stage), b"Waseabse\0\0\0");
            }
        }

        phase a_stage_with_a_directory_moves_into_a_file_when_it_outgrows_memory;
        {
            let dir = tempfile::tempdir().unwrap();
            let files = || std::fs::read_dir(dir.path()).unwrap().count();
            let budget = Arc::new(MemoryBudget::default());
            let mut small = WriteStage::over(None, 0, Some(dir.path()), Arc::clone(&budget)).unwrap();
            small.write(0, b"head").unwrap();
            small.write(10, b"tail").unwrap();
            assert!(!small.is_file_backed());
            assert_eq!(files(), 0, "a small file's stage makes no file");
            assert_eq!(budget.reserved.load(Ordering::Acquire), 14);

            let at = MEMORY_STAGE_MAX;
            small.write(at, b"!").unwrap();
            assert!(small.is_file_backed(), "a stage past the bound is a file");
            assert_eq!(files(), 1);
            assert_eq!(budget.reserved.load(Ordering::Acquire), 0, "its memory is given back");
            let mut expected = vec![0_u8; usize::try_from(at).unwrap() + 1];
            expected[..4].copy_from_slice(b"head");
            expected[10..14].copy_from_slice(b"tail");
            expected[usize::try_from(at).unwrap()] = b'!';
            assert_eq!(bytes_of(&mut small), expected);
            drop(small);
            assert_eq!(files(), 0, "the stage's file goes with it");

            // A mount whose memory budget is spent stages even a small file in its file rather
            // than refusing the write.
            budget
                .reserved
                .store(super::super::MAX_STAGED_TOTAL_BYTES, Ordering::Release);
            let mut crowded =
                WriteStage::over(None, 0, Some(dir.path()), Arc::clone(&budget)).unwrap();
            crowded.write(0, b"still written").unwrap();
            assert!(crowded.is_file_backed());
            assert_eq!(bytes_of(&mut crowded), b"still written");
        }
    }
}
