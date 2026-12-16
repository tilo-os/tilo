//! How far a store's writes reached the disk: each write takes the next number, and a sync
//! publishes the number of the last write it made durable. What depends on a write being on the
//! disk (a record that names its bytes going out) takes the write's number and, unless a sync
//! published it already, syncs the store itself: a sync's own answer, never a wait on another
//! sync that may fail or never come, tells it the write is on the disk.

use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Default)]
pub(crate) struct Generations {
    written: AtomicU64,
    synced: AtomicU64,
}

impl Generations {
    /// Count a write. The caller holds the lock a sync takes its writes under, so a sync that
    /// reads [`Self::written`] under it covers this write exactly when the count says so.
    pub(crate) fn wrote(&self) {
        self.written.fetch_add(1, Ordering::SeqCst);
    }

    /// The number of the last write.
    pub(crate) fn written(&self) -> u64 {
        self.written.load(Ordering::SeqCst)
    }

    /// Every write up to `written` is on the disk.
    pub(crate) fn synced(&self, written: u64) {
        self.synced.fetch_max(written, Ordering::SeqCst);
    }

    /// Whether a sync published every write up to `written`.
    pub(crate) fn covers(&self, written: u64) -> bool {
        self.synced.load(Ordering::SeqCst) >= written
    }
}
