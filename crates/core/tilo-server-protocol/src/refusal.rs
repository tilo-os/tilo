//! Why a host turned something away, typed.
//!
//! Every refusal a host sends — a write it does not keep, a device it does not
//! admit, an action it does not route — carries one [`Refusal`]. A device
//! decides what to do by its variant: wait for the workspace to be ready, ask
//! the person, or give up.
//! A person reads [`Refusal::plain`]; a log reads its [`Display`](std::fmt::Display).

use serde::{Deserialize, Serialize};
use std::borrow::Cow;

use tilo_user_identity::RevocationEntry;

/// Why a host turned a change, a subscription or an action away.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    /// The host had not taken the workspace up for this link yet: the link
    /// had not named it, the workspace was not open here, or its admission was
    /// not installed. The same thing goes through once the host serves it.
    NotReady,
    /// The person's own workspaces keep as much as the host keeps for them:
    /// the change was not kept.
    Full,
    /// A grant the person does not hold, which a workspace owner can give.
    NotGranted(String),
    /// The workspace's rules or its app's surface do not allow it.
    NotAllowed(String),
    /// The person is no longer a member, or this device no longer counts as
    /// one.
    NotAMember(String),
    /// The host keeps nothing of the device's person: its state was reset,
    /// or it pruned them. The person joins again through the host's entry.
    NotAdmitted,
    /// The workspace's owner deleted it: a device forgets it rather than
    /// tries again.
    WorkspaceDeleted,
    /// The device an action was addressed to is not connected to the
    /// workspace.
    Offline,
    /// The request is malformed: what is wrong with it.
    Invalid(String),
    /// The operation's id was already used for different content.
    Conflict,
    /// Anything else: the host's own words, for the log.
    Other(String),
    /// The root of the person whose workspace this is retired the dialling
    /// device's key: the root-signed entry that says so. A device it is sent to
    /// keeps the entry as an announced revocation, which its root signed, so it
    /// refuses its own key everywhere it is due rather than only at the link
    /// that said it. A key lost, stolen or compromised is not told this: the
    /// entry names why, and the reason is the person's. A refusal's variant
    /// index is its wire form: new variants go after the last.
    Revoked(Box<RevocationEntry>),
    /// The dialling device signed its own row onto the workspace's member
    /// list on a link that carried only that: the row is in, and the device
    /// dials again as the member device it now is.
    Listed,
    /// The person's root revoked the dialling device's key, for a reason that
    /// is the person's ([`Self::Revoked`] carries the entry of a retired one):
    /// the device is told it was removed, and no more. Its own key is the one
    /// revoked, so this says nothing it cannot know of itself.
    DeviceRevoked,
    /// The workspace's owner deleted it, as the deletion one of their devices signed says: a
    /// device holding a copy checks the signature against the owner its copy names and lets the
    /// copy go once it verifies ([`crate::ended`]). [`Self::WorkspaceDeleted`] says the same
    /// with nothing to check, and a device keeps its copy on it.
    Deleted(Box<crate::ended::WorkspaceDeletion>),
    /// A step through history takes back, or brings back again, a step someone else made, and its
    /// author may not moderate the record: a member takes back only their own steps there. The
    /// person reads it in their own language, from the class alone.
    NotYourStep,
}

/// A person's own workspace keeps as much as the host keeps for them, so the
/// change was not kept: make room, then send it again.
pub const PLAIN_FULL: &str = "Your workspace is full, so this change wasn't kept. Remove something to make room, then try again.";
/// The workspace's grants or its app's surface do not allow the change.
pub const PLAIN_NOT_ALLOWED: &str = "This workspace doesn't allow that.";
/// The same, where the reason is a grant the person does not hold: a
/// workspace owner can give it.
pub const PLAIN_NOT_GRANTED: &str =
    "This workspace doesn't allow that. Ask a workspace owner for access.";
/// The person is no longer a member, or this device no longer counts as one.
pub const PLAIN_NOT_A_MEMBER: &str = "You're no longer a member of this workspace.";
/// The workspace is gone.
pub const PLAIN_DELETED: &str = "This workspace was deleted.";
/// The person's root removed this device from their devices.
pub const PLAIN_DEVICE_REVOKED: &str = "This device was removed from your devices.";
/// Anything else.
pub const PLAIN_REFUSED: &str = "The workspace didn't accept this change.";

impl Refusal {
    /// Whether the same thing goes through once the workspace is ready on
    /// the host ([`Self::NotReady`]): nothing is wrong with it.
    #[must_use]
    pub const fn passes_once_ready(&self) -> bool {
        matches!(self, Self::NotReady)
    }

    /// The refusal's stable machine-readable code, as a CLI, MCP or SDK
    /// caller matches on it.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotReady => "not_ready",
            Self::Full => "storage_full",
            Self::NotGranted(_) => "not_granted",
            Self::NotAllowed(_) => "not_allowed",
            Self::NotAMember(_) | Self::Revoked(_) => "not_a_member",
            Self::DeviceRevoked => "device_revoked",
            Self::NotAdmitted => "not_admitted",
            Self::WorkspaceDeleted | Self::Deleted(_) => "workspace_deleted",
            Self::Offline => "offline",
            Self::Invalid(_) => "invalid_request",
            Self::Conflict => "conflict",
            Self::Other(_) => "refused",
            Self::Listed => "listed",
            Self::NotYourStep => "not_your_step",
        }
    }

    /// What a person is told.
    #[must_use]
    pub fn plain(&self) -> Cow<'static, str> {
        match self {
            Self::Full => PLAIN_FULL.into(),
            Self::NotGranted(_) | Self::NotYourStep => PLAIN_NOT_GRANTED.into(),
            Self::NotAllowed(_) => PLAIN_NOT_ALLOWED.into(),
            Self::NotAMember(_) | Self::Revoked(_) | Self::NotAdmitted => PLAIN_NOT_A_MEMBER.into(),
            Self::DeviceRevoked => PLAIN_DEVICE_REVOKED.into(),
            Self::WorkspaceDeleted | Self::Deleted(_) => PLAIN_DELETED.into(),
            Self::NotReady
            | Self::Offline
            | Self::Invalid(_)
            | Self::Conflict
            | Self::Other(_)
            | Self::Listed => PLAIN_REFUSED.into(),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotReady => f.write_str("the workspace is not ready on this host yet"),
            Self::Full => f.write_str("the account's storage is full"),
            Self::NotGranted(detail) => write!(f, "not granted: {detail}"),
            Self::NotAllowed(detail) => write!(f, "not allowed: {detail}"),
            Self::NotAMember(detail) => write!(f, "not a member: {detail}"),
            Self::Revoked(entry) => write!(
                f,
                "the device was retired by its person's root at {}",
                entry.revoked_at_ns
            ),
            Self::NotAdmitted => f.write_str("not a member here"),
            Self::WorkspaceDeleted => f.write_str("workspace deleted"),
            Self::Deleted(deletion) => write!(
                f,
                "workspace deleted by its owner's device {}",
                hex::encode(deletion.signer.device_public_key)
            ),
            Self::Offline => f.write_str("the device is not connected to the workspace"),
            Self::Invalid(detail) => write!(f, "invalid request: {detail}"),
            Self::Conflict => f.write_str("operation id already committed with different content"),
            Self::Other(detail) => f.write_str(detail),
            Self::Listed => f.write_str("the device is on the member list now: dial again"),
            Self::DeviceRevoked => f.write_str("the device's key was revoked by its person's root"),
            Self::NotYourStep => f.write_str("the step it moves is another member's"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn refusals_read_as_what_the_reader_should_do;

        phase only_a_host_that_was_not_ready_passes_later;
        {
            assert!(Refusal::NotReady.passes_once_ready());
            assert!(!Refusal::Conflict.passes_once_ready());
        }

        phase a_person_reads_what_to_do;
        {
            assert_eq!(Refusal::Full.plain(), PLAIN_FULL);
            assert_eq!(Refusal::NotGranted("x".into()).plain(), PLAIN_NOT_GRANTED);
            assert_eq!(Refusal::NotAllowed("x".into()).plain(), PLAIN_NOT_ALLOWED);
            assert_eq!(Refusal::NotAMember("x".into()).plain(), PLAIN_NOT_A_MEMBER);
            assert_eq!(Refusal::Other("new".into()).plain(), PLAIN_REFUSED);
            assert_eq!(
                Refusal::DeviceRevoked.plain(),
                PLAIN_DEVICE_REVOKED,
                "a removed device is told so, not that it lost a membership"
            );
        }

        phase it_travels_whole;
        {
            for refusal in [
                Refusal::NotReady,
                Refusal::NotGranted("the author is not granted Undoable".into()),
                Refusal::Other("something".into()),
                Refusal::DeviceRevoked,
            ] {
                let bytes = postcard::to_allocvec(&refusal).unwrap();
                assert_eq!(postcard::from_bytes::<Refusal>(&bytes).unwrap(), refusal);
            }
        }
    }
}
