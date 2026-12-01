//! This device's keys for every workspace it takes part in.
//!
//! Each Tilo workspace becomes one MLS group, used for group key agreement:
//! the group's epoch secrets rotate on every membership change. Ops are not
//! encrypted with MLS application messages but under per-epoch *content
//! keys* derived from the MLS exporter ([`collab_types::content_keys`]), so every member —
//! including one added later — can read the workspace's whole history. The
//! envelope's metadata (author, artifact, `kind`, timestamp, seq) stays
//! cleartext so the broker routes by artifact and filters by op class
//! without decrypting.
//!
//! [`encryption`] is the service above one group: every group this device takes part in, moved to
//! the workspace's access policy by whichever key holder gets there first, the state it keeps
//! sealed, and the keys it hands an app, a call or another host. [`pump`] is the pass that settles
//! those groups over a host's transport, and [`seal_checks`] the broker-side check that a sealed
//! record was written by a member at the epoch it names.
//!
//! ## Supported operations
//!
//! [`MemberKey::generate`] mints a fresh per-member signer + provider;
//! [`MemberKey::fresh_key_package`] mints a key package to ship to a
//! workspace owner; [`KeyGroup::create`] bootstraps a one-member
//! workspace; [`KeyGroup::admit`] / [`KeyGroup::add_member_transactional`]
//! admit a candidate and return its Welcome, sealed key history and the
//! commit for existing members; [`KeyGroup::process_welcome_with_history`]
//! joins with the full key history; [`KeyGroup::seal_content`] /
//! [`KeyGroup::open_content`] seal and open op payloads (any epoch the
//! member holds a key for, any number of times); `process_commit` advances
//! existing members; [`KeyGroup::remove_member`] emits the removal commit
//! after which the removed member derives no further content keys.
//! [`KeyGroup::encrypt`]/`decrypt` remain for version-1 MLS
//! application messages.
//!
//! This crate does not support external commits or joins, epoch rotation
//! outside membership changes, or direct-share/cross-workspace envelopes.
//! Sealed persistence exists, but vault-key storage belongs to the
//! production identity service.
//!
//! One fixed ciphersuite: [`crypto::CIPHERSUITE`] =
//! `MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519` (rationale in
//! [`crypto`]); negotiation is deferred.
//!
//! Welcome, commit, and application-message bytes are TLS-CODEC
//! serialised `MlsMessageOut` envelopes; the broker treats them as
//! opaque, [`KeyGroup`] gives them meaning.
//!
//! ## Integration with `collab-types`
//!
//! [`collab_types::SignedOp`] carries `encryption:
//! Option<EncryptionMetadata>` — `None` is plaintext, `Some` names the
//! workspace, epoch and versioned [`collab_types::EncryptionScheme`]: version 1
//! MLS application messages (still readable by members at that epoch) or
//! version 2 content-key envelopes. [`collab_types::MlsGovernanceFrame`]
//! carries versioned, signed clear routing metadata around opaque
//! Welcome/commit/key-history bytes.
//!
//! ## Keys follow membership
//!
//! A workspace's group holds exactly the key-holding devices its membership
//! lets read it, and every key holder keeps a [`GroupPeer`]: any of them
//! writes the commit that brings the group in line, and every one refuses a
//! commit the membership does not back ([`peer`]).

#![cfg_attr(
    all(target_arch = "wasm32", target_os = "unknown"),
    allow(
        clippy::future_not_send,
        clippy::arc_with_non_send_sync,
        reason = "a page's signer answers through a JavaScript promise, so the futures that await it stay on the page's one thread, and the directory and seal checks a page hands the engine are `MaybeSendSync`, never `Send`, there"
    )
)]

pub mod crypto;
pub mod encryption;
pub mod errors;
pub mod group;
pub mod history;
pub mod keys_now;
pub mod peer;
pub mod persistence;
pub mod pump;
pub mod released_text;
pub mod schedule;
pub mod seal_check;
pub mod seal_checks;
pub mod signer;
pub mod welcome;

#[cfg(test)]
mod content_keys_tests {
    include!("content_keys_tests.rs");
}

/// Fixtures a host's group tests drive: an in-memory workspace transport and a fixed policy.
#[cfg(any(test, feature = "test-support"))]
#[allow(
    clippy::wildcard_imports,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    reason = "test fixtures: a poisoned lock is the test failing"
)]
pub mod testing;

pub use collab_types::{
    CONTENT_KEY_EXPORTER_LABEL, ContentKeyring, ContentKeys, HISTORY_TRANSPORT_EXPORTER_LABEL,
    KeyHistory, MAX_HISTORY_KEYS, MEDIA_STREAM_TAG_LEN, SenderMediaKeys, history_record,
};
pub use crypto::{CIPHERSUITE, MemberKey};
pub use encryption::*;
pub use errors::{Error, Result, WelcomeRefusal};
pub use group::{KeyGroup, MemberAddition};
pub use history::*;
pub use keys_now::KeysNow;
#[cfg(not(target_arch = "wasm32"))]
pub use peer::Files;
pub use peer::{Access, GroupPeer, PeerEvent, PeerStates, Reconciled, Signed, Staged, backs};
pub use persistence::VaultKey;
pub use pump::*;
pub use released_text::{MAX_RELEASED_TEXT, ReleasedFor, open_released_text, seal_released_text};
pub use schedule::*;
pub use seal_check::SealCheck;
pub use seal_checks::*;
pub use signer::{DeviceSigner, SignFuture};
// Re-exported so callers can take/return KeyPackage values without
// pulling openmls into their own Cargo.toml — a version-pinning
// hazard if openmls reshapes `KeyPackage`, flagged in the README.
pub use openmls::prelude::KeyPackage;

/// Encode a public MLS key package for durable handle registration.
///
/// # Errors
///
/// Returns [`Error::TlsCodec`] if `OpenMLS` cannot encode the package.
pub fn encode_key_package(package: &KeyPackage) -> Result<Vec<u8>> {
    use openmls::prelude::tls_codec::Serialize as _;
    package.tls_serialize_detached().map_err(Error::tls_codec)
}

/// Decode a public MLS key package previously produced by
/// [`encode_key_package`], refusing trailing bytes.
///
/// # Errors
///
/// Returns [`Error::TlsCodec`] for malformed or non-canonical bytes.
pub fn decode_key_package(bytes: &[u8]) -> Result<KeyPackage> {
    use openmls::prelude::OpenMlsProvider as _;
    use openmls::prelude::tls_codec::Deserialize as _;

    let provider = crate::welcome::Provider::default();
    openmls::prelude::KeyPackageIn::tls_deserialize_exact(bytes)
        .map_err(Error::tls_codec)
        .and_then(|package| {
            package
                .validate(provider.crypto(), openmls::prelude::ProtocolVersion::Mls10)
                .map_err(Error::openmls)
        })
}
