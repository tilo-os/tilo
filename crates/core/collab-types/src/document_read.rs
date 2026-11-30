//! What a port answers of a workspace's records, and the port that answers.
//!
//! A record is read whole, as the changes after the heads its reader holds, or as a word that it
//! stands where the reader last read it, that the workspace holds none of it, or that it is on
//! its way. The same answers serve the session's own roles, a window's store and a page's: one
//! type and one port, whichever holder keeps the records.

use std::sync::Arc;
use std::time::Duration;

use tilo_actions::remote::{ListedResource, ResourceAddress};

/// One record a [`DocumentPort`] read asks for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DocumentAsk {
    /// The record's id as its app names it.
    pub id: String,
    /// The heads the reader holds, so only what changed after them is sent; `None` for the
    /// record whole.
    pub since: Option<Vec<[u8; 32]>>,
}

/// What a [`DocumentPort`] answers of one record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentRead {
    /// The record whole, at the heads and revision it stands at: a saved document or every
    /// change of it, either of which a document loads.
    Whole {
        revision: [u8; 32],
        heads: Vec<[u8; 32]>,
        bytes: Vec<u8>,
        /// The load hint for exactly `bytes` (`tilo_automerge::load_hint`), when the port saved
        /// them and they are large enough to need one: what their reader skips rebuilding.
        hint: Option<Vec<u8>>,
    },
    /// The changes after the heads the reader holds, which complete it to `heads`.
    Changes {
        revision: [u8; 32],
        heads: Vec<[u8; 32]>,
        bytes: Vec<u8>,
    },
    /// The record stands where the reader last read it.
    Unchanged([u8; 32]),
    /// The workspace holds nothing of it.
    Absent,
    /// It is on its way (the workspace is still opening, or its checkpoint or the keys that open
    /// it have not come), and reads once it is here.
    Pending,
    /// An owner-hosted workspace is between the frames of one checkpoint: its coverage names a
    /// snapshot that has not arrived yet. Nothing was read; the reader may ask again once the
    /// rest of the checkpoint is admitted.
    CheckpointPending,
    /// An owner-hosted workspace knows of writes of the record it does not hold yet: they are on
    /// their way, and nothing was read.
    Arriving,
    /// The workspace holds it, which is all a listing says: read it by id.
    Held,
    /// Not answered this time: ask for it again.
    Later,
}

/// Called once a write a window shows as saving was answered, from whichever thread took the answer.
pub type ReadyWake = Arc<dyn Fn() + Send + Sync>;

/// The answer to one write through a [`DocumentPort`], asked for until it comes, waiting at most
/// the given time for it (none, to look without waiting): `None` while the workspace has not
/// answered, then whether it took the write and, if not, why.
pub type Written = Box<dyn FnMut(Duration) -> Option<Result<(), String>>>;

/// A port shared across a device's threads: `Send + Sync` where the platform has threads, and on
/// the web a page's one thread alone.
#[cfg(not(target_family = "wasm"))]
pub type SharedPort = dyn DocumentPort + Send + Sync;
/// A port shared across a device's threads: on the web a page's one thread alone.
#[cfg(target_family = "wasm")]
pub type SharedPort = dyn DocumentPort;

/// One change of a workspace's members as its governance names it: the change's hash, the
/// message naming the action it carried out and who decided it, the time its commit carries
/// (Unix seconds), and the people it is about, read from the signed operations it wrote.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MemberChange {
    pub change: [u8; 32],
    pub message: String,
    pub time: i64,
    pub subjects: Vec<String>,
}

/// Where a store reads its resources from and writes them back to: the workspace's one store,
/// over the app's broker connection, through the session's own reads and writes of it, or held
/// in this process for a test. It is the one read a device's roles, a window and a page make.
pub trait DocumentPort {
    /// `app`'s `resource` of `workspace` whole, or, for `since` heads the port holds, only what
    /// changed after them.
    ///
    /// # Errors
    ///
    /// The workspace could not be asked, holds no such workspace, the device may not read it, or
    /// it cannot be read now.
    fn read(
        &self,
        workspace: &str,
        app: &str,
        resource: &str,
        since: Option<&[[u8; 32]]>,
    ) -> Result<DocumentRead, String>;

    /// The documents `reads` names of `app` in `workspace`, each whole or as the changes after
    /// the heads its reader holds; every document of the app there when `reads` names none.
    /// Never waits for the workspace: a document whose answer has not come is
    /// [`DocumentRead::Pending`], and a listing whose answer has not come answers what it last
    /// listed, until it comes ([`Self::when_answered`]).
    ///
    /// # Errors
    /// The workspace could not be asked, or refused the read.
    fn read_many(
        &self,
        app: &str,
        workspace: &str,
        reads: Option<Vec<DocumentAsk>>,
    ) -> Result<Vec<(String, DocumentRead)>, String> {
        let Some(reads) = reads else {
            return Ok(self
                .listing(workspace)?
                .into_iter()
                .filter(|listed| listed.address.app == app)
                .map(|listed| (listed.address.record, DocumentRead::Held))
                .collect());
        };
        reads
            .into_iter()
            .map(|ask| {
                let read = self.read(workspace, app, &ask.id, ask.since.as_deref())?;
                Ok((ask.id, read))
            })
            .collect()
    }

    /// Have `wake` called, from whichever thread takes it, once something this port answered as on
    /// its way comes in: the next read takes it. Whether anything is on its way; when nothing is,
    /// `wake` is dropped uncalled. A port that answers every read at once has nothing on its way.
    fn when_answered(&self, wake: ReadyWake) -> bool {
        drop(wake);
        false
    }

    /// Whether `app`'s `resource` of `workspace` reads now: held here, and nothing it waits for
    /// (its keys, its checkpoint, a write it lacks) still on its way. A port decides it without
    /// opening the resource, which costs a sealed resource its whole history the first time; this
    /// default reads it.
    fn readable(&self, workspace: &str, app: &str, resource: &str) -> bool {
        match self.read(workspace, app, resource, None) {
            Ok(
                DocumentRead::Whole { .. }
                | DocumentRead::Changes { .. }
                | DocumentRead::Unchanged(_),
            ) => true,
            Ok(
                DocumentRead::Absent
                | DocumentRead::Pending
                | DocumentRead::CheckpointPending
                | DocumentRead::Arriving
                | DocumentRead::Held
                | DocumentRead::Later,
            ) => false,
            // A resource that does not read here is still the device's to answer for: what it
            // holds decides, as before it read.
            Err(error) => {
                tracing::warn!(%error, resource, "a resource did not read to decide whether it can");
                self.holds(workspace, app, resource)
            }
        }
    }

    /// Every document `workspace` holds, by its app and route: a record of the workspace's store
    /// by its id, with its kind.
    ///
    /// # Errors
    ///
    /// The service is not open or holds no such workspace.
    fn listing(&self, workspace: &str) -> Result<Vec<ListedResource>, String>;

    /// Whether the port holds anything of `app`'s `resource` in `workspace`.
    fn holds(&self, workspace: &str, app: &str, resource: &str) -> bool {
        !matches!(
            self.read(workspace, app, resource, None),
            Ok(DocumentRead::Absent)
        )
    }

    /// The workspaces the port holds, by their ids.
    fn workspaces(&self) -> Vec<String>;

    /// Every change of `workspace`'s members its governance names, oldest first: what a feed of
    /// the workspace's changes lists as changes of its members' resource. A reader holding no
    /// workspace's governance names none.
    ///
    /// # Errors
    ///
    /// The service is not open or holds no such workspace.
    fn member_changes(&self, _workspace: &str) -> Result<Vec<MemberChange>, String> {
        Ok(Vec::new())
    }

    /// Write `changes` to `app`'s record `id` of `kind` in `workspace`: founding the record from
    /// them when the workspace holds none of it. Answered later. A port that only reads refuses
    /// every write.
    fn write_record(
        &self,
        _app: &str,
        _workspace: &str,
        _id: &str,
        _kind: &str,
        _changes: Vec<u8>,
    ) -> Written {
        let mut refused = Some(Err("this port reads documents and writes none".to_owned()));
        Box::new(move |_| refused.take())
    }
}

/// The answer a port gave for one asked record: what it read, or that the workspace holds none of
/// it.
///
/// # Errors
///
/// The port answered nothing for the record it was asked.
pub fn answered_one(mut answered: Vec<(String, DocumentRead)>) -> Result<DocumentRead, String> {
    match answered.pop() {
        Some((_, read)) => Ok(read),
        None => Err("the workspace answered nothing for the record it was asked".to_owned()),
    }
}

/// A record of `workspace` as a listing names it: held, to be read by id.
#[must_use]
pub fn held(workspace: &str, app: &str, record: &str) -> ListedResource {
    ListedResource::document(ResourceAddress {
        workspace: workspace.to_owned(),
        app: app.to_owned(),
        record: record.to_owned(),
    })
}
