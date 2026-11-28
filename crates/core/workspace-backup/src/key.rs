//! The backup's key: what seals its chunks and runs, and names its chunks.

use serde::{Deserialize, Serialize};
use tilo_seal::{Label, PublicKey, SecretKey, SymmetricKey};

use crate::{Error, Result};

/// The key one backup is sealed under. Made once, when its plan is made, and sealed to every
/// owner of the workspaces it keeps ([`Self::seal_to`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupKey(SymmetricKey);

/// The key sealed to one owner's secret-sync key, as the backup's description keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeySlot {
    /// The owner, by their root key (hex).
    pub person: String,
    /// The key, sealed to their secret-sync key (hex).
    pub sealed: String,
}

impl BackupKey {
    /// A new, random key.
    ///
    /// # Errors
    /// The system has no randomness to give.
    pub fn generate() -> Result<Self> {
        SymmetricKey::generate()
            .map(Self)
            .map_err(|error| Error::Format(error.to_string()))
    }

    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(SymmetricKey::from_bytes(bytes))
    }

    /// The key's bytes, for the workspace's vault to keep.
    #[must_use]
    pub fn expose(&self) -> &[u8; 32] {
        self.0.expose_secret()
    }

    pub(crate) const fn sealing(&self) -> &SymmetricKey {
        &self.0
    }

    /// The opaque name a chunk whose content hashes to `hash` is stored under: a keyed hash, so
    /// the same content gets the same name in this backup, and nobody without the key learns
    /// which content it is.
    pub(crate) fn chunk_name(&self, hash: &[u8; 32]) -> String {
        let key = blake3::derive_key("tilo workspace backup v1 chunk names", self.expose());
        hex::encode(blake3::keyed_hash(&key, hash).as_bytes())
    }

    /// The opaque name the run `run` is stored under.
    pub(crate) fn run_name(&self, run: &str) -> String {
        let key = blake3::derive_key("tilo workspace backup v1 run names", self.expose());
        hex::encode(blake3::keyed_hash(&key, run.as_bytes()).as_bytes())
    }

    /// The key sealed to `person`'s secret-sync key `public`, for the backup `repository`.
    ///
    /// # Errors
    /// The public key is not one a key can be sealed to.
    pub fn seal_to(&self, repository: &str, person: &str, public: &PublicKey) -> Result<KeySlot> {
        let sealed = tilo_seal::hpke::seal_to_bytes(
            public,
            Label::WorkspaceBackupKey,
            &slot_context(repository, person),
            self.expose(),
        )
        .map_err(|error| Error::Format(format!("the key cannot be sealed: {error}")))?;
        Ok(KeySlot {
            person: person.to_owned(),
            sealed: hex::encode(sealed),
        })
    }

    /// The key `slot` holds, opened with its owner's secret-sync key.
    ///
    /// # Errors
    /// [`Error::WrongKey`] when it does not open with `secret`.
    pub fn open_slot(repository: &str, slot: &KeySlot, secret: &SecretKey) -> Result<Self> {
        let sealed = hex::decode(&slot.sealed).map_err(|_| Error::WrongKey)?;
        let opened = tilo_seal::hpke::open_bytes(
            secret,
            Label::WorkspaceBackupKey,
            &slot_context(repository, &slot.person),
            &sealed,
        )
        .map_err(|_| Error::WrongKey)?;
        SymmetricKey::from_slice(&opened)
            .map(Self)
            .map_err(|_| Error::WrongKey)
    }
}

/// What a key slot is bound to: the backup and the owner, so a slot copied into another backup
/// or under another owner opens for nobody.
fn slot_context(repository: &str, person: &str) -> Vec<u8> {
    [repository.as_bytes(), b"\0", person.as_bytes()].concat()
}
