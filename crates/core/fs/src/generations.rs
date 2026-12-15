//! How far a store's writes reached the disk. Each write takes the next number once it is in
//! what a sync takes, and a sync publishes the number of the last write counted before it began
//! once it ended: every write up to that one is on the disk.
//!
//! What depends on a write being on the disk (an `fsync`) captures the number of the last write
//! and waits for a sync to publish it. With no sync under way, the first to wait syncs the store
//! itself, and the others wait for that sync to end: a sync that began before their writes were
//! counted may not hold them, and one that returned before it ended would answer for them early.
//!
//! A store opens with one write counted that no sync published: what an earlier run left
//! unsynced is on the disk only once the first sync after opening ended.
//!
//! A sync that failed may have lost what it took, and one after it that succeeds says nothing of
//! that: the disk may have dropped the pages a failed `fsync` covered and count them clean. The
//! store is failed from then on ([`Generations::fail`]): every wait and write after errors, so
//! nothing is answered as on the disk, until the store is opened again, which checks what its
//! log names against the disk. That happens on the device's next start.

use std::io;
use std::sync::{Condvar, Mutex, PoisonError};

use tilo_lock::MutexRecover as _;

#[derive(Debug)]
pub(crate) struct Generations {
    state: Mutex<State>,
    /// Told when a sync ends, for its waiters.
    ended: Condvar,
    /// Whether the store failed, for whoever tells a person ([`Self::failures`]).
    failed: tokio::sync::watch::Sender<bool>,
}

#[derive(Debug)]
struct State {
    written: u64,
    /// Every write up to this one is on the disk.
    synced: u64,
    syncing: bool,
    /// Why a sync failed, once one did.
    failed: Option<String>,
}

impl Default for Generations {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                written: 1,
                synced: 0,
                syncing: false,
                failed: None,
            }),
            ended: Condvar::new(),
            failed: tokio::sync::watch::channel(false).0,
        }
    }
}

/// Ends a sync under way when dropped, a panic in it too.
struct Ends<'a>(&'a Generations);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.state.lock_recover().syncing = false;
        self.0.ended.notify_all();
    }
}

impl State {
    fn check(&self) -> io::Result<()> {
        self.failed.as_ref().map_or(Ok(()), |why| {
            Err(io::Error::other(format!(
                "a sync of this store failed ({why}): what it held may not be on the disk, and it \
                 takes nothing more until it is opened again"
            )))
        })
    }
}

impl Generations {
    /// Count a write. The caller holds the lock a sync takes its writes under, so a sync that
    /// begins after this covers it.
    pub(crate) fn wrote(&self) {
        let mut state = self.state.lock_recover();
        state.written = state.written.saturating_add(1);
    }

    /// The number of the last write.
    pub(crate) fn written(&self) -> u64 {
        self.state.lock_recover().written
    }

    /// Whether the store takes writes: not once a sync failed.
    ///
    /// # Errors
    /// A sync failed ([`Self::fail`]).
    pub(crate) fn check(&self) -> io::Result<()> {
        self.state.lock_recover().check()
    }

    /// A sync failed with `error`: what it took may be lost, so nothing is answered as on the
    /// disk from now on.
    pub(crate) fn fail(&self, error: &io::Error) {
        let mut state = self.state.lock_recover();
        if state.failed.is_none() {
            tracing::error!(%error, "a sync failed: the store takes nothing more until it opens again");
            state.failed = Some(error.to_string());
        }
        drop(state);
        self.failed.send_replace(true);
        self.ended.notify_all();
    }

    /// Whether the store failed, each time that changes.
    pub(crate) fn failures(&self) -> tokio::sync::watch::Receiver<bool> {
        self.failed.subscribe()
    }

    /// A sync made every write up to `to` durable, unless a sync beside it, which takes no
    /// number, failed meanwhile.
    fn publish(&self, to: u64) -> io::Result<()> {
        let mut state = self.state.lock_recover();
        let checked = state.check();
        if checked.is_ok() {
            state.synced = state.synced.max(to);
        }
        drop(state);
        checked
    }

    /// Wait until every write up to `written` is on the disk: for the sync under way, and then
    /// for one made here with `sync` when that one began before them.
    ///
    /// # Errors
    /// The sync made here failed, or a sync of this store did ([`Self::fail`]).
    pub(crate) fn wait(
        &self,
        written: u64,
        sync: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let mut state = self.state.lock_recover();
        loop {
            state.check()?;
            if state.synced >= written {
                return Ok(());
            }
            if !state.syncing {
                state.syncing = true;
                let to = state.written;
                drop(state);
                let ends = Ends(self);
                let synced = sync().and_then(|()| self.publish(to));
                drop(ends);
                return synced;
            }
            tracing::trace!("a sync waits for the one under way");
            state = self
                .ended
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}
