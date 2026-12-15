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

    /// What a daemon answered a join: `None` when it joined the workspace, and the failure its
    /// answer carries otherwise — its kind, as the daemon named it, and its words.
    #[must_use]
    pub fn from_join_answer(answer: &serde_json::Value) -> Option<Self> {
        let failed = answer.get("failed")?;
        let why = failed.get("why")?.as_str()?.to_owned();
        // A code the answer does not name is this computer's own: it lost the join under it.
        let code = failed.get("code").and_then(serde_json::Value::as_u64);
        let device =
            code.is_none_or(|code| code == u64::from(tilo_workspace_join::JOIN_DEVICE_FAILED));
        Some(if device {
            Self::Device(why)
        } else {
            Self::Refused(why)
        })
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

    /// A join's answer says which way it went, and when it gave nothing, which kind of failure
    /// it was: the daemon names it, so the session never sorts error strings.
    #[test]
    fn a_joins_answer_names_the_failure_kind_it_carries() {
        let joined = serde_json::json!("2f2a1c1e-6c55-4a3f-9a6c-3a5c1b1f2a3b");
        assert_eq!(EnrollFailure::from_join_answer(&joined), None);

        let refused = serde_json::json!({
            "failed": { "code": 403, "why": "invitation was already redeemed" }
        });
        assert_eq!(
            EnrollFailure::from_join_answer(&refused),
            Some(EnrollFailure::Refused(
                "invitation was already redeemed".to_owned()
            ))
        );

        let device = serde_json::json!({
            "failed": { "code": 503, "why": "the link ended before the workspace answered" }
        });
        assert_eq!(
            EnrollFailure::from_join_answer(&device),
            Some(EnrollFailure::Device(
                "the link ended before the workspace answered".to_owned()
            ))
        );

        // The daemon answered for its own action but named no kind: it lost the join under it,
        // which is this computer failing, never the workspace refusing.
        let lost = serde_json::json!({ "failed": { "why": "the daemon lost the action" } });
        assert!(
            EnrollFailure::from_join_answer(&lost)
                .expect("a failure")
                .is_device_failure()
        );
    }
}
