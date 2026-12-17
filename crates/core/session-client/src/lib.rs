//! A member's client of the peer network: the workspaces it takes part in, who is here
//! in each of them, and this device's own word on them.
//!
//! A host brings the transport; the client says what a member says on it. What only one host
//! can do — a desktop's workspaces, channels, fabric and transfers — stays that host's.
//!
//! A page, an agent or a program is a device of its person through the server transport the client
//! carries itself: [`start_session`] keeps a certified link to the person's host for each of its
//! workspaces, held through a [`Link`], and [`device::Device`] is the one entry a program takes
//! it by. Each workspace's records, governance and channels travel that link
//! ([`tilo_peer_state::direct::DirectSync`]), a device's writes are kept in its own ownership
//! until the host answers them, and the live peer network's presence, previews and calls travel
//! the live session.

#![cfg_attr(
    all(target_arch = "wasm32", target_os = "unknown"),
    allow(
        clippy::arc_with_non_send_sync,
        clippy::future_not_send,
        reason = "a page runs on one thread, and what it keeps from JavaScript is never `Send` or `Sync`"
    )
)]

pub mod arrivals;
pub mod client;
mod clock;
pub mod content;
pub mod daemon_documents;
/// A device's entry into its person's workspaces: the one the CLI, agents, the API server and the
/// page all take.
pub mod device;
pub mod device_records;
pub mod engine;
pub mod entered;
pub mod followed_reading;
pub mod health;
mod held_live;
pub mod identity;
pub mod link;
pub mod membership;
pub mod membership_check;
pub mod message_policy;
pub mod narration;
pub mod network;
pub mod presence;
/// This session's presence tracks, as a member's client says on them.
pub mod saying;
pub mod session;
pub mod session_shown;
pub mod speakers;
pub mod states;
pub mod surfaces;
pub mod way_in;
pub mod workspace_keys;
pub mod workspace_view;

// Workspace admission decodes peer bytes in automerge worker processes started from this test
// binary; this serves them.
#[cfg(all(test, unix))]
tilo_automerge_isolate::test_worker!();

pub use arrivals::Arrivals;
pub use client::{Client, Presence};
/// The route a record is opened and written by: what [`Cmd`]s and [`Event`]s name.
pub use collab_types::DocumentRoute;
pub use health::{EntryHealth, PeerSnapshot, SessionHealth};
pub use link::{
    Entry, Events, Failure, FailureKind, Held, Link, LocalState, PAGE_FAILURE_CODES, PeerStatus,
    Reports, TransportPhase,
};
pub use membership_check::{PeerEntry, PeerFiles};
pub use network::{
    Answer, CallFrame, CallPicture, CallShown, Closed, Cmd, Device, Event, Kept, Outbox, PageShown,
    Receipt, RecvTimeoutError, RosterDevice, SayPresence, Saying, TellWord, Topic, Transport,
    TryRecvError, Waits, answer, topic_of,
};
pub use presence::OwnPresence;
pub use saying::saying;
#[cfg(not(target_arch = "wasm32"))]
pub use session::{Lent, MemberLinks, start_session_lent};
pub use session::{PeerConfig, start_session};
pub use states::{SyncState, WorkspaceState};
pub use tilo_live::presence::Call as InCall;
pub use tilo_live::presence::{LiveCall, LiveCaller};
/// The device daemon's documents, and what it answers a write with.
pub use tilo_peer_state::{owner::WriteRefusal, workspace_documents};
pub use tilo_server_protocol::DocumentAnswer;

/// Why an enrollment or an entry gave nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnrollFailure {
    /// The host, the invitation or the workspace refused: nothing was joined.
    Refused(String),
    /// This device could not take the workspace in: its link failed, the host could not be
    /// reached, the exchange did not complete, or an isolated Automerge worker crashed, overran
    /// its deadline or never started. Nothing says the join was refused: the workspace stays
    /// where the join made it, and the next join attempt proceeds.
    Device(String),
}
impl EnrollFailure {
    /// Whether this device failed, rather than the join being refused.
    #[must_use]
    pub fn is_device_failure(&self) -> bool {
        matches!(self, Self::Device(_))
    }

    /// What became of a join the daemon answered, read off a failure's code, never its words:
    /// joined when it answered the workspace, or when the host says this device is in already
    /// (the refresh: the invitation was redeemed for it, and the device takes the workspace's
    /// current state), else the failure's kind and its words. A failure that carries no join's
    /// code is this computer's own: its Tilo lost the join under it.
    ///
    /// # Errors
    /// The join gave no workspace.
    pub fn of_join(
        answer: Result<serde_json::Value, tilo_actions::ActionFailure>,
    ) -> Result<(), Self> {
        let Err(failure) = answer else {
            return Ok(());
        };
        match tilo_workspace_join::join_code(&failure) {
            Some(code) if tilo_workspace_join::is_refresh(code) => Ok(()),
            Some(code) if code != tilo_workspace_join::JOIN_DEVICE_FAILED => {
                Err(Self::Refused(failure.message))
            }
            Some(_) | None => Err(Self::Device(failure.message)),
        }
    }
}
impl std::fmt::Display for EnrollFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(reason) | Self::Device(reason) => f.write_str(reason),
        }
    }
}
impl std::error::Error for EnrollFailure {}

impl From<String> for EnrollFailure {
    fn from(reason: String) -> Self {
        Self::Refused(reason)
    }
}
impl From<&str> for EnrollFailure {
    fn from(reason: &str) -> Self {
        Self::Refused(reason.to_owned())
    }
}
impl From<tilo_peer_state::owner::InstallError> for EnrollFailure {
    fn from(error: tilo_peer_state::owner::InstallError) -> Self {
        if error.is_device_failure() {
            Self::Device(error.to_string())
        } else {
            Self::Refused(error.to_string())
        }
    }
}

/// What became of an enrollment or an entry, and the workspace it was for.
#[derive(Debug)]
pub struct Enrolled {
    pub workspace_id: tilo_desktop_model::WorkspaceId,
    /// `Ok` once this device holds the workspace and takes part in it.
    pub result: Result<(), EnrollFailure>,
}

#[cfg(test)]
mod tests {
    use super::EnrollFailure;

    /// A join that gave no workspace says which kind of failure it was by its code: the
    /// daemon names it, so the session never sorts error strings.
    #[test]
    fn a_failed_join_names_its_kind_by_its_code() {
        let failure = |code: &str, message: &str| tilo_actions::ActionFailure {
            code: code.to_owned(),
            message: message.to_owned(),
            details: None,
            retryable: false,
        };
        let joined = |code: u16, message: &str| {
            EnrollFailure::of_join(Err(tilo_actions::ActionFailure::from(
                tilo_workspace_join::JoinError::coded(message, code),
            )))
        };

        let workspace = serde_json::json!("2f2a1c1e-6c55-4a3f-9a6c-3a5c1b1f2a3b");
        assert_eq!(EnrollFailure::of_join(Ok(workspace)), Ok(()));

        assert_eq!(
            joined(403, "invitation was already redeemed"),
            Err(EnrollFailure::Refused(
                "invitation was already redeemed".to_owned()
            ))
        );
        assert_eq!(
            joined(
                tilo_workspace_join::JOIN_DEVICE_FAILED,
                "the link ended before the workspace answered"
            ),
            Err(EnrollFailure::Device(
                "the link ended before the workspace answered".to_owned()
            ))
        );
        // The host says this device is in already: the join lands, whatever its words say.
        assert_eq!(
            joined(
                tilo_workspace_join::JOIN_COMPLETED_REFRESH,
                "invitation was already redeemed"
            ),
            Ok(())
        );

        // The daemon answered for its own action but named no join's code: it lost the join
        // under it, which is this computer failing, never the workspace refusing.
        assert!(
            EnrollFailure::of_join(Err(failure("refused", "the daemon lost the action")))
                .expect_err("a failure")
                .is_device_failure()
        );
    }
}
