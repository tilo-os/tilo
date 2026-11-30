//! Content keys: the key material operations are sealed under, and the endpoint
//! handle that carries it.
//!
//! Every MLS epoch of a workspace has one content key, derived by its members and
//! handed to a joining member with the group's history, so any holder opens history
//! written long before it joined. [`ContentKeyring`] is the keys a member holds,
//! [`KeyHistory`] the bundle that carries them to a joiner, and [`ContentKeys`] the
//! endpoint handle an application is given: the keys to seal and open content, and
//! nothing that changes membership.
//!
//! The types live here, beside the workspace and artifact identifiers and the
//! encryption metadata they are bound to; the MLS group that derives and rotates the
//! keys is `tilo-key-group`.

pub mod endpoint;
pub mod keyring;

use thiserror::Error;

pub use endpoint::{ContentKeys, MEDIA_STREAM_TAG_LEN, SenderMediaKeys};
pub use keyring::{
    CONTENT_KEY_EXPORTER_LABEL, ContentKeyring, HISTORY_TRANSPORT_EXPORTER_LABEL, KeyHistory,
    MAX_HISTORY_KEYS, history_record,
};

/// Why a content key, a key history or an endpoint's keys refused to seal, open or
/// decode.
#[derive(Debug, Error)]
pub enum ContentKeyError {
    /// The sealed content had an unsupported or corrupt shape, or named another
    /// workspace, epoch, artifact or scheme.
    #[error("invalid content state: {0}")]
    InvalidState(String),

    /// No content key is held for the ciphertext's epoch: the member joined without
    /// that epoch's history, or was removed before it.
    #[error("no content key for epoch {0}")]
    MissingContentKey(u64),

    /// A content-key or key-history envelope failed to seal or open.
    #[error("content encryption error: {0}")]
    ContentCrypto(tilo_seal::Error),

    /// A content key, a key history or an endpoint's keys failed to encode or decode.
    #[error("content key serialization error: {0}")]
    Serialization(String),
}

/// The result of a content-key operation.
pub type Result<T> = std::result::Result<T, ContentKeyError>;
