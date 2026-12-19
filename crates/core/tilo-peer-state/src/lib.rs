//! Shared native/browser neighbour wire and certified state admission.
#![cfg_attr(
    all(target_arch = "wasm32", target_os = "unknown"),
    allow(
        clippy::arc_with_non_send_sync,
        reason = "a page's store and neighbour handles reach JavaScript and stay on the page's one thread"
    ),
    allow(
        clippy::future_not_send,
        reason = "a page's signer answers through a JavaScript promise, so the owner's write future, which awaits it while it holds the page's store, stays on the page's one thread"
    )
)]
#[cfg(any(test, feature = "test-support"))]
pub mod fixture;
mod frames;
pub mod governance;
#[cfg(not(target_arch = "wasm32"))]
pub mod join_transport;
mod kept_states;
/// The access policy of the workspaces a device holds, as their state stands.
pub mod key_directory;
#[cfg(not(target_arch = "wasm32"))]
mod link_proof;
pub mod member_list_since;
pub mod membership;
#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
pub mod sealed_records;
/// The workspace invitation and join contract (`tilo-workspace-join`).
pub(crate) use tilo_workspace_join as join;
/// What a device the workspace took out of its roster hears when it presents
/// the certificate the workspace still holds: it is kept out because it is off
/// the roster, and only a deliberate admission writes its row back.
pub const REMOVED_DEVICE_REFUSED: &str = "this device was removed from the workspace; add it again";
// The wire message admission speaks; owned by `neighbour-wire`.
pub use neighbour_wire::NeighbourMsg;
pub use neighbour_wire::{RefusalReason, WriteRefusal};
#[cfg(test)]
mod admission_tests;
#[cfg(test)]
mod receipt_tests;
#[cfg(test)]
mod removed_names_tests;
#[cfg(test)]
tilo_automerge_isolate::test_worker!();
/// Actions between the devices of a workspace, with no host in between.
#[cfg(not(target_arch = "wasm32"))]
pub mod actions;
pub mod agent_shortcuts;
mod cached_document;
/// Two devices of one workspace syncing with no host between them, over
/// whatever carries their link: a native device's iroh connection or a page's
/// WebTransport session ([`transport::Transport`]).
pub mod direct;
pub mod document;
pub mod document_frame;
pub mod opening;
mod ordered;
mod postcard_sink;
/// How far this device's own writes have gone: pending until another device keeping the
/// workspace took them in.
pub mod reach;
pub mod replica;
/// A workspace's retained sealed history: the frames a store device keeps
/// without a key to open them.
mod retained;
/// What a device's own roles read and write its workspaces' documents through.
mod shared;
mod state;
pub mod store;
pub mod transport;
mod verified_certificate;
pub mod workspace;
pub use state::BaseCoverage;
pub use state::ChangeRefused;
pub use state::DocumentKeysBasis;
pub use state::NotFounding;
pub use state::WorkspaceApps;
pub use state::admit_dev_builds_of;
pub use state::{CHANNELS as REGISTRY_CHANNELS, PackageRegistry, RevokedPublisher, TrustAttestor};
pub use state::{
    CLOCK_SKEW_NS, COPY_POLICY_KEY, CopyPolicy, CopyRole, CopyStatus, DONE_KEY, DelegateInactive,
    DelegatedAgent, Done, HELD_COPIES_KEY, HeldCopy, HeldDocument, HolderCopy, InstalledApp,
    KeptDocument, LEASES_KEY, Lease, LeaseClaim, MemberListAccess, MembershipError, Missing,
    NotAdmitted, OpenSealedError, OpenedDocument, OpenedHistory, OpenedWrite, PeerDocumentCapture,
    PeerDocumentReadError, PeerGovernance, PeerGovernanceMut, PeerPublication, PeerPublicationMut,
    PeerWorkspace, PeerWorkspaceMut, PlacedDevice, ReceiveOutcome, SCHEDULES_KEY, SeedDocument,
    SeedState, Shortfall, StatePeer, TransportOrigin, UnmergedReason,
    WORKSPACE_KEEPING_DEVICES_KEY, decide_with_surfaces, default_surfaces, entry_digest,
    holder_role, peer_handle, seed_workspace, trigger_mark, unranked, workspace_device_actor_at,
    workspace_host_actor, workspace_host_actor_at, workspace_seed,
};
pub use state::{Captured, changes_since, saved_whole};
/// The durable layout a replica's state is written in ([`StatePeer::durable`]).
pub use state::{DURABLE_VERSION, DurableLayout, LayoutChange, PartRun};
pub use state::{IMPORTED_HISTORY_PREFIX, Imported};
pub use state::{RunRefused, Taken, decides_invoked};
pub use state::{vm_lease, vm_rank};
pub mod coverage;
mod marks;
pub mod removals;
mod route_maps;
pub mod standing;
pub use collab_types::DocumentMutation;

mod certified;
#[cfg(test)]
#[path = "certified_tests.rs"]
mod certified_tests;
mod document_read;
mod draft;
#[cfg(not(target_arch = "wasm32"))]
pub mod enroll;
mod enrollment;
pub mod owner;
mod vouched;
pub mod workspace_documents;

pub mod durability;

/// A workspace's membership: the signed operations it is made of, and the
/// membership every device derives from them.
pub mod members;
pub mod workspace_membership;

mod admission;
pub mod asked_signing;
pub mod own_admission;
pub mod resources;
pub mod signed_actions;
/// The work reading and writing a workspace's history costs, for the whole
/// process.
pub mod work;
pub use admission::{
    AdmissionError, AdmissionReport, InputDisposition, MAX_EXACT_ADMISSION_BYTES,
    MAX_EXACT_ADMISSIONS, MissingPrerequisite, Released,
};
pub(crate) use admission::{CopiedDevice, DocumentAdmission};
pub(crate) use state::{CHECKPOINT_CHECKS_KEY, SealCheckpoint, keeping_devices_of};

/// Evict process-wide governance replay and policy caches for a hibernated workspace.
pub fn evict_workspace_caches(workspace: &str) {
    members::replay::evict(workspace);
    workspace::policy::evict(workspace);
}

/// Clear transient process-wide verification and fork caches after bulk hibernation
/// so scattered small allocations do not pin allocator pages in RSS/PSS.
pub fn trim_process_caches() {
    members::op::clear_verified_ops();
    state::clear_process_caches();
}

#[cfg(test)]
pub(crate) use state::{ImportedHistory, UnmergedWrite, seed_workspace_at};
