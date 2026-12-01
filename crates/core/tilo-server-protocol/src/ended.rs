//! What ends a device's copy of a workspace, signed by whoever may end it.
//!
//! A device lets a copy of a workspace go only on evidence signed by the one with the authority
//! to end it, never on a host's word: a host that is misconfigured, compromised or confused must
//! not make a device drop what its person kept. Two things end a copy:
//!
//! - its owner deleted the workspace: a [`WorkspaceDeletion`] signed by a device of the owner's,
//!   which the copy checks against the owner its own governance names;
//! - its person was removed from it: the workspace's own signed membership operation that removed
//!   them, which the copy judges against the membership it holds.
//!
//! A host carries both. A link it ends because the workspace was deleted ends with the deletion
//! ([`crate::refusal::Refusal::Deleted`]); a device whose person it no longer admits at all is
//! refused before it names a workspace ([`crate::auth::HelloRefusal::NotAdmitted`]), and the
//! refusal is followed by one more frame, [`Endings`]: what ended each workspace that person was
//! in. A device built before reads the refusal and closes, as it did.

use ed25519_dalek::{Signer as _, Verifier as _};
use serde::{Deserialize, Serialize};
use tilo_user_identity::{DeviceCert, RevocationList};

use crate::WorkspaceId;

/// What a deletion signs over, before anything else, and no other signed record of Tilo's: a
/// device that signs bytes for another purpose signs no deletion.
const DELETION_TAG: &[u8] = b"tilo.workspace.deletion/1\0";

/// How far ahead of this device's clock a deletion may say it was made: two clocks disagree by
/// this much, and no more.
const CLOCK_SKEW_NS: u64 = 5 * 60 * 1_000_000_000;

/// The owner of `workspace` deleting it, signed by one of their devices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDeletion {
    /// The workspace deleted.
    pub workspace: WorkspaceId,
    /// When it was deleted, in nanoseconds since the Unix epoch.
    pub deleted_at_ns: u64,
    /// The device that deleted it: its certificate names the owner's root.
    pub signer: DeviceCert,
    /// The signer device's signature over [`Self::signing_bytes`].
    #[serde(with = "serde_bytes")]
    pub signature: [u8; 64],
}

/// The deletion a host asks the device a person said yes on to sign, as the change it names
/// ([`tilo_actions::remote::SignFacts::change`]): a delete that waited for its person goes on
/// with the deletion that device signed, which the workspace's members act on. A host signs one
/// itself only when that device is its own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeletionAsked {
    /// The workspace deleted.
    pub delete_workspace: WorkspaceId,
}

impl DeletionAsked {
    /// The deletion `change` asks for, where it asks for one.
    #[must_use]
    pub fn of(change: &serde_json::Value) -> Option<Self> {
        serde_json::from_value(change.clone()).ok()
    }

    /// This ask as the change it names.
    #[must_use]
    pub fn change(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// The fields a deletion signs over, in the order they are signed.
#[derive(Serialize)]
struct Signed<'a> {
    workspace: WorkspaceId,
    deleted_at_ns: u64,
    signer: &'a DeviceCert,
}

/// Why a deletion does not end a copy.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DeletionError {
    /// It names another workspace.
    #[error("the deletion names another workspace")]
    OtherWorkspace,
    /// Its signer is no device of the workspace's owner.
    #[error("the deletion is not signed by a device of the workspace's owner")]
    NotTheOwner,
    /// Its signer is a key the owner certified for less than a device of theirs: an agent's
    /// grant, a key for their programs, or one confined to some of what they hold. Only a device
    /// of the owner's own ends a workspace for its members.
    #[error("the deletion is not signed by a device of the workspace's owner's own")]
    NotADevice,
    /// Its signer's device was revoked: whenever the deletion says it was made, a device that
    /// was stolen or lost signs whatever time it likes.
    #[error("the deletion's signer device was revoked")]
    Revoked,
    /// Its signer's certificate does not verify, or was not valid when it says it deleted.
    #[error("the deletion's signer is not certified: {0}")]
    Certificate(String),
    /// It says it was made later than this device's clock allows.
    #[error("the deletion says it was made in the future")]
    Future,
    /// Its signature is not its signer's.
    #[error("the deletion's signature does not verify")]
    Signature,
}

impl WorkspaceDeletion {
    /// The bytes a deletion of `workspace` at `deleted_at_ns` by `signer` signs.
    ///
    /// # Errors
    ///
    /// The certificate does not encode.
    pub fn signing_bytes(
        workspace: WorkspaceId,
        deleted_at_ns: u64,
        signer: &DeviceCert,
    ) -> Result<Vec<u8>, postcard::Error> {
        let mut bytes = DELETION_TAG.to_vec();
        bytes.extend(postcard::to_allocvec(&Signed {
            workspace,
            deleted_at_ns,
            signer,
        })?);
        Ok(bytes)
    }

    /// `workspace` deleted at `deleted_at_ns` by `signer`, the device whose key is `key`.
    ///
    /// # Errors
    ///
    /// The certificate does not encode.
    pub fn signed(
        workspace: WorkspaceId,
        deleted_at_ns: u64,
        signer: DeviceCert,
        key: &ed25519_dalek::SigningKey,
    ) -> Result<Self, postcard::Error> {
        let signature = key
            .sign(&Self::signing_bytes(workspace, deleted_at_ns, &signer)?)
            .to_bytes();
        Ok(Self {
            workspace,
            deleted_at_ns,
            signer,
            signature,
        })
    }

    /// This deletion as a delete asks with it: its canonical encoding, as hex.
    ///
    /// # Errors
    ///
    /// The certificate does not encode.
    pub fn to_hex(&self) -> Result<String, postcard::Error> {
        postcard::to_allocvec(self).map(hex::encode)
    }

    /// A deletion as [`Self::to_hex`] wrote it; `None` for text that is none.
    #[must_use]
    pub fn from_hex(text: &str) -> Option<Self> {
        postcard::from_bytes(&hex::decode(text).ok()?).ok()
    }

    /// Whether this deletion ends `workspace`, whose owner's root is `owner`, as a device holding
    /// a copy of it judges at `now_ns` with the revocations it holds: it names the workspace, its
    /// signer is a device of the owner's own that may delete their workspaces, certified when it
    /// deleted and never revoked, and the signature is that device's.
    ///
    /// # Errors
    ///
    /// Why it does not.
    pub fn verify(
        &self,
        workspace: WorkspaceId,
        owner: &[u8; 32],
        revocations: &RevocationList,
        now_ns: u64,
    ) -> Result<(), DeletionError> {
        if self.workspace != workspace {
            return Err(DeletionError::OtherWorkspace);
        }
        if self.signer.user_public_key != *owner {
            return Err(DeletionError::NotTheOwner);
        }
        if !self.signer.signs_endings() || !self.signer.capabilities.can_own_workspaces {
            return Err(DeletionError::NotADevice);
        }
        // Refused at any time, not as of when it says it deleted: that time is the signer's word.
        if revocations.refuses(&self.signer) {
            return Err(DeletionError::Revoked);
        }
        if self.deleted_at_ns > now_ns.saturating_add(CLOCK_SKEW_NS) {
            return Err(DeletionError::Future);
        }
        tilo_user_identity::verify_device_cert_at(&self.signer, self.deleted_at_ns)
            .map_err(|error| DeletionError::Certificate(error.to_string()))?;
        let bytes = Self::signing_bytes(self.workspace, self.deleted_at_ns, &self.signer)
            .map_err(|_| DeletionError::Signature)?;
        ed25519_dalek::VerifyingKey::from_bytes(&self.signer.device_public_key)
            .map_err(|_| DeletionError::Signature)?
            .verify(
                &bytes,
                &ed25519_dalek::Signature::from_bytes(&self.signature),
            )
            .map_err(|_| DeletionError::Signature)
    }
}

/// What ended one workspace a refused device's person was in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ended {
    /// Its owner deleted it.
    Deleted(Box<WorkspaceDeletion>),
    /// Its membership removed the person: the workspace's signed membership operation that did,
    /// as its document stores it.
    Removed {
        workspace: WorkspaceId,
        #[serde(with = "serde_bytes")]
        operation: Vec<u8>,
    },
}

impl Ended {
    /// The workspace it ended.
    #[must_use]
    pub const fn workspace(&self) -> WorkspaceId {
        match self {
            Self::Deleted(deletion) => deletion.workspace,
            Self::Removed { workspace, .. } => *workspace,
        }
    }
}

/// The frame a host sends after refusing a device whose person it admits nowhere: what ended each
/// workspace of its that person was in, for the device to check and act on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endings {
    pub ended: Vec<Ended>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(root: &ed25519_dalek::SigningKey) -> (ed25519_dalek::SigningKey, DeviceCert) {
        certified(root, tilo_user_identity::DeviceCapabilities::member())
    }

    fn certified(
        root: &ed25519_dalek::SigningKey,
        capabilities: tilo_user_identity::DeviceCapabilities,
    ) -> (ed25519_dalek::SigningKey, DeviceCert) {
        let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let mut cert = DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key.verifying_key().to_bytes(),
            device_label: "phone".into(),
            capabilities,
            issued_at_ns: 1,
            expires_at_ns: Some(3_600_000_000_000),
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut cert, root).unwrap();
        (key, cert)
    }

    /// The owner's root, a device of theirs and its key, a stranger's root, two workspaces and
    /// the time it is.
    struct Setting {
        owners_root: [u8; 32],
        key: ed25519_dalek::SigningKey,
        cert: DeviceCert,
        stranger: ed25519_dalek::SigningKey,
        workspace: WorkspaceId,
        other: WorkspaceId,
        now: u64,
    }

    fn setting() -> Setting {
        let owner = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
        let (key, cert) = device(&owner);
        Setting {
            owners_root: owner.verifying_key().to_bytes(),
            key,
            cert,
            stranger: ed25519_dalek::SigningKey::from_bytes(&[2; 32]),
            workspace: WorkspaceId::parse("5eed0001-0000-4000-8000-000000000001").unwrap(),
            other: WorkspaceId::parse("5eed0001-0000-4000-8000-000000000002").unwrap(),
            now: 1_000_000_000_000,
        }
    }

    tilo_test_env::scenario! {
        fn a_deletion_ends_a_copy_only_as_its_owner_signed_it;

        phase the_owners_device_ends_it;
        {
            let Setting { owners_root, key, cert, workspace, now, .. } = setting();
            let deletion = WorkspaceDeletion::signed(workspace, now, cert, &key).unwrap();
            assert_eq!(deletion.verify(workspace, &owners_root, &RevocationList::new(), now), Ok(()));
            assert_eq!(WorkspaceDeletion::from_hex(&deletion.to_hex().unwrap()).as_ref(), Some(&deletion));
            let deletion = Ended::Deleted(Box::new(deletion));
            let carried: Ended =
                postcard::from_bytes(&postcard::to_allocvec(&deletion).unwrap()).unwrap();
            assert_eq!(carried, deletion);
        }

        phase nobody_else_does;
        {
            let Setting { owners_root, key, cert, stranger, workspace, other, now } = setting();
            let (strange_key, strange_cert) = device(&stranger);
            let foreign =
                WorkspaceDeletion::signed(workspace, now, strange_cert, &strange_key).unwrap();
            assert_eq!(
                foreign.verify(workspace, &owners_root, &RevocationList::new(), now),
                Err(DeletionError::NotTheOwner),
                "a device of another person deletes nothing of the owner's"
            );
            let elsewhere = WorkspaceDeletion::signed(other, now, cert.clone(), &key).unwrap();
            assert_eq!(
                elsewhere.verify(workspace, &owners_root, &RevocationList::new(), now),
                Err(DeletionError::OtherWorkspace)
            );
            let mut forged = WorkspaceDeletion::signed(workspace, now, cert.clone(), &key).unwrap();
            forged.deleted_at_ns += 1;
            assert_eq!(
                forged.verify(workspace, &owners_root, &RevocationList::new(), now),
                Err(DeletionError::Signature),
                "a deletion changed after it was signed is not its signer's"
            );
            let ahead = WorkspaceDeletion::signed(
                workspace,
                now + CLOCK_SKEW_NS + 1,
                cert,
                &key,
            )
            .unwrap();
            assert_eq!(
                ahead.verify(workspace, &owners_root, &RevocationList::new(), now),
                Err(DeletionError::Future)
            );
        }

        phase nor_a_key_the_owner_certified_for_less_than_a_device;
        {
            use tilo_user_identity::{AgentScope, DeviceCapabilities};
            let Setting { owners_root, workspace, now, .. } = setting();
            let owner = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
            for (capabilities, what) in [
                (DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces), "an agent's grant"),
                (
                    DeviceCapabilities::agent_grant(AgentScope::Workspace(*workspace.as_uuid().as_bytes())),
                    "an agent's grant for that one workspace",
                ),
                (DeviceCapabilities::server_key_grant(), "a key the owner made for their programs"),
                (
                    DeviceCapabilities { stand_in: true, ..DeviceCapabilities::nothing() },
                    "a stand-in",
                ),
                (
                    DeviceCapabilities {
                        workspace: Some(*workspace.as_uuid().as_bytes()),
                        ..DeviceCapabilities::nothing()
                    },
                    "a device confined to that workspace",
                ),
                (DeviceCapabilities::nothing(), "a device that may not delete workspaces"),
            ] {
                let (key, cert) = certified(&owner, capabilities);
                let deletion = WorkspaceDeletion::signed(workspace, now, cert, &key).unwrap();
                assert_eq!(
                    deletion.verify(workspace, &owners_root, &RevocationList::new(), now),
                    Err(DeletionError::NotADevice),
                    "{what} ends nothing of the owner's"
                );
            }
        }

        phase nor_a_device_its_owner_revoked;
        {
            let Setting { owners_root, key, cert, workspace, now, .. } = setting();
            let owner = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
            let mut revocation = tilo_user_identity::RevocationEntry {
                user_public_key: owners_root,
                revoked_device_public_key: cert.device_public_key,
                revoked_at_ns: now,
                reason: tilo_user_identity::RevocationReason::Stolen,
                signature: [0; 64],
            };
            tilo_user_identity::sign_revocation_entry(&mut revocation, &owner).unwrap();
            let mut revocations = RevocationList::new();
            revocations.insert(revocation).unwrap();
            let backdated = WorkspaceDeletion::signed(workspace, now / 2, cert, &key)
                .unwrap();
            assert_eq!(
                backdated.verify(workspace, &owners_root, &revocations, now),
                Err(DeletionError::Revoked),
                "a stolen device dates what it signs as it likes"
            );
        }

        phase a_signature_is_a_deletion_only_under_its_tag;
        {
            let Setting { owners_root, key, cert, workspace, now, .. } = setting();
            assert_eq!(DELETION_TAG, b"tilo.workspace.deletion/1\0");
            let bytes = WorkspaceDeletion::signing_bytes(workspace, now, &cert).unwrap();
            assert!(bytes.starts_with(DELETION_TAG));
            let fields = &bytes[DELETION_TAG.len()..];
            let mut elsewhere = b"tilo.workspace.membership/1".to_vec();
            elsewhere.extend_from_slice(fields);
            for (signed, what) in [
                (fields.to_vec(), "the same fields without the tag"),
                (elsewhere, "the same fields under another record's tag"),
            ] {
                let mut deletion = WorkspaceDeletion::signed(workspace, now, cert.clone(), &key)
                    .unwrap();
                deletion.signature = key.sign(&signed).to_bytes();
                assert_eq!(
                    deletion.verify(workspace, &owners_root, &RevocationList::new(), now),
                    Err(DeletionError::Signature),
                    "a signature over {what} is no deletion"
                );
            }
        }
    }
}
