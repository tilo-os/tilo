//! A change of a workspace's tree made where the tree is, as an ordinary local change of the
//! tree this device syncs: the files a put brings, a file manager's verbs, and the reads that
//! answer what the tree holds.
//!
//! What a caller changes is made in the [`Namespace`] this device syncs, journaled before this
//! answers, and handed to the workspace by the same [`TreeSync`] as every other change — the
//! chunks the workspace does not hold first, the tree's own record that names them last. What a
//! caller reads is read from the tree as the workspace has it now.

use std::sync::atomic::Ordering;
use std::time::Duration;

use tilo_lock::MutexRecover as _;

use super::TreeSync;
pub use crate::namespace::{FileToPut, PlacedFile};

/// How long a change waits for the workspace's tree to be read here.
const CHANGE_OPEN_WITHIN: Duration = Duration::from_secs(30);
/// How long a change waits for the workspace to take it.
const CHANGE_SENT_WITHIN: Duration = Duration::from_secs(30);
/// How long a read waits for its pass and the tree that pass opened.
const READ_WITHIN: Duration = Duration::from_secs(5);

fn unread(within: Duration) -> String {
    format!(
        "the workspace's tree has not been read here within {}s",
        within.as_secs()
    )
}

impl TreeSync {
    /// Change this tree as `acting` where one is named: `change` makes the change in the tree,
    /// which is kept on disk before this answers, and the sync hands it to the workspace in the
    /// order the tree may go out. It answers what `change` answered once the workspace's records
    /// carry it.
    ///
    /// The tree the workspace holds is read first: a change made before that would land on a
    /// tree founded here beside it, and the workspace's own would read as replaced.
    ///
    /// # Errors
    /// The workspace's tree did not come here, what `change` refuses, a change that could not be
    /// kept on disk, or a workspace that did not take it in time.
    pub async fn change<R>(
        &self,
        acting: Option<tilo_actions::ActionContext>,
        change: impl FnOnce(&mut crate::namespace::Namespace) -> Result<R, String>,
    ) -> Result<R, String> {
        let opened = std::time::Instant::now();
        self.wait_open(CHANGE_OPEN_WITHIN).await?;
        let opened = opened.elapsed();
        let built = std::time::Instant::now();
        let changed = self.change_now(acting, change)?;
        let built = built.elapsed();
        self.whole.store(true, Ordering::Relaxed);
        self.wake.notify_waiters();
        let sent = std::time::Instant::now();
        self.wait_sent(CHANGE_SENT_WITHIN).await?;
        tracing::debug!(
            target: "tilo_fs::speed",
            ?opened,
            ?built,
            sent = ?sent.elapsed(),
            "a change of the tree was made here and went out"
        );
        Ok(changed)
    }

    /// Read the tree once the workspace has answered for it and the refresh has ended.
    ///
    /// # Errors
    /// The tree was not ready in time, or the read itself failed.
    pub async fn read<R>(
        &self,
        read: impl FnOnce(&mut crate::namespace::Namespace) -> Result<R, String>,
    ) -> Result<R, String> {
        tokio::time::timeout(READ_WITHIN, async {
            let before = self.passes.load(Ordering::Acquire);
            self.refresh.store(true, Ordering::Relaxed);
            self.wake.notify_one();
            loop {
                let ended = self.pass_ended.notified();
                tokio::pin!(ended);
                ended.as_mut().enable();
                if self.passes.load(Ordering::Acquire) != before
                    && !self.refresh.load(Ordering::Relaxed)
                {
                    break;
                }
                ended.await;
            }
            // The first pass may only have learned which chunks the root names. Until they
            // arrive a real folder would answer as missing, and the root could look empty.
            self.wait_open(READ_WITHIN).await?;
            loop {
                if let Some(mut namespace) = super::try_namespace(&self.namespace) {
                    return read(&mut namespace);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .map_err(|_| unread(READ_WITHIN))?
    }

    /// [`Self::change`] as it is made: the change in the tree this device holds, kept on disk
    /// before this answers. The guard is taken and given back here, never held across an await.
    fn change_now<R>(
        &self,
        acting: Option<tilo_actions::ActionContext>,
        change: impl FnOnce(&mut crate::namespace::Namespace) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut namespace = self.namespace.lock_recover();
        let _acting = crate::namespace::acting_as(acting);
        let changed = change(&mut namespace)?;
        self.kept
            .journal_locked(&mut namespace)
            .map_err(|error| format!("the change is not kept on this computer: {error}"))?;
        drop(namespace);
        Ok(changed)
    }

    /// Wait until the workspace's tree is read here, at most `within`.
    async fn wait_open(&self, within: Duration) -> Result<(), String> {
        let mut status = self.status_changes();
        let started = std::time::Instant::now();
        loop {
            if status.borrow_and_update().opened {
                return Ok(());
            }
            let left = within.saturating_sub(started.elapsed());
            match tokio::time::timeout(left, status.changed()).await {
                Ok(Ok(())) => {}
                // The sync ended before the tree was read here, or `within` went: no later
                // word comes.
                Ok(Err(_)) | Err(_) => return Err(unread(within)),
            }
        }
    }
}
