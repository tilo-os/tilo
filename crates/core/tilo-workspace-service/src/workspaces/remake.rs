//! Writes sealed under a genesis that lost, made again by the device that wrote them.
//!
//! Two devices can found the same reader group before either hears of the other's genesis. The
//! group converges on one of them, and every device that holds the winner's keys holds nothing
//! that opens a write sealed under the loser's: such a write fails to open with the wrong key,
//! however long its readers wait. Only the device that wrote it holds its state, so a reader that
//! holds one asks that device to make it again under the keys that won: once for each write and
//! epoch, never for a write it already holds again. The device that wrote it answers a device of
//! the record's readers alone, and makes only its own writes again: it never seals another
//! device's write.

use std::collections::{BTreeMap, BTreeSet};

use neighbour_wire::NeighbourMsg;
use tilo_lock::MutexRecover as _;

use super::{HostedWorkspace, Workspaces};

/// One write a reader asked to be made again: its workspace, author, document, number and the
/// epoch it was sealed under.
type Asked = (String, [u8; 32], String, u64, u64);

/// The asks this device made and answered, for every workspace it holds.
#[derive(Default)]
pub(super) struct Remakes {
    /// Each write this device asked to be made again, and whether a write of its document by the
    /// same device has been taken in since: one that has is asked for no more.
    asked: std::sync::Mutex<BTreeMap<Asked, bool>>,
    /// Each document this device made again when asked, by workspace and the epoch the lost write
    /// was sealed under: its whole state goes at once, so another lost write of it, or another
    /// reader's ask, makes nothing more.
    made: std::sync::Mutex<BTreeSet<(String, String, u64)>>,
    /// What each ask that reached this device came to, for a test to read.
    #[cfg(any(test, feature = "test-support"))]
    answered: std::sync::Mutex<Vec<Remade>>,
}

/// What an ask to make a write again came to on the device it reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Remade {
    /// The write's document was written again under the keys its readers hold.
    Made,
    /// Its document was made again already for that epoch: for another of its writes, or for
    /// another reader's ask.
    Already,
    /// This device did not write it, so it makes nothing: it never seals another device's write.
    NotTheAuthor,
    /// The asking device is no device of the record's readers, or the ask names another
    /// workspace or a record this device does not hold.
    Refused(String),
    /// Making it again failed.
    Failed(String),
}

impl Workspaces {
    /// `author`'s write `message`, which this copy of `hosted` holds and its keys do not open:
    /// sealed under a genesis of its readers' group that lost. Asks `author` to make it again,
    /// unless it was asked for already. Whether the write is still waited for: false once a
    /// write of its document by `author` has been taken in since the ask.
    pub(super) fn ask_to_remake(
        &self,
        hosted: &HostedWorkspace,
        message: &NeighbourMsg,
        epoch: u64,
    ) -> bool {
        let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } = message
        else {
            return false;
        };
        let author = *envelope.author.as_bytes();
        let key: Asked = (
            hosted.workspace().to_owned(),
            author,
            document_id.clone(),
            envelope.seq,
            epoch,
        );
        {
            let asked = self.inner.remakes.asked.lock_recover();
            if let Some(answered) = asked.get(&key) {
                return !answered;
            }
        }
        // Asked over the link to the device that serves the copy, which carries the ask on to
        // the device that wrote it: now, or once the link is up.
        let requester = neighbour_wire::peer_handle(&self.signing_device().cert.device_public_key);
        let ask = NeighbourMsg::WriteRemakeWanted {
            requester,
            cluster_id: hosted.workspace().to_owned(),
            app_id: app_id.clone(),
            document_id: document_id.clone(),
            author,
            seq: envelope.seq,
            epoch,
        };
        self.send_to_serving(hosted.workspace_id(), ask);
        tracing::info!(workspace = %hosted.workspace(), %document_id, author = %hex::encode(author), seq = envelope.seq, epoch, "asked a device to make its write again under the keys that won");
        self.inner.remakes.asked.lock_recover().insert(key, false);
        true
    }

    /// `author` wrote `document` of `hosted` and this device took the write in: every ask it made
    /// for one of `author`'s writes of the document is answered.
    pub(super) fn remake_arrived(
        &self,
        hosted: &HostedWorkspace,
        author: [u8; 32],
        document: &str,
    ) {
        let mut asked = self.inner.remakes.asked.lock_recover();
        for ((workspace, by, doc, ..), answered) in asked.iter_mut() {
            if workspace == hosted.workspace() && *by == author && doc == document {
                *answered = true;
            }
        }
    }

    /// Answer `message`, an ask to make a write again that `from` carried to this device in
    /// `workspace`: made again when this device wrote it and the asking device reads the record,
    /// refused and logged when it does not, and nothing when another device wrote it.
    pub async fn answer_remake(
        &self,
        workspace: &str,
        from: [u8; 32],
        message: &NeighbourMsg,
    ) -> Remade {
        let remade = self.remake(workspace, message).await;
        #[cfg(any(test, feature = "test-support"))]
        self.inner
            .remakes
            .answered
            .lock_recover()
            .push(remade.clone());
        match &remade {
            Remade::Refused(reason) => {
                tracing::warn!(%workspace, from = %hex::encode(from), %reason, "an ask to make a write again was refused");
            }
            Remade::Failed(error) => {
                tracing::warn!(%workspace, %error, "a write was not made again");
            }
            Remade::Made => {
                tracing::info!(%workspace, "a write sealed under a genesis that lost was made again");
            }
            Remade::Already | Remade::NotTheAuthor => {}
        }
        remade
    }

    async fn remake(&self, workspace: &str, message: &NeighbourMsg) -> Remade {
        let NeighbourMsg::WriteRemakeWanted {
            requester,
            cluster_id,
            app_id,
            document_id,
            author,
            seq: _,
            epoch,
        } = message
        else {
            return Remade::Refused("not an ask to make a write again".into());
        };
        if cluster_id != workspace {
            return Remade::Refused("the ask names another workspace".into());
        }
        let device = self.signing_device();
        if *author != device.cert.device_public_key {
            return Remade::NotTheAuthor;
        }
        let key = (workspace.to_owned(), document_id.clone(), *epoch);
        if self.inner.remakes.made.lock_recover().contains(&key) {
            return Remade::Already;
        }
        let Ok(state) = self.workspace(workspace).await else {
            return Remade::Refused("this device holds no such workspace".into());
        };
        {
            let mut hosted = state.lock().await;
            let Some(readers) = hosted.resources.readers(document_id) else {
                return Remade::Refused("this device holds no such record".into());
            };
            let asker =
                hosted.peer().certificates().into_iter().find(|cert| {
                    neighbour_wire::peer_handle(&cert.device_public_key) == *requester
                });
            let Some(asker) = asker else {
                return Remade::Refused("the asking device is no device of the workspace".into());
            };
            if !person_reads(document_id, Some(readers.as_str()), asker.user_public_key) {
                return Remade::Refused(
                    "the asking device's person does not read the record".into(),
                );
            }
            let held = self.store_of(&mut hosted).document(document_id).is_some();
            drop(hosted);
            if !held {
                return Remade::Refused("this device holds no such record".into());
            }
        }
        // The document's changes, written again as this device's write: sealed under the keys its
        // readers hold now, and told to every holder as any write of it is. The changes are its
        // own, so a reader that held some of them takes the rest.
        let app = app_id.as_str();
        let remade = super::wanted_keys::write_with_keys(&state, move |mut hosted| {
            let device = device.clone();
            async move {
                let readers = hosted
                    .resources
                    .readers(document_id)
                    .ok_or("the record is gone")?;
                let writes = self
                    .document_changes(&mut hosted, document_id, &readers)
                    .ok_or("the record is gone")?;
                self.keep_writes(hosted, device, app, writes, None)
                    .await
                    .map(|_| ())
            }
        })
        .await;
        match remade {
            Ok(()) => {
                self.inner.remakes.made.lock_recover().insert(key);
                Remade::Made
            }
            Err(error) => Remade::Failed(error),
        }
    }

    /// What each ask to make a write again that reached this device came to, in order.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn remake_answers(&self) -> Vec<Remade> {
        self.inner.remakes.answered.lock_recover().clone()
    }

    /// Every change of `document`, read by `readers`, as writes of this device: what making it
    /// again writes.
    fn document_changes(
        &self,
        hosted: &mut HostedWorkspace,
        document: &str,
        readers: &str,
    ) -> Option<Vec<tilo_resource_store::Written>> {
        let store = self.store_of(hosted);
        let changes = store.document(document)?.get_changes(&[]);
        drop(store);
        Some(
            changes
                .into_iter()
                .map(|change| tilo_resource_store::Written {
                    doc: document.to_owned(),
                    readers: readers.to_owned(),
                    change,
                })
                .collect(),
        )
    }

    /// How many writes this device asked to be made again, and how many it made again when asked.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn remakes(&self) -> (usize, usize) {
        (
            self.inner.remakes.asked.lock_recover().len(),
            self.inner.remakes.made.lock_recover().len(),
        )
    }
}

/// Whether `person` reads the store document `document`, `named` the reader set its write names:
/// every member reads a document of every member, and a person a set of people or a role names.
pub(super) fn person_reads(document: &str, named: Option<&str>, person: [u8; 32]) -> bool {
    if collab_types::store_document_readers(document) == Some(collab_types::EVERY_MEMBER) {
        return true;
    }
    match named.and_then(collab_types::Readers::parse) {
        Some(collab_types::Readers::EveryMember) => true,
        Some(
            collab_types::Readers::People(people) | collab_types::Readers::Role { people, .. },
        ) => people.contains(&person),
        Some(collab_types::Readers::Device(_)) | None => false,
    }
}
