//! `OpenMLS` provider wiring + per-member key material.
//!
//! One ciphersuite — `MLS_128_MLKEM768X25519_AES256GCM_SHA384_Ed25519`
//! (`draft-ietf-mls-pq-ciphersuites`, code point `0x004E`) — with no
//! negotiation. Its KEM is X-Wing (X25519 + ML-KEM-768), so every path
//! secret, Welcome and epoch key a member receives stays confidential
//! unless both X25519 and ML-KEM-768 fall: workspace content recorded today
//! does not open to a future quantum computer. AES-256-GCM and SHA-384 keep
//! the symmetric half at 256-bit strength. The MLS leaf signature stays
//! Ed25519 so a member's MLS credential is its device key; who may commit
//! is decided by the signed governance frames that carry every commit
//! (`peer`), not by the MLS signature alone. No negotiation removes a class
//! of downgrade attack.
//!
//! `openmls::group::MlsGroup` is parameterised over an `OpenMlsProvider`
//! (storage + crypto). Each `KeyGroup` owns its own provider
//! ([`crate::welcome::Provider`]: openmls's Rust crypto and memory storage)
//! so groups are isolated — leaking
//! storage between groups would be a bug. Signature keypairs live in the
//! provider's storage, looked up by public-key bytes when openmls signs
//! a commit; [`MemberKey`] owns the provider and ensures every stored
//! signer is registered by construction.

use openmls::prelude::*;
use openmls_basic_credential::SignatureKeyPair;
use openmls_traits::OpenMlsProvider;

use crate::errors::{Error, Result};

/// The single ciphersuite this crate supports, as a constant so callers
/// can refer to it without pulling `openmls::prelude` into scope.
pub const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_128_MLKEM768X25519_AES256GCM_SHA384_Ed25519;

/// What every leaf says it supports: [`CIPHERSUITE`] alone. Named rather than
/// left to openmls's default list, which carries the hybrid suites only under
/// openmls's own `draft-ietf-mls-pq-ciphersuites` feature, and a leaf that
/// does not list the group's suite is refused.
pub(crate) fn capabilities() -> Capabilities {
    Capabilities::new(None, Some(&[CIPHERSUITE]), None, None, None)
}

/// All key material + storage for one member of one workspace: display
/// name (for the MLS `BasicCredential`), the Ed25519 signature keypair
/// openmls uses for signing, and the provider holding storage for both
/// the keypair and any `MlsGroup` this member joins.
///
/// Bundled because in MLS the signer's private key, a minted
/// `KeyPackage`'s HPKE private state, and the group's epoch state must
/// all live in the same provider — one struct prevents mixing providers,
/// a bug class that only surfaces at decryption as "key not found".
///
/// `!Clone` because the provider holds secret material; mint a fresh
/// `MemberKey` instead of duplicating it.
pub struct MemberKey {
    /// Display name embedded in the MLS `BasicCredential`. Not secret —
    /// carried in the on-wire Welcome and `KeyPackage`.
    pub(crate) name: Vec<u8>,
    /// The Ed25519 keypair: public half committed in the credential, secret
    /// half stored under the same key in `provider.storage()`.
    pub(crate) signer: SignatureKeyPair,
    /// Storage + crypto backend, owning all secret state derived from this
    /// member's participation in any group built from this `MemberKey`.
    pub(crate) provider: crate::welcome::Provider,
}

impl MemberKey {
    /// Mint fresh key material for a member with the given display name.
    /// The name is opaque to MLS (rendered verbatim in Welcome/KeyPackage);
    /// accepts `AsRef<[u8]>` since non-textual identifiers are also valid.
    ///
    /// # Errors
    ///
    /// Returns [`Error::OpenMls`] if generating the Ed25519 signature
    /// keypair fails, or [`Error::Storage`] if persisting its secret half
    /// into the provider's storage fails.
    pub fn generate(name: impl AsRef<[u8]>) -> Result<Self> {
        let provider = crate::welcome::Provider::default();
        let signer = SignatureKeyPair::new(SignatureScheme::ED25519).map_err(Error::openmls)?;
        // Persist the signer's secret half in the provider's storage —
        // without this, `KeyPackage::builder().build(...)` can't mint a key
        // package referencing this public key.
        signer.store(provider.storage()).map_err(Error::storage)?;
        Ok(Self {
            name: name.as_ref().to_vec(),
            signer,
            provider,
        })
    }

    /// Fresh key material for one device's membership of one workspace. The
    /// credential names the device's certified Ed25519 key, so every
    /// key holder can map each leaf back to the device it admits; the MLS signer is a
    /// separate key minted here and never leaves the device's member state.
    ///
    /// # Errors
    ///
    /// As [`Self::generate`].
    pub fn for_device(device: &collab_types::Ed25519PublicKey) -> Result<Self> {
        Self::generate(device.as_bytes())
    }

    /// The display name embedded in this member's credential.
    pub fn name(&self) -> &[u8] {
        &self.name
    }

    /// The 32-byte Ed25519 public key half of this member's signer, useful
    /// for tying an MLS member back to a `collab-types` `Identity` (the
    /// broker maps identity pubkey → member-of-workspace state).
    pub fn signature_public_key(&self) -> &[u8] {
        self.signer.public()
    }

    /// Construct the `CredentialWithKey` openmls APIs accept. Crate-internal.
    pub(crate) fn credential_with_key(&self) -> CredentialWithKey {
        let credential = BasicCredential::new(self.name.clone());
        CredentialWithKey {
            credential: credential.into(),
            signature_key: self.signer.public().into(),
        }
    }

    /// Mint a fresh `KeyPackage` for this member — ships out-of-band to a
    /// workspace owner for [`KeyGroup::add_member`](crate::KeyGroup::add_member).
    /// Binds the ciphersuite/protocol version, the member's signature public
    /// key, and a fresh HPKE keypair (private half in this `MemberKey`'s
    /// provider).
    ///
    /// Each call mints a **fresh** HPKE keypair — calling this twice lets
    /// the member join two different groups, but reusing one key package
    /// twice violates MLS (last-resort key packages aren't enabled here).
    /// Returns the openmls type directly since callers ship it straight to
    /// a Welcome issuer.
    ///
    /// # Errors
    ///
    /// Returns [`Error::OpenMls`] if building the key package fails.
    pub fn fresh_key_package(&self) -> Result<KeyPackage> {
        let bundle = KeyPackage::builder()
            .leaf_node_capabilities(capabilities())
            .build(
                CIPHERSUITE,
                &self.provider,
                &self.signer,
                self.credential_with_key(),
            )
            .map_err(Error::openmls)?;
        Ok(bundle.key_package().clone())
    }
}

impl std::fmt::Debug for MemberKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the signing key, HPKE storage, or provider internals —
        // the name + signer's public half are enough to disambiguate in logs.
        // `.get()` (rather than indexing) covers the case where a future
        // ciphersuite change shrinks the public key below 4 bytes.
        let pk = self.signer.public();
        let mut prefix = hex::encode(pk.get(..4).unwrap_or(pk));
        prefix.push_str("..");
        f.debug_struct("MemberKey")
            .field("name", &String::from_utf8_lossy(&self.name))
            .field("signature_public_key", &prefix)
            // `signer` (secret material) and `provider` (storage/crypto
            // internals) are deliberately never shown — see above.
            .finish_non_exhaustive()
    }
}
