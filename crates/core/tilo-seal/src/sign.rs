//! Hybrid signatures: Ed25519 and ML-DSA-65 (FIPS 204) together, from one
//! 32-byte seed.
//!
//! A key's holder keeps one secret, the seed its Ed25519 key is made from.
//! The ML-DSA-65 key is derived from that seed under its own label
//! ([`ML_DSA_SEED_LABEL`]), and so is the device's X-Wing key
//! ([`kem_secret_key`]), so a device that can sign as itself can also open
//! what is sealed to it, and nothing else has to be stored or backed up.
//!
//! A [`HybridSignature`] verifies only when both halves do, each over the
//! message behind the same domain prefix ([`HYBRID_PREFIX`]). The prefix
//! makes the two halves inseparable from the pair: an Ed25519 half lifted
//! out of a hybrid signature never verifies as an Ed25519 signature over the
//! message alone, so a forger who breaks one scheme forges nothing.
//!
//! A [`HybridPublicKey`]'s [`HybridPublicKey::name`] is a commitment to both
//! halves. Whoever pins that name pins the ML-DSA half too, which is what
//! keeps a pinned identity unforgeable once Ed25519 alone is broken.

use ml_dsa::{EncodedSignature, EncodedVerifyingKey, MlDsa65};
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::keys::{KEY_LEN, SecretKey};

/// The length of an ML-DSA-65 public key.
pub const ML_DSA_PUBLIC_KEY_LEN: usize = 1952;
/// The length of an ML-DSA-65 signature.
pub const ML_DSA_SIGNATURE_LEN: usize = 3309;
/// The length of an Ed25519 signature.
pub const ED25519_SIGNATURE_LEN: usize = 64;
/// The wire length of a [`HybridSignature`]: the Ed25519 half, then the
/// ML-DSA-65 half.
pub const HYBRID_SIGNATURE_LEN: usize = ED25519_SIGNATURE_LEN + ML_DSA_SIGNATURE_LEN;
/// The wire length of a [`HybridPublicKey`]: the Ed25519 key, then the
/// ML-DSA-65 key.
pub const HYBRID_PUBLIC_KEY_LEN: usize = KEY_LEN + ML_DSA_PUBLIC_KEY_LEN;

/// What both halves sign in front of the message.
pub const HYBRID_PREFIX: &[u8] = b"tilo-hybrid-signature-v1\0";
/// The FIPS 204 context string of every ML-DSA half.
const ML_DSA_CONTEXT: &[u8] = b"tilo";
/// The BLAKE3 derive-key label that turns a key's seed into its ML-DSA-65 seed.
pub const ML_DSA_SEED_LABEL: &str = "tilo ml-dsa-65 key from an ed25519 seed v1";
/// The BLAKE3 derive-key label that turns a device's seed into its X-Wing seed.
pub const KEM_SEED_LABEL: &str = "tilo x-wing key from an ed25519 seed v1";
/// The BLAKE3 derive-key label of [`HybridPublicKey::name`].
const NAME_LABEL: &str = "tilo hybrid public key name v1";

/// A signing key that signs with both halves. Made from the 32-byte seed its
/// Ed25519 key is made from.
pub struct HybridSigningKey {
    ed25519: ed25519_dalek::SigningKey,
    ml_dsa: ml_dsa::SigningKey<MlDsa65>,
}

impl HybridSigningKey {
    /// The hybrid key of `seed`: the Ed25519 key `seed` is, and the ML-DSA-65
    /// key derived from it under [`ML_DSA_SEED_LABEL`].
    #[must_use]
    pub fn from_seed(seed: &[u8; KEY_LEN]) -> Self {
        let ml_dsa_seed = Zeroizing::new(blake3::derive_key(ML_DSA_SEED_LABEL, seed));
        Self {
            ed25519: ed25519_dalek::SigningKey::from_bytes(seed),
            ml_dsa: ml_dsa::SigningKey::from_seed(&(*ml_dsa_seed).into()),
        }
    }

    /// Both public halves.
    #[must_use]
    pub fn public_key(&self) -> HybridPublicKey {
        let encoded = self.ml_dsa.expanded_key().verifying_key().encode();
        let mut ml_dsa = Box::new([0; ML_DSA_PUBLIC_KEY_LEN]);
        ml_dsa.copy_from_slice(&encoded);
        HybridPublicKey {
            ed25519: self.ed25519.verifying_key().to_bytes(),
            ml_dsa,
        }
    }

    /// Sign `message` with both halves. Deterministic: the same key and
    /// message give the same signature.
    ///
    /// # Panics
    ///
    /// Never: the one failure FIPS 204 names is a context string over 255
    /// bytes, and [`ML_DSA_CONTEXT`] is four.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "the context string is a four-byte constant"
    )]
    pub fn sign(&self, message: &[u8]) -> HybridSignature {
        use ed25519_dalek::Signer as _;
        let prefixed = prefixed(message);
        let ed25519 = self.ed25519.sign(&prefixed).to_bytes();
        let encoded = self
            .ml_dsa
            .expanded_key()
            .sign_deterministic(&prefixed, ML_DSA_CONTEXT)
            .expect("a four-byte context")
            .encode();
        let mut ml_dsa = Box::new([0; ML_DSA_SIGNATURE_LEN]);
        ml_dsa.copy_from_slice(&encoded);
        HybridSignature { ed25519, ml_dsa }
    }
}

impl std::fmt::Debug for HybridSigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HybridSigningKey")
            .field("name", &hex::encode(self.public_key().name()))
            .finish_non_exhaustive()
    }
}

/// Both public halves of a hybrid key.
#[derive(Clone, PartialEq, Eq)]
pub struct HybridPublicKey {
    /// The Ed25519 key, which is also what the transport authenticates a
    /// device as.
    pub ed25519: [u8; KEY_LEN],
    /// The encoded ML-DSA-65 key.
    pub ml_dsa: Box<[u8; ML_DSA_PUBLIC_KEY_LEN]>,
}

impl HybridPublicKey {
    /// A 32-byte commitment to both halves. Two keys share a name only if
    /// both their halves are equal.
    #[must_use]
    pub fn name(&self) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new_derive_key(NAME_LABEL);
        hasher.update(&self.ed25519);
        hasher.update(self.ml_dsa.as_slice());
        *hasher.finalize().as_bytes()
    }

    /// Check that `signature` is this key's over `message`: both halves,
    /// the Ed25519 one strictly.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidKey`] for an Ed25519 half that is no curve point, and
    /// [`Error::Authentication`] when either half does not verify.
    pub fn verify(&self, message: &[u8], signature: &HybridSignature) -> Result<()> {
        let prefixed = prefixed(message);
        let ed25519 = ed25519_dalek::VerifyingKey::from_bytes(&self.ed25519)
            .map_err(|_| Error::InvalidKey)?;
        ed25519
            .verify_strict(
                &prefixed,
                &ed25519_dalek::Signature::from_bytes(&signature.ed25519),
            )
            .map_err(|_| Error::Authentication)?;
        let key = ml_dsa::VerifyingKey::<MlDsa65>::decode(
            &EncodedVerifyingKey::<MlDsa65>::try_from(self.ml_dsa.as_slice())
                .map_err(|_| Error::InvalidKey)?,
        );
        let encoded = EncodedSignature::<MlDsa65>::try_from(signature.ml_dsa.as_slice())
            .map_err(|_| Error::Authentication)?;
        let decoded =
            ml_dsa::Signature::<MlDsa65>::decode(&encoded).ok_or(Error::Authentication)?;
        if key.verify_with_context(&prefixed, ML_DSA_CONTEXT, &decoded) {
            Ok(())
        } else {
            Err(Error::Authentication)
        }
    }

    /// The wire form: the Ed25519 key, then the ML-DSA-65 key.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HYBRID_PUBLIC_KEY_LEN);
        out.extend_from_slice(&self.ed25519);
        out.extend_from_slice(self.ml_dsa.as_slice());
        out
    }

    /// Read [`Self::to_bytes`].
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for bytes of another length.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != HYBRID_PUBLIC_KEY_LEN {
            return Err(Error::Malformed("hybrid public key length"));
        }
        let (ed25519, ml_dsa) = bytes.split_at(KEY_LEN);
        Ok(Self {
            ed25519: ed25519
                .try_into()
                .map_err(|_| Error::Malformed("hybrid public key length"))?,
            ml_dsa: Box::new(
                ml_dsa
                    .try_into()
                    .map_err(|_| Error::Malformed("hybrid public key length"))?,
            ),
        })
    }
}

impl std::fmt::Debug for HybridPublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HybridPublicKey")
            .field("ed25519", &hex::encode(self.ed25519))
            .field("name", &hex::encode(self.name()))
            .finish_non_exhaustive()
    }
}

/// An Ed25519 signature and an ML-DSA-65 signature over the same message.
#[derive(Clone, PartialEq, Eq)]
pub struct HybridSignature {
    pub ed25519: [u8; ED25519_SIGNATURE_LEN],
    pub ml_dsa: Box<[u8; ML_DSA_SIGNATURE_LEN]>,
}

impl HybridSignature {
    /// The wire form: the Ed25519 half, then the ML-DSA-65 half.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HYBRID_SIGNATURE_LEN);
        out.extend_from_slice(&self.ed25519);
        out.extend_from_slice(self.ml_dsa.as_slice());
        out
    }

    /// Read [`Self::to_bytes`].
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for bytes of another length.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != HYBRID_SIGNATURE_LEN {
            return Err(Error::Malformed("hybrid signature length"));
        }
        let (ed25519, ml_dsa) = bytes.split_at(ED25519_SIGNATURE_LEN);
        Ok(Self {
            ed25519: ed25519
                .try_into()
                .map_err(|_| Error::Malformed("hybrid signature length"))?,
            ml_dsa: Box::new(
                ml_dsa
                    .try_into()
                    .map_err(|_| Error::Malformed("hybrid signature length"))?,
            ),
        })
    }
}

impl std::fmt::Debug for HybridSignature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HybridSignature").finish_non_exhaustive()
    }
}

/// The X-Wing key a device opens boxes sealed to it with, derived from the
/// seed its signing keys are made from under [`KEM_SEED_LABEL`].
#[must_use]
pub fn kem_secret_key(seed: &[u8; KEY_LEN]) -> SecretKey {
    SecretKey::from_bytes(*Zeroizing::new(blake3::derive_key(KEM_SEED_LABEL, seed)))
}

fn prefixed(message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HYBRID_PREFIX.len().saturating_add(message.len()));
    out.extend_from_slice(HYBRID_PREFIX);
    out.extend_from_slice(message);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hybrid_signature_needs_both_halves_from_one_seed() {
        let key = HybridSigningKey::from_seed(&[7; 32]);
        let public = key.public_key();
        assert_eq!(
            public.ed25519,
            ed25519_dalek::SigningKey::from_bytes(&[7; 32])
                .verifying_key()
                .to_bytes(),
            "the Ed25519 half is the seed's own key"
        );
        assert_eq!(
            HybridSigningKey::from_seed(&[7; 32]).public_key(),
            public,
            "the ML-DSA half is derived, so one seed is the whole key"
        );
        let signature = key.sign(b"statement");
        assert_eq!(key.sign(b"statement"), signature, "deterministic");
        public.verify(b"statement", &signature).unwrap();

        assert_eq!(
            public.verify(b"other", &signature),
            Err(Error::Authentication)
        );
        let mut ed_forged = signature.clone();
        ed_forged.ed25519[0] ^= 1;
        assert_eq!(
            public.verify(b"statement", &ed_forged),
            Err(Error::Authentication)
        );
        let mut pq_forged = signature.clone();
        pq_forged.ml_dsa[100] ^= 1;
        assert_eq!(
            public.verify(b"statement", &pq_forged),
            Err(Error::Authentication)
        );

        // A key that shares the Ed25519 half but not the ML-DSA half is
        // another name, and its signatures are not this key's.
        let other = HybridSigningKey::from_seed(&[8; 32]).public_key();
        let mixed = HybridPublicKey {
            ed25519: public.ed25519,
            ml_dsa: other.ml_dsa,
        };
        assert_ne!(mixed.name(), public.name());
        assert_eq!(
            mixed.verify(b"statement", &signature),
            Err(Error::Authentication)
        );

        // The Ed25519 half is no Ed25519 signature over the message alone.
        let plain = ed25519_dalek::VerifyingKey::from_bytes(&public.ed25519).unwrap();
        assert!(
            plain
                .verify_strict(
                    b"statement",
                    &ed25519_dalek::Signature::from_bytes(&signature.ed25519)
                )
                .is_err()
        );

        assert_eq!(
            HybridSignature::from_bytes(&signature.to_bytes()).unwrap(),
            signature
        );
        assert_eq!(
            HybridPublicKey::from_bytes(&public.to_bytes()).unwrap(),
            public
        );
        assert!(HybridSignature::from_bytes(&signature.to_bytes()[1..]).is_err());
        assert_eq!(signature.to_bytes().len(), HYBRID_SIGNATURE_LEN);
    }

    #[test]
    fn a_device_opens_what_is_sealed_to_the_kem_key_of_its_seed() {
        let seed = [9; 32];
        let public = kem_secret_key(&seed).public_key().unwrap();
        let sealed =
            crate::hpke::seal(&public, crate::Label::SenderMediaKeys, b"aad", b"keys").unwrap();
        let opened = crate::hpke::open(
            &kem_secret_key(&seed),
            crate::Label::SenderMediaKeys,
            b"aad",
            &sealed,
        )
        .unwrap();
        assert_eq!(opened.as_slice(), b"keys");
        assert!(
            crate::hpke::open(
                &kem_secret_key(&[10; 32]),
                crate::Label::SenderMediaKeys,
                b"aad",
                &sealed
            )
            .is_err()
        );
    }
}
