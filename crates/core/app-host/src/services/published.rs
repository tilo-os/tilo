//! The resources a session's services publish, as its apps read them.
//!
//! A session's services — a catalogue of resources, each read and invoked —
//! live in the session's process, on the session's own thread, which is the
//! only thread that may touch them. An app is another process on the other
//! side of the collaboration wire. This trait is the boundary between them:
//! the broker answers an app's `Snapshot`, `Watch` and `Invoke` by asking the
//! provider, and the provider answers on the session's thread.
//!
//! Nothing here decides what an app may reach: the catalogue the provider
//! publishes is the authority, and a resource it does not publish is refused.

use std::fmt;

use runtime_collab::wire::{Event, Receipt};
use tokio::sync::{mpsc, oneshot};

/// Who a resource is read, watched or invoked for: the app the launcher
/// named on the connection, and the workspace it was started in. Per-app
/// grants key on it where a session has them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub app_id: String,
    pub workspace: String,
    /// The caller the host opened this instance's view for, when the dispatch
    /// admitted one that asked for it (an agent reading the app's window, a page
    /// showing it): what the instance reads outside a call of its own is decided
    /// for them, as the workspace decides what they may read. `None` for a person
    /// at their own window, whose reads are the device's own.
    pub opened_for: Option<tilo_actions::remote::Caller>,
}

/// A resource's reading as the wire carries it: the services' revision it was
/// read at, and the reading as JSON; `None` when no service publishes it.
pub type Reading = (u64, Option<Vec<u8>>);

/// One watch a connection asked for, as [`PublishedResources::watch`] minted
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResourceWatch(u64);

impl ResourceWatch {
    /// The watch numbered `id`, as a provider mints them.
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// The number the provider minted it under.
    #[must_use]
    pub const fn id(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ResourceWatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "resource watch {}", self.0)
    }
}

/// What a session's services publish, asked by the connections it admits.
///
/// Every call is answered on the session's own thread, so each returns at
/// once with the channel its answer arrives on: a resource is read and
/// invoked by the thread that owns the device, and the watch delivers each
/// changed reading to `sink` as [`Event::Reading`], `None` once no service
/// publishes the resource any more.
pub trait PublishedResources: Send + Sync {
    /// `resource` as it reads now, answered on the session's next pass: the reading, or why the
    /// caller is not granted it.
    fn snapshot(
        &self,
        caller: &Caller,
        resource: &str,
    ) -> oneshot::Receiver<Result<Reading, String>>;

    /// `resource`'s reading now and each time it changes, delivered to
    /// `sink` until [`Self::unwatch`] or until `sink` closes.
    ///
    /// # Errors
    /// Why the caller is not granted the reading.
    fn watch(
        &self,
        caller: &Caller,
        resource: &str,
        sink: mpsc::UnboundedSender<Event>,
    ) -> Result<ResourceWatch, String>;

    /// Stop serving `watch`.
    fn unwatch(&self, watch: ResourceWatch);

    /// Whether `resource` takes actions here. A reading published to be read alone (the
    /// workspace's model providers, its accounts) takes none: its typed actions are a provider's
    /// of the same name, which the dispatch answers, so a call of one is never handed here.
    fn takes_actions(&self, _resource: &str) -> bool {
        true
    }

    /// Invoke `action` of `resource` with `arguments` (a JSON object), answered
    /// on the session's next pass.
    fn invoke(
        &self,
        caller: &Caller,
        resource: &str,
        action: &str,
        arguments: Vec<u8>,
    ) -> oneshot::Receiver<Receipt>;
}
