//! One workspace's replica: the one copy every part of the engine decides on.

use crate::StatePeer;
use crate::join::WorkspaceId;
use parking_lot::{Mutex, MutexGuard};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

/// One workspace's replica, held by the device whose key signs its changes.
///
/// Every part of the engine that decides something about the workspace reads
/// the same replica: the direct link admits frames into it, and the action
/// action service authorizes the devices asking for its actions against its roster.
#[derive(Clone)]
pub struct Replica(Arc<Shared>);

/// A replica's state, and the turn its writers take one at a time. A reader takes the state
/// alone; a writer takes its turn first, so a writer that lets the state go while it writes
/// what it built to disk ([`PeerGuard::unlocked`]) is still the only one writing, and a read
/// meanwhile answers from the state as it stood.
pub struct Shared {
    writers: Mutex<()>,
    state: Mutex<StatePeer>,
    /// The state as readers that keep it last copied it ([`Replica::snapshot`]): shared until a
    /// writer's turn ends, which lets it go.
    copied: Mutex<Option<Arc<StatePeer>>>,
}

impl Shared {
    /// The replica, held by its one writer.
    pub fn lock(&self) -> PeerGuard<'_> {
        let writing = self.writers.lock();
        PeerGuard {
            state: self.state.lock(),
            _writing: writing,
            copied: &self.copied,
        }
    }
}

/// The guard a replica's state is read and changed through: the writers' turn and the state.
pub struct PeerGuard<'a> {
    // Declared first, so the state is let go before the turn.
    state: MutexGuard<'a, StatePeer>,
    _writing: MutexGuard<'a, ()>,
    copied: &'a Mutex<Option<Arc<StatePeer>>>,
}

impl Drop for PeerGuard<'_> {
    /// What the writer changed is no longer what readers keep: the copy goes while the state is
    /// still held, so no reader copies the state from before the change after this.
    fn drop(&mut self) {
        *self.copied.lock() = None;
    }
}

impl PeerGuard<'_> {
    /// Run `work` with the state let go and the writers' turn kept: a change written to disk
    /// before it replaces the state is written while reads answer from the state as it stood,
    /// and no other write lands between the state the change was built from and its
    /// replacement.
    pub fn unlocked<T>(&mut self, work: impl FnOnce() -> T) -> T {
        MutexGuard::unlocked(&mut self.state, work)
    }
}

impl Deref for PeerGuard<'_> {
    type Target = StatePeer;

    fn deref(&self) -> &StatePeer {
        &self.state
    }
}

impl DerefMut for PeerGuard<'_> {
    fn deref_mut(&mut self) -> &mut StatePeer {
        &mut self.state
    }
}

impl Replica {
    /// Hold `peer` as a replica.
    #[must_use]
    pub fn new(peer: StatePeer) -> Self {
        Self(Arc::new(Shared {
            writers: Mutex::new(()),
            state: Mutex::new(peer),
            copied: Mutex::new(None),
        }))
    }

    /// The replica, for another part of the engine to share.
    #[must_use]
    pub fn shared(&self) -> Arc<Shared> {
        Arc::clone(&self.0)
    }

    /// Read the replica: no writer's turn is waited for, only a change being applied.
    pub fn read<R>(&self, read: impl FnOnce(&StatePeer) -> R) -> R {
        read(&self.0.state.lock())
    }

    /// The replica as it stands, for a reader that keeps it: one copy shared by every reader until
    /// the next change, rather than a copy of the whole state each.
    #[must_use]
    pub fn snapshot(&self) -> Arc<StatePeer> {
        let state = self.0.state.lock();
        let mut copied = self.0.copied.lock();
        Arc::clone(copied.get_or_insert_with(|| Arc::new(state.clone())))
    }

    /// Change the replica: a governance change, or anything else the action service's
    /// authorization has to see at once.
    pub fn write<R>(&self, write: impl FnOnce(&mut StatePeer) -> R) -> R {
        write(&mut self.0.lock())
    }

    /// The replica, held: a caller that reads and changes it as one step.
    /// Never hold it across an await.
    pub fn lock(&self) -> PeerGuard<'_> {
        self.0.lock()
    }

    /// The workspace this replica is, as its id.
    #[must_use]
    /// The workspace this replica is, as text.
    pub fn workspace(&self) -> String {
        self.read(|peer| peer.workspace_id().to_owned())
    }

    /// The workspace this replica is.
    ///
    /// # Errors
    ///
    /// The replica's workspace id is not a workspace id.
    pub fn id(&self) -> Result<WorkspaceId, String> {
        self.read(|peer| {
            WorkspaceId::parse(peer.workspace_id())
                .ok_or_else(|| format!("{} is not a workspace id", peer.workspace_id()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Replica;
    use std::sync::mpsc;
    use std::time::Duration;

    /// Readers that keep the replica share one copy of it until a writer's turn ends; the next
    /// reader then copies what the writer left.
    #[test]
    fn readers_share_one_copy_until_a_write() {
        let founding = crate::fixture::Founding::by(&crate::fixture::device(1, 2));
        let replica = Replica::new(founding.empty());
        let first = replica.snapshot();
        assert!(std::sync::Arc::ptr_eq(&first, &replica.snapshot()));
        let changed = founding.peer();
        replica.write(|peer| *peer = changed.clone());
        let after = replica.snapshot();
        assert!(!std::sync::Arc::ptr_eq(&first, &after));
        assert_eq!(after.workspace_heads(), changed.workspace_heads());
    }

    /// A writer keeping its change on disk lets the state go: a read answers meanwhile, from the
    /// state as it stood, and another writer waits until the change replaced it.
    #[test]
    fn a_read_answers_while_a_writer_keeps_its_change() {
        let founding = crate::fixture::Founding::by(&crate::fixture::device(1, 2));
        let replica = Replica::new(founding.empty());
        let before = replica.read(crate::StatePeer::workspace_heads);
        let changed = founding.peer();
        let mut held = replica.lock();
        held.unlocked(|| {
            let (read, answered) = mpsc::channel();
            let reader = replica.clone();
            std::thread::spawn(move || read.send(reader.read(crate::StatePeer::workspace_heads)));
            assert_eq!(
                answered.recv_timeout(Duration::from_secs(10)).ok(),
                Some(before),
                "a read waited for the writer's disk"
            );
            let (wrote, written) = mpsc::channel();
            let writer = replica.clone();
            std::thread::spawn(move || {
                writer.write(|_| ());
                let _ = wrote.send(());
            });
            assert!(
                written.recv_timeout(Duration::from_millis(200)).is_err(),
                "another write landed between the change's state and its replacement"
            );
        });
        *held = changed.clone();
        drop(held);
        assert_eq!(
            replica.read(crate::StatePeer::workspace_heads),
            changed.workspace_heads()
        );
    }
}
