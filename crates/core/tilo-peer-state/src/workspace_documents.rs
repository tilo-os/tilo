//! A workspace's documents as a device's own roles read and write them through its service.
//!
//! The service holding a workspace on a device answers its own device's reads without a
//! network hop ([`DocumentPort`]), and writes the documents the device's roles write as
//! that device itself ([`DeviceWrites`]): signed and sealed as the device the service
//! serves. Both sides name these traits, so a role reads and writes documents wherever the
//! service lives, the page included.

pub use collab_types::document_read::{DocumentPort, DocumentRead, MemberChange};

impl From<crate::workspace::base::KeptChange> for MemberChange {
    fn from(kept: crate::workspace::base::KeptChange) -> Self {
        Self {
            change: kept.change.0,
            message: kept.message,
            time: kept.time,
            subjects: kept.subjects,
        }
    }
}

/// A write of one document under way in this device's service: done, or why the workspace took
/// nothing of it.
#[cfg(not(target_arch = "wasm32"))]
pub type DocumentWrite = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<(), crate::owner::WriteRefusal>> + Send + 'static>,
>;
/// A write of one document under way in this device's service: done, or why the workspace took
/// nothing of it.
#[cfg(target_arch = "wasm32")]
pub type DocumentWrite = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<(), crate::owner::WriteRefusal>> + 'static>,
>;

/// Whether the device serving a workspace answered this device's last writes to it: `Ok` once it
/// holds each of them, or why it refused one.
pub type DocumentServed = Result<(), String>;

/// The wait for a workspace's serving device to answer this device's writes there.
#[cfg(not(target_arch = "wasm32"))]
pub type DocumentServing =
    std::pin::Pin<Box<dyn std::future::Future<Output = DocumentServed> + Send + 'static>>;
/// The wait for a workspace's serving device to answer this device's writes there.
#[cfg(target_arch = "wasm32")]
pub type DocumentServing =
    std::pin::Pin<Box<dyn std::future::Future<Output = DocumentServed> + 'static>>;

/// What a write names besides the workspace and the changes themselves: the record it is of.
#[derive(Clone, Copy)]
pub struct DocumentWriting<'a> {
    /// The app whose record this is.
    pub app: &'a str,
    /// The record's kind, where the writer names it: what founds a record the workspace holds
    /// none of yet. `None` reads it from what the workspace holds.
    pub kind: Option<&'a str>,
    /// The record itself.
    pub record: &'a str,
}

/// The documents of the workspaces a device's service holds, written as that device itself: what
/// the session's own roles write on work of their own, without an app or a peer asking.
///
/// A write is signed and sealed as the device the service serves, so the workspace keeps it as
/// any of that device's writes and carries it to the workspace's other devices.
pub trait DeviceWrites: collab_types::signer::MaybeSendSync + 'static {
    /// Write `changes` to `workspace`'s record of [`DocumentWriting`]: founding the record from
    /// them when the workspace holds none of it, a change of it otherwise. A record a device
    /// starts is founded by changes that hold its canonical founding first, as every copy of
    /// it derives it.
    ///
    /// Answers once the workspace holds the write, or why it took nothing of it.
    fn write(&self, workspace: &str, changes: &[u8], writing: DocumentWriting<'_>)
    -> DocumentWrite;

    /// The wait for the device serving `workspace` to answer every write this device made to
    /// `documents` — each an app and a document of it — before this call: the wait answers `Ok`
    /// once the serving device holds each of them, and `Err` with why once it refused one.
    ///
    /// `None` when this holder has no serving device to ask: a workspace it hosts and keeps
    /// itself, and a copy whose writes the device's own link carries and follows
    /// ([`crate::owner::AppWrite`]). Whoever waits then waits on that link instead.
    fn served(&self, workspace: &str, documents: &[(&str, &str)]) -> Option<DocumentServing> {
        let _ = (workspace, documents);
        None
    }
}
