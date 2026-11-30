//! The session's part in the desktop's search: the sources and answers only a session has, over
//! what its host offers. A native desktop and the page both host it; what differs between them is
//! the host's, named here as a service ([`apps::Apps`], [`indexes::Indexes`], [`Models`]) and never
//! as the platform behind it.

/// What a host lists as apps.
pub mod apps;

/// What the person's files say, as a host indexes them.
pub mod indexes;

/// The references the workspaces on this device hold to records of other workspaces.
pub mod references;

/// Where a session's own question is answered: the model gateway its host runs. The capability it
/// names is built where the question runs — on the answering thread on a desktop, on the page's
/// own turn on the web — so a host whose models hold its one thread's handles answers too.
pub trait Models: Send + Sync {
    /// The capability a question asked in this session runs on; `None` while the person set no
    /// provider up, or no gateway runs here.
    fn models(&self) -> Option<tilo_process_services::models::Models>;
}
