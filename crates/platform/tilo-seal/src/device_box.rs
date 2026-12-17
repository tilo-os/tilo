//! Boxes addressed to a device by its Ed25519 identity key alone: RFC 9180
//! HPKE, base mode, `DHKEM(X25519, HKDF-SHA256)` / `HKDF-SHA256` /
//! `ChaCha20-Poly1305`, to the X25519 form of that key.
//!
//! This is the one classical public-key seal left. A sender that knows a
//! device only by its identity key has no post-quantum key of the device's
//! to seal to: the device certificate names an Ed25519 key and nothing
//! else. Everything that can carry a recipient's key seals with
//! [`crate::hpke`] (X-Wing) instead. A box here carries its own version
//! byte, so neither kind ever opens as the other.

use hpke_rs::hpke_types::{AeadAlgorithm, KdfAlgorithm, KemAlgorithm};
use hpke_rs::{Hpke, HpkePrivateKey, HpkePublicKey, Mode};
use hpke_rs_rust_crypto::HpkeRustCrypto;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::keys::KEY_LEN;
use crate::label::Label;

/// The version byte of a device box.
pub const DEVICE_BOX_VERSION: u8 = 1;
const TAG_LEN: usize = 16;

fn suite() -> Hpke<HpkeRustCrypto> {
    Hpke::new(
        Mode::Base,
        KemAlgorithm::DhKem25519,
        KdfAlgorithm::HkdfSha256,
        AeadAlgorithm::ChaCha20Poly1305,
    )
}

/// Seal `plaintext` to the device whose X25519 public key (the Montgomery
/// form of its Ed25519 identity key) is `recipient`.
///
/// # Errors
///
/// [`Error::InvalidKey`] for a degenerate key, [`Error::Randomness`] when no
/// randomness is available.
pub fn seal(
    recipient: &[u8; KEY_LEN],
    label: Label,
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let pk = HpkePublicKey::new(recipient.to_vec());
    let (enc, ciphertext) = suite()
        .seal(&pk, label.as_bytes(), aad, plaintext, None, None, None)
        .map_err(|error| match error {
            hpke_rs::HpkeError::InsufficientRandomness => Error::Randomness,
            hpke_rs::HpkeError::CryptoError(_) | hpke_rs::HpkeError::InvalidInput => {
                Error::InvalidKey
            }
            _ => Error::Seal,
        })?;
    if enc.len() != KEY_LEN {
        return Err(Error::Seal);
    }
    let mut out = Vec::with_capacity(
        1usize
            .saturating_add(KEY_LEN)
            .saturating_add(ciphertext.len()),
    );
    out.push(DEVICE_BOX_VERSION);
    out.extend_from_slice(&enc);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Open a box [`seal`] sealed, with the device's X25519 scalar (its Ed25519
/// signing key's scalar).
///
/// # Errors
///
/// [`Error::UnsupportedVersion`] for another kind of box,
/// [`Error::Malformed`] for one too short, and [`Error::Authentication`] when
/// the key, label, AAD or bytes differ.
pub fn open(
    scalar: &[u8; KEY_LEN],
    label: Label,
    aad: &[u8],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    let (&version, rest) = sealed
        .split_first()
        .ok_or(Error::Malformed("empty device box"))?;
    if version != DEVICE_BOX_VERSION {
        return Err(Error::UnsupportedVersion(version));
    }
    if rest.len() < KEY_LEN + TAG_LEN {
        return Err(Error::Malformed("device box too short"));
    }
    let (enc, ciphertext) = rest.split_at(KEY_LEN);
    let sk = HpkePrivateKey::new(scalar.to_vec());
    suite()
        .open(
            enc,
            &sk,
            label.as_bytes(),
            aad,
            ciphertext,
            None,
            None,
            None,
        )
        .map(Zeroizing::new)
        .map_err(|_| Error::Authentication)
}

/// The length of a device box around `plaintext_len` bytes.
#[must_use]
pub const fn sealed_len(plaintext_len: usize) -> usize {
    1usize
        .saturating_add(KEY_LEN)
        .saturating_add(plaintext_len)
        .saturating_add(TAG_LEN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_boxes_bind_label_aad_and_recipient_and_never_open_as_hybrid_boxes() {
        let scalar = [5_u8; 32];
        let public = crate::keys::x25519_public_key(&scalar).unwrap();
        let sealed = seal(&public, Label::SenderMediaKeys, b"aad", b"hello").unwrap();
        assert_eq!(sealed.len(), sealed_len(5));
        assert_eq!(
            open(&scalar, Label::SenderMediaKeys, b"aad", &sealed)
                .unwrap()
                .as_slice(),
            b"hello"
        );
        assert_eq!(
            open(&scalar, Label::ReleasedPageText, b"aad", &sealed),
            Err(Error::Authentication)
        );
        assert_eq!(
            open(&scalar, Label::SenderMediaKeys, b"other", &sealed),
            Err(Error::Authentication)
        );
        assert_eq!(
            open(&[6; 32], Label::SenderMediaKeys, b"aad", &sealed),
            Err(Error::Authentication)
        );
        assert!(
            crate::hpke::SealedBox::from_bytes(&sealed).is_err(),
            "a device box is no hybrid box"
        );
        assert!(open(&scalar, Label::SenderMediaKeys, b"aad", &sealed[..20]).is_err());
    }
}
