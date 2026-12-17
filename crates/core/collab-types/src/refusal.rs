//! One device's verdict on one write of another's: the classes its person is shown, and the
//! signed fact the refusing device keeps and hands the write's author.

use serde::{Deserialize, Serialize};

/// Why a device refused one of another device's writes: the classes the
/// person is shown, as the store and the workspace decide them.
///
/// Closed, so a refusing device of a later build never makes an older one
/// show a class it does not know as something it is not: the reason travels
/// as this enum and the device's own words travel beside it
/// ([`WriteRefusal::detail`]), shown only where they are the person's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RefusalReason {
    /// The person revoked the writing device, so nothing it writes is kept.
    Revoked,
    /// The writing device's certificate has run out.
    Expired,
    /// The receiving device holds no certificate for the writer: it was
    /// never enrolled, or the enrolment did not reach this device.
    NotCertified,
    /// The writer may not change this: the workspace's governance and the
    /// writer's role withhold it.
    Forbidden,
    /// The write is not the shape the store admits.
    Malformed,
    /// A write it depends on has not arrived; the same write is admitted
    /// once it has.
    MissingDependency,
    /// Another write already holds its place.
    Conflict,
    /// The receiving device is over what it keeps of the writer's.
    Full,
    /// The receiving device said something else it has no class for.
    Other,
    /// The write holds a change to the workspace's members that its writer did not sign as it
    /// wrote it: written by an older version of Tilo, or changed on the way.
    Unsigned,
    /// A step through history takes back, or brings back again, another member's step, which
    /// only they or someone who moderates the record may.
    NotYourStep,
}

impl RefusalReason {
    /// Whether a write refused for this reason is refused for good: no later
    /// attempt of the same write is admitted, so its author is told once
    /// rather than left waiting.
    #[must_use]
    pub const fn permanent(self) -> bool {
        match self {
            Self::Revoked
            | Self::Expired
            | Self::Forbidden
            | Self::Malformed
            | Self::Unsigned
            | Self::NotYourStep => true,
            // A write may reach a device before the roster certifying its author.
            // The receiver decides it again once it has that roster.
            Self::NotCertified
            | Self::MissingDependency
            | Self::Conflict
            | Self::Full
            | Self::Other => false,
        }
    }

    /// How a person reads this reason, as the write's author is told it.
    #[must_use]
    pub const fn describe(self) -> &'static str {
        match self {
            Self::Revoked => "the person revoked the device",
            Self::Expired => "the device's certificate expired",
            Self::NotCertified => {
                "the receiving device hasn’t verified the writer’s certificate yet"
            }
            Self::Forbidden => "no permission",
            Self::Malformed => "the write is malformed",
            Self::MissingDependency => "it waits for earlier writes",
            Self::Conflict => "another write holds its place",
            Self::Full => "the device is full",
            Self::Other => "refused",
            Self::Unsigned => "it holds member changes its writer did not sign",
            Self::NotYourStep => "another member's step",
        }
    }
}

/// One device's verdict on one write of another's: a signed fact the
/// refusing device keeps in its own synced state (beside the revocations of a
/// personal store, in its own slice of a workspace document), so it reaches
/// the write's author live and on catch-up, survives restarts, and can be
/// shown with the history.
///
/// Signed by the refusing device's own key over
/// [`Self::signed_bytes`]; a receiver keeps it only when that signature
/// verifies against a certificate it already holds. Never a global verdict:
/// a refusal is one device's, and another may hold the write.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteRefusal {
    /// The store or workspace key the refused write was routed in.
    pub workspace: String,
    /// The app of the refused write's record, empty for a workspace change.
    pub app: String,
    /// The record, empty for a workspace change.
    pub record: String,
    /// The device that wrote the refused write.
    pub author: [u8; 32],
    /// The sequence number the refused write carried, `0` where it has none.
    pub seq: u64,
    /// The refused write's operation id, as the receiving device decided it.
    pub operation: String,
    /// The automerge changes the refused write carried, as their hashes: what
    /// the author's history joins it to. Empty when the write carried none.
    pub changes: Vec<[u8; 32]>,
    pub reason: RefusalReason,
    /// What the refusing device said in its own words, for the person's own
    /// devices; never shown for another person's.
    pub detail: String,
    /// The refusing device's key, whose signature this fact carries.
    pub by: [u8; 32],
    /// When it refused, in nanoseconds since the Unix epoch.
    pub at_ns: u64,
    /// The refusing device's signature over [`Self::signed_bytes`].
    pub signature: Vec<u8>,
}

impl WriteRefusal {
    /// The bytes `by`'s signature covers: the fact without its signature.
    ///
    /// # Errors
    /// The fact does not encode.
    pub fn signed_bytes(&self) -> Result<Vec<u8>, String> {
        let mut unsigned = self.clone();
        unsigned.signature = Vec::new();
        postcard::to_allocvec(&unsigned).map_err(|error| error.to_string())
    }

    /// Sign this fact with the refusing device's `signer`, which answers at
    /// once ([`crate::signer::sign_now`]), as the device that made the
    /// verdict does.
    ///
    /// # Errors
    /// The fact does not encode, or the signer did not sign.
    pub fn sign(&mut self, signer: &dyn crate::signer::DeviceSigner) -> Result<(), String> {
        self.by = signer.device_public_key();
        let signature = crate::signer::sign_now(signer, self.signed_bytes()?)
            .map_err(|error| error.to_string())?;
        self.signature = signature.to_vec();
        Ok(())
    }

    /// Whether this fact carries `device`'s signature over exactly its
    /// contents.
    #[must_use]
    pub fn signed_by(&self, device: &[u8; 32]) -> bool {
        use ed25519_dalek::Verifier as _;
        if &self.by != device {
            return false;
        }
        let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(device) else {
            return false;
        };
        let Ok(bytes): Result<[u8; 64], _> = self.signature.as_slice().try_into() else {
            return false;
        };
        let signature = ed25519_dalek::Signature::from_bytes(&bytes);
        let Ok(signed) = self.signed_bytes() else {
            return false;
        };
        key.verify(&signed, &signature).is_ok()
    }
}
