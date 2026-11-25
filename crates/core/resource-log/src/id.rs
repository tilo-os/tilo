//! Ids, hashes and keys.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A BLAKE3 hash.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub struct Hash(pub [u8; 32]);

impl Hash {
    /// The hash of `bytes` under a purpose label, so a hash made for one purpose never
    /// stands for another.
    pub fn of(label: &str, bytes: &[u8]) -> Self {
        let mut hasher = blake3::Hasher::new_derive_key(label);
        hasher.update(bytes);
        Self(*hasher.finalize().as_bytes())
    }
}

impl fmt::Debug for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        short_hex(f, &self.0)
    }
}

/// A resource's id. A log's id is the id of the resource that starts it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub struct ResourceId(pub [u8; 16]);

/// A log's id: the id of its root resource.
pub type LogId = ResourceId;

impl ResourceId {
    /// The id of the `n`-th resource the `seq`-th entry of `device` in `log` makes. Every
    /// device computes the same id, and no two entries make the same one.
    pub fn made(log: LogId, device: DeviceKey, seq: u64, n: u32) -> Self {
        let mut hasher = blake3::Hasher::new_derive_key("tilo resource-log resource id");
        hasher.update(&log.0);
        hasher.update(&device.0);
        hasher.update(&seq.to_le_bytes());
        hasher.update(&n.to_le_bytes());
        let mut id = [0_u8; 16];
        id.copy_from_slice(hasher.finalize().as_bytes().get(..16).unwrap_or(&[0; 16]));
        Self(id)
    }

    /// An id from a name, for fixed resources and tests.
    pub fn named(name: &str) -> Self {
        let hash = Hash::of("tilo resource-log named id", name.as_bytes());
        let mut id = [0_u8; 16];
        id.copy_from_slice(hash.0.get(..16).unwrap_or(&[0; 16]));
        Self(id)
    }
}

impl fmt::Debug for ResourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        short_hex(f, &self.0)
    }
}

/// A device's Ed25519 public key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub struct DeviceKey(pub [u8; 32]);

impl fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("device:")?;
        short_hex(f, &self.0)
    }
}

/// A member: a person's identity key, or an agent's.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub struct MemberId(pub [u8; 32]);

impl fmt::Debug for MemberId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("member:")?;
        short_hex(f, &self.0)
    }
}

/// A workspace's id.
#[derive(
    Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default, Debug,
)]
pub struct WorkspaceId(pub [u8; 16]);

/// A place in a log's order, from 1. Position 0 is before the first entry.
pub type Position = u64;

/// An origin's term.
pub type Epoch = u64;

/// An Ed25519 signature.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Signature(pub [u8; 32], pub [u8; 32]);

impl Signature {
    pub fn to_bytes(self) -> [u8; 64] {
        let mut out = [0_u8; 64];
        let (a, b) = out.split_at_mut(32);
        a.copy_from_slice(&self.0);
        b.copy_from_slice(&self.1);
        out
    }

    pub fn from_bytes(bytes: [u8; 64]) -> Self {
        let mut a = [0_u8; 32];
        let mut b = [0_u8; 32];
        let (x, y) = bytes.split_at(32);
        a.copy_from_slice(x);
        b.copy_from_slice(y);
        Self(a, b)
    }
}

impl fmt::Debug for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sig:")?;
        short_hex(f, &self.0)
    }
}

/// A key that signs: a device's, a person's identity, or a server's.
pub struct Signer {
    key: ed25519_dalek::SigningKey,
}

impl Signer {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            key: ed25519_dalek::SigningKey::from_bytes(&seed),
        }
    }

    /// A signer from a name, for tests and examples.
    pub fn named(name: &str) -> Self {
        Self::from_seed(Hash::of("tilo resource-log named signer", name.as_bytes()).0)
    }

    pub fn device(&self) -> DeviceKey {
        DeviceKey(self.key.verifying_key().to_bytes())
    }

    pub fn member(&self) -> MemberId {
        MemberId(self.key.verifying_key().to_bytes())
    }

    pub fn sign(&self, label: &str, bytes: &[u8]) -> Signature {
        use ed25519_dalek::Signer as _;
        let digest = Hash::of(label, bytes);
        Signature::from_bytes(self.key.sign(&digest.0).to_bytes())
    }
}

impl fmt::Debug for Signer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signer({:?})", self.device())
    }
}

/// Whether `signature` is `key`'s over `bytes` under `label`.
pub fn verify(key: &[u8; 32], label: &str, bytes: &[u8], signature: &Signature) -> bool {
    let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(key) else {
        return false;
    };
    let digest = Hash::of(label, bytes);
    let signature = ed25519_dalek::Signature::from_bytes(&signature.to_bytes());
    key.verify_strict(&digest.0, &signature).is_ok()
}

fn short_hex(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    for b in bytes.iter().take(6) {
        write!(f, "{b:02x}")?;
    }
    Ok(())
}
