//! Public-key sealing: RFC 9180 HPKE, base mode, with the X-Wing hybrid KEM
//! (X25519 + ML-KEM-768, `draft-connolly-cfrg-xwing-kem`) / `HKDF-SHA256` /
//! `ChaCha20-Poly1305`.
//!
//! A box stays closed to anyone who cannot break both X25519 and
//! ML-KEM-768 (FIPS 203), so ciphertext recorded today does not open once a
//! quantum computer breaks X25519 alone.
//!
//! The [`Label`] is the HPKE `info` string, so a box sealed for one purpose
//! never opens for another. Optional associated data is authenticated but
//! not encrypted; the opener must present the same bytes.

use hpke_rs::hpke_types::{AeadAlgorithm, KdfAlgorithm, KemAlgorithm};
use hpke_rs::{Hpke, HpkePrivateKey, HpkePublicKey, Mode};
use hpke_rs_rust_crypto::HpkeRustCrypto;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::keys::{PublicKey, SecretKey};
use crate::label::Label;

/// Version 2: the X-Wing suite. Version 1 boxes (DHKEM-X25519) are refused.
pub const SEALED_BOX_VERSION: u8 = 2;
/// Length of the KEM ciphertext at the start of a box.
pub const ENC_LEN: usize = x_wing::CIPHERTEXT_SIZE;
const ENC_END: usize = 1 + ENC_LEN;
const TAG_LEN: usize = 16;

fn suite() -> Hpke<HpkeRustCrypto> {
    Hpke::new(
        Mode::Base,
        KemAlgorithm::XWingDraft06,
        KdfAlgorithm::HkdfSha256,
        AeadAlgorithm::ChaCha20Poly1305,
    )
}

#[derive(Clone, PartialEq, Eq)]
pub struct SealedBox {
    enc: Box<[u8; ENC_LEN]>,
    ciphertext: Vec<u8>,
}

impl SealedBox {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(ENC_END.saturating_add(self.ciphertext.len()));
        out.push(SEALED_BOX_VERSION);
        out.extend_from_slice(self.enc.as_slice());
        out.extend_from_slice(&self.ciphertext);
        out
    }

    /// Parse the wire encoding produced by [`Self::to_bytes`].
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedVersion`] for another version byte, and
    /// [`Error::Malformed`] when the value is too short to hold a tag.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let (&version, rest) = bytes
            .split_first()
            .ok_or(Error::Malformed("empty sealed box"))?;
        if version != SEALED_BOX_VERSION {
            return Err(Error::UnsupportedVersion(version));
        }
        if rest.len() < ENC_LEN.saturating_add(TAG_LEN) {
            return Err(Error::Malformed("sealed box too short"));
        }
        let (enc, ciphertext) = rest.split_at(ENC_LEN);
        Ok(Self {
            enc: Box::new(<[u8; ENC_LEN]>::try_from(enc).map_err(|_| Error::Malformed("enc"))?),
            ciphertext: ciphertext.to_vec(),
        })
    }
}

impl std::fmt::Debug for SealedBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedBox")
            .field("ciphertext_len", &self.ciphertext.len())
            .finish_non_exhaustive()
    }
}

/// The wire length of a box around `plaintext_len` bytes.
#[must_use]
pub const fn sealed_len(plaintext_len: usize) -> usize {
    ENC_END
        .saturating_add(plaintext_len)
        .saturating_add(TAG_LEN)
}

/// Seal `plaintext` to `recipient` for `label`, authenticating `aad`.
///
/// # Errors
///
/// [`Error::InvalidKey`] for a recipient key that does not decode,
/// [`Error::Randomness`] when no randomness is available.
pub fn seal(
    recipient: &PublicKey,
    label: Label,
    aad: &[u8],
    plaintext: &[u8],
) -> Result<SealedBox> {
    let pk = HpkePublicKey::new(recipient.as_bytes().to_vec());
    let (enc, ciphertext) = suite()
        .seal(&pk, label.as_bytes(), aad, plaintext, None, None, None)
        .map_err(|error| match error {
            hpke_rs::HpkeError::InsufficientRandomness => Error::Randomness,
            hpke_rs::HpkeError::CryptoError(_) | hpke_rs::HpkeError::InvalidInput => {
                Error::InvalidKey
            }
            _ => Error::Seal,
        })?;
    Ok(SealedBox {
        enc: Box::new(<[u8; ENC_LEN]>::try_from(enc.as_slice()).map_err(|_| Error::Seal)?),
        ciphertext,
    })
}

/// Open a box sealed by [`seal`] with the recipient's private key. The
/// `label` and `aad` must equal the sealer's.
///
/// # Errors
///
/// [`Error::Authentication`] when the key, label, AAD or bytes differ.
pub fn open(
    recipient: &SecretKey,
    label: Label,
    aad: &[u8],
    sealed: &SealedBox,
) -> Result<Zeroizing<Vec<u8>>> {
    let sk = HpkePrivateKey::new(recipient.expose_secret().to_vec());
    suite()
        .open(
            sealed.enc.as_slice(),
            &sk,
            label.as_bytes(),
            aad,
            &sealed.ciphertext,
            None,
            None,
            None,
        )
        .map(Zeroizing::new)
        .map_err(|_| Error::Authentication)
}

/// Convenience: [`seal`] then [`SealedBox::to_bytes`].
///
/// # Errors
///
/// As [`seal`].
pub fn seal_to_bytes(
    recipient: &PublicKey,
    label: Label,
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    seal(recipient, label, aad, plaintext).map(|sealed| sealed.to_bytes())
}

/// Convenience: [`SealedBox::from_bytes`] then [`open`].
///
/// # Errors
///
/// As [`SealedBox::from_bytes`] and [`open`].
pub fn open_bytes(
    recipient: &SecretKey,
    label: Label,
    aad: &[u8],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    open(recipient, label, aad, &SealedBox::from_bytes(sealed)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_boxes_bind_label_aad_and_recipient() {
        {
            let alice = SecretKey::generate().unwrap();
            let bob = SecretKey::generate().unwrap();
            let sealed = seal(
                &alice.public_key().unwrap(),
                Label::ServerEnrollOffer,
                b"aad",
                b"hello",
            )
            .unwrap();
            let bytes = sealed.to_bytes();
            assert_eq!(bytes.len(), sealed_len(5));
            assert_eq!(bytes.first(), Some(&SEALED_BOX_VERSION));
            assert_eq!(
                &open_bytes(&alice, Label::ServerEnrollOffer, b"aad", &bytes)
                    .unwrap()
                    .as_slice(),
                b"hello"
            );
            assert_eq!(
                open(&alice, Label::DeviceFabricSecret, b"aad", &sealed),
                Err(Error::Authentication)
            );
            assert_eq!(
                open(&alice, Label::ServerEnrollOffer, b"other", &sealed),
                Err(Error::Authentication)
            );
            assert_eq!(
                open(&bob, Label::ServerEnrollOffer, b"aad", &sealed),
                Err(Error::Authentication)
            );
            let mut tampered = bytes.clone();
            if let Some(last) = tampered.last_mut() {
                *last ^= 1;
            }
            assert_eq!(
                open_bytes(&alice, Label::ServerEnrollOffer, b"aad", &tampered),
                Err(Error::Authentication)
            );
            let mut classical = bytes.clone();
            if let Some(first) = classical.first_mut() {
                *first = 1;
            }
            assert!(matches!(
                SealedBox::from_bytes(&classical),
                Err(Error::UnsupportedVersion(1))
            ));
            assert!(SealedBox::from_bytes(&bytes[..20]).is_err());
        }
        // Phase `a_key_that_is_no_x_wing_key_is_refused`.
        {
            assert!(PublicKey::from_slice(&[0; 32]).is_err());
            assert!(
                PublicKey::from_slice(&[0xff; crate::keys::PUBLIC_KEY_LEN]).is_err(),
                "ML-KEM's modulus check refuses an out-of-range key"
            );
        }
    }
}
