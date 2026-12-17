//! Why a host refused or failed a workspace-join request, and the small
//! readings of an invitation and a clock that every join answer shares.

use std::fmt;

use tilo_user_identity::{DeviceCert, RevocationList};
use web_time::SystemTime;

use crate::{WorkspaceId, decode_and_verify_invitation};

/// Why the host refused or failed a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinError {
    message: String,
    /// What a workspace join answer carries as its code: 403 for a
    /// refusal, [`crate::JOIN_PROOF_LAPSED`] for a proof this host
    /// never admitted and no longer can.
    code: u16,
}

impl JoinError {
    /// A refusal.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: 403,
        }
    }

    /// A refusal carrying `code`, as another answered it ([`Self::code`]).
    pub fn coded(message: impl Into<String>, code: u16) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }

    /// A Complete whose proof this host never admitted and no longer can:
    /// it holds neither the challenge it answers nor a completion of its
    /// request.
    pub fn lapsed(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: crate::JOIN_PROOF_LAPSED,
        }
    }

    /// A Complete this host admitted before, whose device takes the workspace's
    /// current state through the membership exchange instead
    /// ([`crate::JOIN_COMPLETED_REFRESH`]).
    pub fn refresh() -> Self {
        Self {
            message:
                "join request ID already completed; refresh membership for the current workspace"
                    .into(),
            code: crate::JOIN_COMPLETED_REFRESH,
        }
    }

    /// This computer failing to take the workspace in — its link failed, the host was not
    /// reached, or the exchange did not complete — which the workspace never refused.
    pub fn device(message: impl Into<String>) -> Self {
        Self::coded(message, crate::JOIN_DEVICE_FAILED)
    }

    /// Whether this computer failed to take the workspace in, rather than the workspace or the
    /// invitation refusing.
    #[must_use]
    pub const fn is_device(&self) -> bool {
        self.code == crate::JOIN_DEVICE_FAILED
    }

    /// The code a workspace join answer carries for this refusal.
    #[must_use]
    pub const fn code(&self) -> u16 {
        self.code
    }
}

impl fmt::Display for JoinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message.fmt(formatter)
    }
}

impl std::error::Error for JoinError {}

impl From<JoinError> for tilo_actions::ActionFailure {
    /// A join that gave no workspace, as the action that asked for it fails: its words, and the
    /// join's own code, which [`join_code`] reads back. A failure of this computer's may be tried
    /// again; a refusal stands.
    fn from(error: JoinError) -> Self {
        Self {
            code: error.code.to_string(),
            retryable: error.is_device(),
            message: error.message,
            details: None,
        }
    }
}

/// The code a join answered `failure` with ([`JoinError::code`]), when a join answered it: what a
/// caller branches on, never the words.
#[must_use]
pub fn join_code(failure: &tilo_actions::ActionFailure) -> Option<u16> {
    failure.code.parse().ok()
}

impl From<&str> for JoinError {
    fn from(message: &str) -> Self {
        // A literal is a refusal someone wrote on purpose, where an untyped String is not.
        Self::new(message)
    }
}

impl From<String> for JoinError {
    fn from(message: String) -> Self {
        // Untyped words say nothing about who failed: they are this computer's, never a
        // refusal the workspace made, which is always named as one.
        Self::device(message)
    }
}

/// Whether a device joining under this certificate names its person as it
/// comes in, or goes by a name of its own.
///
/// A device of the person's own says what they are called here
/// (`PeerGovernanceMut::name_person`). A key made to act for them —
/// an agent's grant, a server key a backend holds, a key minted for one
/// workspace — names itself: its label is the key's ("Jane Doe's agent"),
/// and a key never names the person it acts for.
pub fn names_its_person(cert: &DeviceCert) -> bool {
    cert.capabilities.agent.is_none() && !cert.capabilities.stand_in
}

/// `now`, in nanoseconds since the Unix epoch, as a clock reading.
#[must_use]
pub fn system_time(now_ns: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH
        .checked_add(web_time::Duration::from_nanos(now_ns))
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// The workspace an invitation names, read without trusting it: the workspace it
/// names is then verified against what that workspace issued.
///
/// # Errors
///
/// The invitation is not one this build reads, or its signature does not
/// verify.
pub fn invitation_workspace(
    signed_invitation: &[u8],
    now_ns: u64,
) -> Result<WorkspaceId, JoinError> {
    let join =
        decode_and_verify_invitation(signed_invitation, None, &RevocationList::new(), now_ns)?;
    Ok(join.grant().workspace_id)
}
