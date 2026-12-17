//! `tilo-seal` — the single reviewed home for Tilo's sealing constructions.
//!
//! * [`hpke`]: seal to a hybrid post-quantum public key with RFC 9180 HPKE
//!   (base mode, X-Wing = X25519 + ML-KEM-768, HKDF-SHA256,
//!   ChaCha20-Poly1305). Used for anything addressed to a device or member
//!   key: enrollment offers, per-device secrets, key history for channel
//!   joiners.
//! * `tls` (feature `tls`): the `X25519MLKEM768` hybrid key exchange every
//!   Tilo TLS and QUIC connection offers first.
//! * [`device_box`]: classical X25519 HPKE to a device known only by its
//!   Ed25519 identity key, the one public-key seal without a post-quantum
//!   half.
//! * [`sign`]: hybrid Ed25519 + ML-DSA-65 signatures from one seed, and
//!   the X-Wing key a device opens its boxes with, derived from that seed.
//! * [`content`]: content a record references, sealed in chunks under a
//!   fresh key its reference carries.
//! * [`envelope`]: at-rest XChaCha20-Poly1305 envelopes under a symmetric
//!   key or an Argon2id password, with a versioned header, 192-bit random
//!   nonces, mandatory [`Context`] binding and key wrapping.
//! * [`live`]: live-session frames, XChaCha20-Poly1305 with a random nonce
//!   in each frame, for keys a sender's every session derives alike.
//! * [`discord_voice`]: the `*_rtpsize` AEAD modes (AES-256-GCM,
//!   XChaCha20-Poly1305) Discord's voice gateway fixes for RTP.
//! * [`secret_service`]: the Secret Service API's session encryption
//!   (Diffie-Hellman, AES-128-CBC), fixed by that specification.
//! * [`web`]: AES-256-GCM under an HKDF-SHA256 key, the wrap a browser
//!   computes with `WebCrypto`, so native code opens what a page sealed.
//! * [`wrapped`]: one framed, password-wrapped ciphertext artifact kind
//!   (a fresh content key under a password, the content under that key),
//!   with the migration password policy every such artifact shares.
//! * [`compat`]: the fixed KDFs, AES-CBC, Triple-DES-CBC and AES-CTR of other
//!   applications' on-disk formats (Chromium `OSCrypt`, rclone obscure, NSS
//!   saved logins) that Tilo imports.
//!
//! Every operation takes a [`Label`] from one closed registry, so each
//! ciphertext is bound to a single purpose. Secret key types zeroize on
//! drop, compare in constant time and redact themselves from `Debug`.

#![cfg_attr(
    test,
    allow(
        clippy::arithmetic_side_effects,
        reason = "in a test these are the assertion, not a hazard"
    )
)]

pub mod compat;
pub mod content;
pub mod device_box;
pub mod discord_voice;
pub mod envelope;
pub mod error;
pub mod hpke;
pub mod keys;
pub mod label;
pub mod live;
pub mod secret_service;
pub mod sign;
#[cfg(feature = "tls")]
pub mod tls;
pub mod web;
pub mod wrapped;

pub use envelope::{Context, PasswordParams};
pub use error::{Error, Result};
pub use hpke::SealedBox;
pub use keys::{
    KeyId, PUBLIC_KEY_LEN, PublicKey, SecretKey, SymmetricKey, fill_random, x25519_public_key,
};
pub use label::Label;
pub use wrapped::{Frame, FrameError, migration_password};
