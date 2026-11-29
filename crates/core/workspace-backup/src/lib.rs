//! Workspace backups, kept on any place a workspace can store things: a `WebDAV` or Nextcloud
//! folder, Google Drive, Dropbox, `OneDrive`, iCloud Drive, a folder or drive of a computer
//! ([`disk`]), or any other [`Store`]. Nothing but [`disk`] knows which.
//!
//! A backup is a [`Repository`] in one folder of that place. What it keeps of a workspace is a
//! [`Snapshot`]: every document with its whole change history, the content those documents name,
//! and the workspace's membership and governance records. Never a device key or an identity
//! secret: identity keeps its own backup.
//!
//! - **Incremental and deduplicated.** Each item is cut into content-defined chunks by the
//!   storage daemon's own chunker ([`fs_content::Streamed`]); a chunk the place already holds is
//!   never sent again, so a second run sends only what changed.
//! - **Sealed on the device.** Each chunk is sealed under the backup's key before it leaves
//!   ([`tilo_seal::envelope`]), bound to the name it is stored under, and that name is a keyed
//!   hash of the chunk's content: the place sees opaque, content-addressed names and nothing
//!   else.
//! - **Signed runs.** A run ends with one manifest naming the workspace's state (each document's
//!   heads, the content, the files a person sees), signed by the device that ran it and sealed
//!   like a chunk. A run that stops before its manifest is written is no run: what it sent is
//!   garbage the next prune collects.
//! - **A hostile place is caught.** Every chunk read back is opened under the key, its name
//!   checked against its content, and its content against the hash the manifest holds; a chunk
//!   that is missing or altered is named ([`Problem`]), never restored.
//! - **Retention.** The newest run of each of the last hours, days, weeks and months a policy
//!   keeps stays ([`Retention`]); the rest go, and every chunk no kept run names is collected.
//! - **Owners open it.** The key is sealed to each owner's secret-sync key
//!   ([`BackupKey::seal_to`]), so any device of any owner opens the backup, and a device that is
//!   lost loses nothing.

pub mod disk;
mod key;
#[cfg(feature = "memory")]
pub mod memory;
mod place;
mod repository;
mod retention;
mod run;
mod store;
#[cfg(test)]
mod tests;

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

pub use key::{BackupKey, KeySlot};
pub use place::Folder;
pub use repository::{Pruned, Repository, Verified};
pub use retention::{Retention, retained};
pub use run::{Entry, Item, Listed, Run, RunBody, RunSummary, Snapshot, Totals, What};
pub use store::{Object, Store, StoreError, StoreResult};

/// The format of what a repository keeps: its description, its runs and its chunks.
pub const FORMAT: u32 = 1;

/// Why a backup's work did not finish.
#[derive(Debug)]
pub enum Error {
    /// The person stopped it; nothing it began is part of a run.
    Stopped,
    /// The place refused or could not be reached, in what was being done.
    Place {
        doing: &'static str,
        error: StoreError,
    },
    /// The folder holds no backup.
    NoRepository,
    /// The key does not open this backup.
    WrongKey,
    /// What a run names cannot be read back whole.
    Damaged(Vec<Problem>),
    /// An item of the workspace could not be read.
    Read { what: String, error: std::io::Error },
    /// What the place holds is not what this format writes.
    Format(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => f.write_str("the work was stopped"),
            Self::Place { doing, error } => write!(f, "{doing}: {error}"),
            Self::NoRepository => f.write_str("the folder holds no backup"),
            Self::WrongKey => f.write_str("this backup's key does not open it"),
            Self::Damaged(problems) => match problems.as_slice() {
                [one] => write!(f, "{one}"),
                many => write!(
                    f,
                    "{} pieces of the backup are missing or altered",
                    many.len()
                ),
            },
            Self::Read { what, error } => write!(f, "{what} could not be read: {error}"),
            Self::Format(why) => write!(f, "the backup is not readable: {why}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// A piece of a backup that does not read back as it was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The object on the place, by the name it is stored under.
    pub object: String,
    /// What the run keeps in it, in words: `the record notes of so.tilo.notes`.
    pub holds: String,
    pub kind: ProblemKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProblemKind {
    /// The place no longer holds it.
    Missing,
    /// It does not open under the key, or holds other content than its name says.
    Altered,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let how = match self.kind {
            ProblemKind::Missing => "is missing",
            ProblemKind::Altered => "was altered",
        };
        write!(f, "a piece of {} {how} ({})", self.holds, self.object)
    }
}

/// What a person asked of the work under way: it stops between two chunks once asked.
#[derive(Debug, Default)]
pub struct Stop(AtomicBool);

impl Stop {
    #[must_use]
    pub const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    fn check(&self) -> Result<()> {
        if self.is_stopped() {
            Err(Error::Stopped)
        } else {
            Ok(())
        }
    }
}

/// How far the work has got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub items_done: u64,
    pub items: u64,
    pub bytes_done: u64,
    pub bytes: u64,
    /// What was sent to the place: chunks it did not hold yet.
    pub sent_bytes: u64,
}

/// The device that writes a run, which signs its manifest.
pub trait Signer {
    /// The device's public key.
    fn device(&self) -> [u8; 32];
    /// Its signature over `message`.
    fn sign(&self, message: &[u8]) -> [u8; 64];
}

impl Signer for ed25519_dalek::SigningKey {
    fn device(&self) -> [u8; 32] {
        self.verifying_key().to_bytes()
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        ed25519_dalek::Signer::sign(self, message).to_bytes()
    }
}
