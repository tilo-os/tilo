//! Key types. Secret halves are zeroized on drop, compare in constant
//! time, and never print their bytes.

use hpke_rs_crypto::HpkeCrypto as _;
use hpke_rs_crypto::types::KemAlgorithm;
use hpke_rs_rust_crypto::HpkeRustCrypto;
use subtle::ConstantTimeEq as _;
use zeroize::Zeroizing;

use crate::error::{Error, Result};

pub const KEY_LEN: usize = 32;

/// Fill `out` from the operating system CSPRNG.
///
/// # Errors
///
/// [`Error::Randomness`] when the OS cannot supply randomness.
pub fn fill_random(out: &mut [u8]) -> Result<()> {
    getrandom::fill(out).map_err(|_| Error::Randomness)
}

/// A 256-bit symmetric key (content key, vault key, key-encryption key).
#[derive(Clone)]
pub struct SymmetricKey(Zeroizing<[u8; KEY_LEN]>);

impl SymmetricKey {
    /// Wrap existing key bytes (from a secret service, a KDF, an unwrap).
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// Copy key bytes out of a slice of exactly [`KEY_LEN`] bytes.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidKey`] for any other length.
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let mut key = Zeroizing::new([0_u8; KEY_LEN]);
        if bytes.len() != KEY_LEN {
            return Err(Error::InvalidKey);
        }
        key.copy_from_slice(bytes);
        Ok(Self(key))
    }

    /// Draw a fresh key from the OS CSPRNG.
    ///
    /// # Errors
    ///
    /// [`Error::Randomness`] when the OS cannot supply randomness.
    pub fn generate() -> Result<Self> {
        let mut key = Zeroizing::new([0_u8; KEY_LEN]);
        fill_random(key.as_mut())?;
        Ok(Self(key))
    }

    /// The raw key bytes, for handing to a secret store. Keep the borrow
    /// short; never log it.
    pub fn expose_secret(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    /// A short public identifier for this key: the first 8 bytes of
    /// HKDF-SHA256 output under a fixed label. Stored in envelope headers
    /// so opening with the wrong key fails fast and distinguishably from
    /// tampering. It reveals nothing a trial decryption would not.
    pub fn key_id(&self) -> KeyId {
        let hk = hkdf::Hkdf::<sha2::Sha256>::new(None, self.0.as_ref());
        let mut id = [0_u8; KEY_ID_LEN];
        // Expanding 8 bytes from SHA-256 HKDF cannot exceed the 255*32 limit.
        if hk.expand(b"tilo-seal/v1/key-id", &mut id).is_err() {
            return KeyId([0; KEY_ID_LEN]);
        }
        KeyId(id)
    }
}

impl PartialEq for SymmetricKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_ref().ct_eq(other.0.as_ref()).into()
    }
}

impl Eq for SymmetricKey {}

impl std::fmt::Debug for SymmetricKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SymmetricKey").field(&self.key_id()).finish()
    }
}

pub const KEY_ID_LEN: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyId(pub [u8; KEY_ID_LEN]);

impl std::fmt::Debug for KeyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KeyId({})", hex::encode(self.0))
    }
}

/// Length of a recipient's public key: an X-Wing encapsulation key, the
/// ML-KEM-768 encapsulation key followed by the X25519 public key.
pub const PUBLIC_KEY_LEN: usize = x_wing::ENCAPSULATION_KEY_SIZE;

/// A recipient's public key for [`crate::hpke`]: an X-Wing (X25519 +
/// ML-KEM-768) encapsulation key. A box sealed to it stays closed unless
/// both X25519 and ML-KEM-768 are broken.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PublicKey(Box<[u8; PUBLIC_KEY_LEN]>);

impl PublicKey {
    /// Wrap [`PUBLIC_KEY_LEN`] public-key bytes.
    pub fn from_bytes(bytes: [u8; PUBLIC_KEY_LEN]) -> Self {
        Self(Box::new(bytes))
    }

    /// Parse a slice of exactly [`PUBLIC_KEY_LEN`] bytes that decodes as an
    /// X-Wing encapsulation key.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidKey`] for another length or an ML-KEM key that fails
    /// its validity check.
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        x_wing::EncapsulationKey::try_from(bytes).map_err(|_| Error::InvalidKey)?;
        <[u8; PUBLIC_KEY_LEN]>::try_from(bytes)
            .map(Self::from_bytes)
            .map_err(|_| Error::InvalidKey)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.to_vec()
    }

    pub fn as_bytes(&self) -> &[u8; PUBLIC_KEY_LEN] {
        &self.0
    }

    /// A 32-byte digest naming this key, for records and logs that only need
    /// to tell keys apart.
    pub fn fingerprint(&self) -> [u8; 32] {
        use sha2::Digest as _;
        sha2::Sha256::new()
            .chain_update(b"tilo-seal/v2/public-key")
            .chain_update(self.0.as_slice())
            .finalize()
            .into()
    }
}

impl std::fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PublicKey({}..)", hex::encode(&self.fingerprint()[..4]))
    }
}

/// A recipient's private key: the 32-byte X-Wing seed, which expands to
/// both the ML-KEM-768 and the X25519 private keys.
#[derive(Clone)]
pub struct SecretKey(Zeroizing<[u8; KEY_LEN]>);

impl SecretKey {
    /// Draw a fresh private key from the OS CSPRNG.
    ///
    /// # Errors
    ///
    /// [`Error::Randomness`] when the OS cannot supply randomness.
    pub fn generate() -> Result<Self> {
        let mut key = Zeroizing::new([0_u8; KEY_LEN]);
        fill_random(key.as_mut())?;
        Ok(Self(key))
    }

    /// Wrap a stored seed. Every 32-byte value is a valid X-Wing seed.
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// Copy a seed out of a slice of exactly [`KEY_LEN`] bytes.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidKey`] for any other length.
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        SymmetricKey::from_slice(bytes).map(|key| Self(key.0))
    }

    pub fn expose_secret(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    /// The matching public key.
    ///
    /// # Errors
    ///
    /// Never today: every seed expands to a key pair. The `Result` keeps
    /// callers ready for a KEM whose key generation can refuse.
    pub fn public_key(&self) -> Result<PublicKey> {
        use x_wing::{Decapsulator as _, KeyExport as _};
        let decapsulation = x_wing::DecapsulationKey::from(*self.0);
        let encoded = decapsulation.encapsulation_key().to_bytes();
        PublicKey::from_slice(encoded.as_slice())
    }
}

impl PartialEq for SecretKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_ref().ct_eq(other.0.as_ref()).into()
    }
}

impl Eq for SecretKey {}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.public_key() {
            Ok(public) => f.debug_tuple("SecretKey").field(&public).finish(),
            Err(_) => f.write_str("SecretKey(..)"),
        }
    }
}

/// The X25519 public key of a 32-byte scalar (RFC 7748), for protocols
/// whose wire format fixes plain X25519: `WireGuard`'s peer keys and the
/// like. Sealing never uses it; [`SecretKey`] is the X-Wing key.
pub fn x25519_public_key(scalar: &[u8; KEY_LEN]) -> Result<[u8; KEY_LEN]> {
    let public = HpkeRustCrypto::secret_to_public(KemAlgorithm::DhKem25519, scalar)
        .map_err(|_| Error::InvalidKey)?;
    <[u8; KEY_LEN]>::try_from(public.as_slice()).map_err(|_| Error::InvalidKey)
}

#[cfg(test)]
mod tests {
    use super::{PublicKey, SecretKey, SymmetricKey, x25519_public_key};

    #[test]
    fn keys_expand_as_x_wing_and_never_debug_secret_bytes() {
        {
            let key = SymmetricKey::from_bytes([0xab; 32]);
            let rendered = format!("{key:?}");
            assert!(!rendered.contains("abab"), "{rendered}");
            let secret = SecretKey::from_bytes([0xcd; 32]);
            let rendered = format!("{secret:?}");
            assert!(!rendered.contains("cdcd"), "{rendered}");
        }
        // Phase `x_wing_public_key_matches_the_draft_vector`.
        {
            use sha2::Digest as _;
            // draft-connolly-cfrg-xwing-kem, test vector 1: its seed, and the
            // SHA-256 of its 1216-byte encapsulation key.
            let seed: [u8; 32] =
                hex::decode("7f9c2ba4e88f827d616045507605853ed73b8093f6efbc88eb1a6eacfa66ef26")
                    .unwrap()
                    .try_into()
                    .unwrap();
            let public = SecretKey::from_bytes(seed).public_key().unwrap();
            assert_eq!(
                hex::encode(sha2::Sha256::digest(public.as_bytes())),
                "2e816deebcd76c5c80d0cd2d174478871658e8e2ff42bc9d4a6e486372e856bb",
                "the whole encapsulation key of the draft's vector"
            );
            assert_eq!(
                PublicKey::from_slice(public.as_bytes()).unwrap(),
                public,
                "a derived key parses back"
            );
            assert!(PublicKey::from_slice(&public.as_bytes()[1..]).is_err());
        }
        // Phase `x25519_public_key_matches_rfc7748_vector`.
        {
            // RFC 7748 section 6.1, Alice.
            let sk: [u8; 32] =
                hex::decode("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a")
                    .unwrap()
                    .try_into()
                    .unwrap();
            assert_eq!(
                hex::encode(x25519_public_key(&sk).unwrap()),
                "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"
            );
        }
    }
}
