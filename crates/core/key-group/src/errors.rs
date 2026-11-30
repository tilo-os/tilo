//! Error types for `workspace-crypto`.
//!
//! `OpenMLS` defines a thicket of error enums parameterised over the
//! storage backend's error type; propagating those verbatim would
//! couple our surface to openmls's internal plumbing, so they collapse
//! into a single [`Error::OpenMls`] carrying a `{:?}`-rendered string.
//! The error chain is lost; in exchange callers handle one shape and the
//! broker logs the message unchanged.
//!
//! Variants split by *which step failed* so triage routes on the
//! variant alone — the inner string is only for the human reading the
//! audit line.

use thiserror::Error;

/// All errors produced by this crate.
#[derive(Debug, Error)]
pub enum Error {
    /// The underlying openmls call failed; the string is the `{:?}` form,
    /// full type chain dropped to keep the surface stable across openmls bumps.
    #[error("openmls error: {0}")]
    OpenMls(String),

    /// The MLS provider's storage rejected a write of secret material.
    /// Separate variant because storage failure has a different operational
    /// signal than a protocol error — almost always OOM or a test-fixture
    /// issue, not a malformed peer message.
    #[error("openmls storage error: {0}")]
    Storage(String),

    /// `tls_codec::Serialize`/`Deserialize` failed — the Welcome/application
    /// wire format is TLS-CODEC; a malformed peer blob surfaces here.
    /// Always recoverable: drop the message, don't crash.
    #[error("tls_codec error: {0}")]
    TlsCodec(String),

    /// An `MlsMessageIn`'s body variant wasn't the one expected (e.g. a
    /// Welcome read as an application message). Distinct from `TlsCodec` —
    /// the bytes parsed, they just describe a different shape.
    #[error("unexpected mls message variant: expected {expected}, got {actual}")]
    UnexpectedMessageKind {
        /// What the caller's API path was hoping to extract.
        expected: &'static str,
        /// What the bytes actually carried.
        actual: &'static str,
    },

    /// `MlsGroup::process_message` returned a non-application variant
    /// (proposal, external join, commit) — this surface only handles
    /// application payloads; governance commits arrive through the broker's
    /// own admission path, not in-band.
    #[error("processed message was not an application message")]
    NotApplicationMessage,

    /// A convenience operation would discard a governance commit that
    /// existing members must process. The caller must choose the explicit
    /// commit-returning API and durably fan that commit out before treating
    /// the membership change as complete.
    #[error("{operation} requires commit propagation: use {required_api}")]
    CommitPropagationRequired {
        /// Convenience operation that cannot safely represent this change.
        operation: &'static str,
        /// Explicit API which returns the commit alongside its other output.
        required_api: &'static str,
    },

    /// Persistent MLS state could not be read or atomically replaced.
    #[error("MLS state I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// The sealed state had an unsupported/corrupt shape.
    #[error("invalid MLS state: {0}")]
    InvalidState(String),

    /// The kept state is another device's member: this device's key changed
    /// (a machine copied from another re-keys at boot), and the state still
    /// names the device it was copied from. It can never act for this device;
    /// the caller drops it and joins as itself.
    #[error("peer state belongs to another device")]
    OtherDevice,

    /// The kept state is in a format this build does not write. It is this
    /// device's own and authentic, but cannot be read; the caller can only
    /// drop it and join again, and anything only this device held is lost.
    #[error("peer state is in a format this build does not write")]
    OtherFormat,

    /// AEAD authentication failed, or sealing could not be performed.
    #[error("MLS state cryptography error: {0}")]
    StateCrypto(&'static str),

    /// Serialization of repository-owned persistent state failed.
    #[error("MLS state serialization error: {0}")]
    Serialization(String),

    /// A signed governance frame failed live membership/capability checks.
    #[error("MLS governance error: {0}")]
    Governance(String),

    /// A Welcome was refused before this device took it, for the reason
    /// named.
    #[error("Welcome refused: {0}")]
    WelcomeRefused(WelcomeRefusal),

    /// No content key is held for the ciphertext's epoch: the member joined
    /// without that epoch's history, or was removed before it.
    #[error("no content key for epoch {0}")]
    MissingContentKey(u64),

    /// The device signer refused or failed to sign a governance frame.
    #[error("governance signer error: {0}")]
    Signer(String),

    /// A content-key or key-history envelope failed to seal or open.
    #[error("content encryption error: {0}")]
    ContentCrypto(tilo_seal::Error),
}

impl Error {
    /// Wrap an openmls error type that implements `Debug`. Swallows the
    /// source chain on purpose; see the module docs.
    pub(crate) fn openmls<E: std::fmt::Debug>(e: E) -> Self {
        Self::OpenMls(format!("{e:?}"))
    }

    /// Wrap a storage backend error.
    pub(crate) fn storage<E: std::fmt::Debug>(e: E) -> Self {
        Self::Storage(format!("{e:?}"))
    }

    pub(crate) fn tls_codec<E: std::fmt::Debug>(e: E) -> Self {
        Self::TlsCodec(format!("{e:?}"))
    }
}

impl From<collab_types::ContentKeyError> for Error {
    fn from(error: collab_types::ContentKeyError) -> Self {
        match error {
            collab_types::ContentKeyError::InvalidState(reason) => Self::InvalidState(reason),
            collab_types::ContentKeyError::MissingContentKey(epoch) => {
                Self::MissingContentKey(epoch)
            }
            collab_types::ContentKeyError::ContentCrypto(error) => Self::ContentCrypto(error),
            collab_types::ContentKeyError::Serialization(reason) => Self::Serialization(reason),
        }
    }
}

/// Why a waiting device refused a Welcome. Neither is mistaken for a lost
/// frame: the device stays waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum WelcomeRefusal {
    /// The Welcome's `GroupInfo` is signed by a leaf naming another device
    /// than the one that signed the frame carrying it.
    #[error("its group information is signed by another device than its frame")]
    SignedByAnotherDevice,
    /// A leaf of the tree names a device the workspace's membership does not
    /// let read it, as this device sees the membership now. A lie, or this
    /// device's view behind or ahead of the committer's, so the Welcome is
    /// judged again as that view changes.
    #[error("its tree holds a device the membership does not allow")]
    DeviceNotAllowed,
}

/// Crate-wide `Result` alias.
pub type Result<T> = std::result::Result<T, Error>;
